extern crate alloc;

use super::*;
use alloc::vec::Vec;
use argon_bitcoin::{derive_xpub, xpriv_from_seed, CosignScript, CosignScriptArgs};
use argon_primitives::{
	bitcoin::{
		get_rounded_up_bitcoin_day_height, BitcoinHeight, BitcoinLockId, BitcoinNetwork,
		BitcoinScriptPubkey, BitcoinSignature, BitcoinXPub, CompressedBitcoinPubkey, H256Le,
		OpaqueBitcoinXpub, Satoshis, UtxoRef, SATOSHIS_PER_BITCOIN,
	},
	providers::BitcoinFissionLockProvider,
	vault::{Vault, VaultTerms, MAX_SECURITIZATION_RELEASE_SCHEDULE_ENTRIES},
	BitcoinFissionsProvider, BitcoinUtxoEvents, PriceProvider, UtxoDetection,
};
use frame_benchmarking::v2::*;
use frame_support::{dispatch::CheckIfFeeless, traits::Hooks};
use frame_system::{Pallet as System, RawOrigin};
use pallet_bitcoin_fissions::{
	Config as FissionsConfig, Fission, FissionByOwnerAndId, FissionIdsByLockId,
};
use pallet_prelude::benchmarking::{
	benchmark_bitcoin_utxo_tracker_state, benchmark_bitcoin_vault_provider_state,
	reset_benchmark_bitcoin_utxo_tracker_state, reset_benchmark_bitcoin_vault_provider_state,
	reset_benchmark_mining_clock, reset_benchmark_price_provider_state,
	set_benchmark_bitcoin_utxo_tracker_state, set_benchmark_bitcoin_vault_provider_state,
	set_benchmark_lock_fission_guarantees, set_benchmark_mining_clock,
	set_benchmark_price_provider_state, BenchmarkBitcoinUtxoTrackerState, BenchmarkMiningClock,
	BenchmarkPriceProviderState,
};

// Small linear fit ranges used to generate the per-item slope for hook weight components.
const EXPIRING_LOCKS_BENCH_RANGE_END: u32 = 20;
const OVERDUE_RELEASES_BENCH_RANGE_END: u32 = 20;
const ORPHAN_EXPIRATIONS_BENCH_RANGE_END: u32 = 20;
const SECURITIZATION_HOLD_EXPIRATIONS_BENCH_RANGE_END: u32 = 20;
const MAX_UTXOS_PER_LOCK_BENCH: u32 = 100;

#[benchmarks(
	where
		T::AccountId: Ord,
		T: FissionsConfig<Balance = <T as Config>::Balance>,
)]
mod benchmarks {
	use super::*;

	#[benchmark]
	fn provider_has_repayment_window() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_funded_lock::<T>(20)?;
		LocksById::<T>::mutate(context.lock_id, |lock| {
			fill_lock_collections::<T>(lock.as_mut().unwrap())
		});
		let eligible;
		#[block]
		{
			eligible = <Pallet<T> as BitcoinFissionLockProvider<
				T::AccountId,
				<T as Config>::Balance,
			>>::can_repay_before_expiry(context.lock_id, 30);
		}
		assert!(eligible);
		Ok(())
	}

	#[benchmark]
	fn provider_is_feeless() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_unfunded_lock::<T>(4)?;
		fund_lock_with_utxos::<T>(&context, T::MaxUtxosPerLock::get(), 20_000)?;
		LocksById::<T>::mutate(context.lock_id, |lock| {
			let lock = lock.as_mut().expect("benchmark lock exists");
			for height in 0..MAX_SECURITIZATION_RELEASE_SCHEDULE_ENTRIES {
				lock.cosigner_guarantee
					.fund_hold_extensions
					.try_insert(height.into(), u128::MAX.into())
					.unwrap();
			}
		});
		let call = Call::<T>::cosign_release {
			lock_id: context.lock_id,
			signatures: BoundedVec::default(),
		};
		let origin = RawOrigin::Signed(context.operator).into();

		#[block]
		{
			assert!(core::hint::black_box(&call).is_feeless(&origin));
		}
		Ok(())
	}

	#[benchmark]
	fn provider_account_position() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_funded_lock::<T>(8)?;
		let lock = LocksById::<T>::get(context.lock_id).unwrap();
		// Registration-only workload, matching Treasury's 100-lot owner-query profile.
		for id in 1_000..1_100 {
			LocksById::<T>::insert(id, &lock);
			LockIdsByOwnerAccount::<T>::insert(&context.owner, id, ());
		}
		#[block]
		{
			let position = <Pallet<T> as BitcoinLockPositionProvider<
				T::AccountId,
				<T as Config>::Balance,
			>>::account_position(&context.owner, lock.vault_id)
			.unwrap();
			assert_eq!(
				position.activated_securitization,
				lock.total_securitization(context.lock_id)
					.activated_securitization
					.saturating_mul(101u32.into())
			);
		}
		Ok(())
	}

	#[benchmark]
	fn create_receive_address() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let owner: T::AccountId = account("bitcoin-lock-owner", 0, 0);
		let operator: T::AccountId = account("vault-operator", 0, 0);
		let satoshis = benchmark_satoshis();
		let owner_pubkey = benchmark_pubkey::<T>(1)?;
		seed_price_state(100_000, 1, 1);
		let vault_id = create_vault::<T>(&operator, 1, benchmark_vault_securitization())?;
		let microgons_at_target_per_btc = benchmark_microgons_at_target_per_btc::<T>()?;
		seed_microgons_at_target_per_btc_history::<T>(microgons_at_target_per_btc)?;
		let options = Some(LockOptions {
			microgons_at_target_per_btc,
			fee_coupon: Some(benchmark_fee_coupon::<T>(vault_id)?),
		});
		whitelist_account!(owner);

		#[extrinsic_call]
		_(RawOrigin::Signed(owner.clone()), vault_id, satoshis, owner_pubkey, options);

		let lock_id =
			NextBitcoinLockId::<T>::get().ok_or(BenchmarkError::Stop("missing utxo id"))?;
		assert!(LocksById::<T>::contains_key(lock_id));
		Ok(())
	}

	#[benchmark]
	fn request_release() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_unfunded_lock::<T>(3)?;
		let input_count = T::MaxUtxosPerLock::get();
		fund_lock_with_utxos::<T>(&context, input_count, 10_000)?;
		MinimumSatoshis::<T>::put(1);
		let release_script_pubkey = benchmark_script_pubkey(1)?;
		let bitcoin_network_fee: Satoshis = 1_000;
		let destination_satoshis = context.satoshis / 2;
		let owner = context.owner.clone();
		whitelist_account!(owner);

		#[extrinsic_call]
		_(
			RawOrigin::Signed(owner),
			context.lock_id,
			release_script_pubkey.clone(),
			destination_satoshis,
			bitcoin_network_fee,
		);

		let request = LockReleaseRequestsById::<T>::get(context.lock_id)
			.ok_or(BenchmarkError::Stop("missing release request"))?;
		assert_eq!(request.bitcoin_network_fee, bitcoin_network_fee);
		assert_eq!(request.destination_satoshis, destination_satoshis);
		assert_eq!(request.to_script_pubkey, release_script_pubkey);
		Ok(())
	}

	#[benchmark(pov_mode = Measured { MiningSlot::MiningConfig: MaxEncodedLen })]
	fn request_rollover(i: Linear<1, MAX_UTXOS_PER_LOCK_BENCH>) -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = rollover_context::<T>(i, false)?;
		let signatures = rollover_owner_signatures::<T>(context.lock_id, 1_000)?;
		let rate = MicrogonsAtTargetPerBtcHistory::<T>::get().first().unwrap().1;
		let owner = context.owner.clone();
		whitelist_account!(owner);
		#[extrinsic_call]
		_(
			RawOrigin::Signed(owner),
			context.lock_id,
			400 + T::LockDurationBlocks::get(),
			1_000,
			rate,
			u128::MAX.into(),
			signatures,
		);
		assert!(LockRolloverRequestsById::<T>::contains_key(context.lock_id));
		Ok(())
	}

	#[benchmark(pov_mode = Measured)]
	fn request_rollover_fee_update(
		i: Linear<1, MAX_UTXOS_PER_LOCK_BENCH>,
	) -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = rollover_context::<T>(i, false)?;
		let request = rollover_request::<T>(&context, 1_000)?;
		Pallet::<T>::cosign_rollover(
			RawOrigin::Signed(context.operator.clone()).into(),
			context.lock_id,
			request.expected_transaction_id,
		)?;
		rollover_request::<T>(&context, 2_000)?;
		let signatures = rollover_owner_signatures::<T>(context.lock_id, 3_000)?;
		let rate = MicrogonsAtTargetPerBtcHistory::<T>::get().first().unwrap().1;
		let owner = context.owner;
		whitelist_account!(owner);
		#[extrinsic_call]
		request_rollover(
			RawOrigin::Signed(owner),
			context.lock_id,
			400 + T::LockDurationBlocks::get(),
			3_000,
			rate,
			u128::MAX.into(),
			signatures,
		);
		assert_eq!(
			LockRolloverRequestsById::<T>::get(context.lock_id).unwrap().bitcoin_network_fee,
			3_000
		);
		Ok(())
	}

	#[benchmark(pov_mode = Measured)]
	fn cancel_rollover() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = rollover_context::<T>(T::MaxUtxosPerLock::get(), false)?;
		rollover_request::<T>(&context, 1_000)?;
		#[extrinsic_call]
		_(RawOrigin::Signed(context.owner), context.lock_id);
		assert!(!LockRolloverRequestsById::<T>::contains_key(context.lock_id));
		Ok(())
	}

	#[benchmark(pov_mode = Measured)]
	fn cosign_rollover() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = rollover_context::<T>(T::MaxUtxosPerLock::get(), true)?;
		let request = rollover_request::<T>(&context, 1_000)?;
		#[extrinsic_call]
		_(RawOrigin::Signed(context.operator), context.lock_id, request.expected_transaction_id);
		assert!(LockRolloverAcceptancesById::<T>::contains_key(context.lock_id));
		Ok(())
	}

	#[benchmark(pov_mode = Measured)]
	fn on_initialize_rollover_expirations(
		n: Linear<1, EXPIRING_LOCKS_BENCH_RANGE_END>,
	) -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = rollover_context::<T>(T::MaxUtxosPerLock::get(), false)?;
		let request = rollover_request::<T>(&context, 1_000)?;
		let lock = LocksById::<T>::get(context.lock_id).unwrap();
		Pallet::<T>::cancel_rollover(
			RawOrigin::Signed(context.owner.clone()).into(),
			context.lock_id,
		)?;
		LockRolloverExpirationsByBitcoinHeight::<T>::remove(request.expires_at_bitcoin_height);
		let mut ids = Vec::new();
		for id in 1_000..1_000 + u64::from(n) {
			LocksById::<T>::insert(id, &lock);
			let mut expired = request.clone();
			expired.successor_lock_id = id + 2_000;
			LockRolloverRequestsById::<T>::insert(id, expired);
			LockRolloverPredecessorBySuccessorId::<T>::insert(id + 2_000, id);
			LockRolloverExpirationsByBitcoinHeight::<T>::mutate(
				request.expires_at_bitcoin_height,
				|entries| entries.try_insert(id).unwrap(),
			);
			ids.push(id);
		}
		#[block]
		{
			let expiring = LockRolloverExpirationsByBitcoinHeight::<T>::take(
				request.expires_at_bitcoin_height,
			);
			Pallet::<T>::process_expiring_rollover_requests(expiring);
		}
		assert!(ids.iter().all(|id| !LockRolloverRequestsById::<T>::contains_key(id)));
		Ok(())
	}

	#[benchmark(pov_mode = Measured)]
	fn provider_rollover_funding() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = rollover_context::<T>(T::MaxUtxosPerLock::get(), false)?;
		let request = rollover_request::<T>(&context, 1_000)?;
		Pallet::<T>::cosign_rollover(
			RawOrigin::Signed(context.operator).into(),
			context.lock_id,
			request.expected_transaction_id.clone(),
		)?;
		#[block]
		{
			<Pallet<T> as BitcoinUtxoEvents<T::AccountId>>::utxo_detected(
				request.successor_lock_id,
				UtxoRef { txid: request.expected_transaction_id, output_index: 0 },
				context.satoshis - 1_000,
				401,
			)?;
		}
		assert!(PendingLockRolloverSettlements::<T>::contains_key(context.lock_id));
		Ok(())
	}

	#[benchmark]
	fn provider_duplicate_utxo() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_funded_lock::<T>(22)?;
		LocksById::<T>::mutate(context.lock_id, |lock| {
			fill_lock_collections::<T>(lock.as_mut().unwrap())
		});
		let orphan = benchmark_utxo_ref(60_000);
		seed_orphan::<T>(&context, orphan.clone())?;

		let detection;
		#[block]
		{
			detection = <Pallet<T> as BitcoinUtxoEvents<T::AccountId>>::utxo_detected(
				context.lock_id,
				orphan,
				context.satoshis,
				101,
			)?;
		}
		assert!(matches!(detection, UtxoDetection::Duplicate(_)));
		Ok(())
	}

	#[benchmark(pov_mode = Measured)]
	fn provider_receive_utxo() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let mut context = create_unfunded_lock::<T>(22)?;
		context.satoshis -= 1;
		fund_lock_with_utxos::<T>(&context, T::MaxUtxosPerLock::get().saturating_sub(1), 50_000)?;
		LocksById::<T>::mutate(context.lock_id, |lock| {
			let lock = lock.as_mut().unwrap();
			fill_guarantee_holds::<T>(&mut lock.cosigner_guarantee, lock.vault_claim_height + 144);
			let deadline = lock.securitization_hold_expiration_bitcoin_height.unwrap();
			SecuritizationHoldExpirationsByBitcoinHeight::<T>::mutate(deadline, |ids| {
				fill_expiration_bucket::<T>(ids, 0);
			});
		});
		#[block]
		{
			<Pallet<T> as BitcoinUtxoEvents<T::AccountId>>::utxo_detected(
				context.lock_id,
				benchmark_utxo_ref(60_000),
				1,
				101,
			)?;
		}
		assert_eq!(
			LocksById::<T>::get(context.lock_id).unwrap().funding_utxos.len(),
			T::MaxUtxosPerLock::get() as usize
		);
		Ok(())
	}

	#[benchmark(pov_mode = Measured)]
	fn rollover_settlement() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = rollover_context::<T>(T::MaxUtxosPerLock::get(), true)?;
		let request = rollover_request::<T>(&context, 1_000)?;
		Pallet::<T>::cosign_rollover(
			RawOrigin::Signed(context.operator.clone()).into(),
			context.lock_id,
			request.expected_transaction_id.clone(),
		)?;
		rollover_request::<T>(&context, 2_000)?;
		<Pallet<T> as BitcoinUtxoEvents<T::AccountId>>::utxo_detected(
			request.successor_lock_id,
			UtxoRef { txid: request.expected_transaction_id, output_index: 0 },
			context.satoshis - 1_000,
			401,
		)?;
		PendingLockRolloverSettlements::<T>::mutate(context.lock_id, |entry| {
			entry.as_mut().unwrap().was_spent = true
		});
		LocksById::<T>::mutate(context.lock_id, |lock| {
			lock.as_mut().unwrap().securitization_hold_expiration_bitcoin_height = Some(401);
		});
		SecuritizationHoldExpirationsByBitcoinHeight::<T>::mutate(401, |ids| {
			ids.try_insert(context.lock_id).unwrap();
			fill_expiration_bucket::<T>(ids, 0);
		});
		let mut tracker = benchmark_bitcoin_utxo_tracker_state();
		tracker.synched_bitcoin_height = 401;
		set_benchmark_bitcoin_utxo_tracker_state(tracker);

		let mut vault =
			benchmark_bitcoin_vault_provider_state::<T::AccountId, <T as Config>::Balance>();
		vault.settlement_burned_amount =
			T::PriceProvider::get_btc_price_in_target_microgons(context.satoshis / 2);
		set_benchmark_bitcoin_vault_provider_state(vault);

		#[block]
		{
			Pallet::<T>::process_expiring_locks([context.lock_id], 401, 401);
		}
		assert!(!PendingLockRolloverSettlements::<T>::contains_key(context.lock_id));
		assert!(!LocksById::<T>::contains_key(request.successor_lock_id));
		Ok(())
	}

	#[benchmark]
	fn cosign_release(i: Linear<1, MAX_UTXOS_PER_LOCK_BENCH>) -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		if i > T::MaxUtxosPerLock::get() {
			return Err(BenchmarkError::Stop("benchmark exceeds MaxUtxosPerLock"))
		}
		let context = create_unfunded_lock::<T>(4)?;
		fund_lock_with_utxos::<T>(&context, i, 20_000)?;
		let release_script_pubkey = benchmark_script_pubkey(2)?;
		Pallet::<T>::request_release(
			RawOrigin::Signed(context.owner.clone()).into(),
			context.lock_id,
			release_script_pubkey,
			context.satoshis.saturating_sub(1_000),
			1_000,
		)
		.map_err(|_| BenchmarkError::Stop("failed to seed release request"))?;
		let request = LockReleaseRequestsById::<T>::get(context.lock_id).unwrap();
		let lock = LocksById::<T>::get(context.lock_id).unwrap();
		let releaser = Pallet::<T>::create_release_releaser(
			&lock,
			request.to_script_pubkey.clone(),
			request.destination_satoshis,
			request.change_satoshis,
		)
		.map_err(|_| BenchmarkError::Stop("release transaction failed"))?;
		let signatures = benchmark_signatures::<T>(releaser, 4)?;

		let operator = context.operator.clone();
		whitelist_account!(operator);

		#[extrinsic_call]
		_(RawOrigin::Signed(operator), context.lock_id, signatures);

		assert!(!LocksById::<T>::contains_key(context.lock_id));
		Ok(())
	}

	#[benchmark]
	fn on_initialize_base() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let current_height: BitcoinHeight = 500;
		seed_bitcoin_heights(current_height, current_height);
		// Include clearing the cursor after the last pending expiration.
		LastRetriedLockExpiration::<T>::put(1);

		#[block]
		{
			let _ = Pallet::<T>::on_initialize(1u32.into());
		}

		assert!(!LastRetriedLockExpiration::<T>::exists());
		Ok(())
	}

	#[benchmark]
	fn on_initialize_expiring_locks(
		e: Linear<1, EXPIRING_LOCKS_BENCH_RANGE_END>,
	) -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let mut expiring_lock_ids = Vec::new();

		for index in 0..e {
			let context = create_funded_lock::<T>(10u8.saturating_add(index as u8))?;
			PendingLockExpirations::<T>::insert(context.lock_id, ());
			expiring_lock_ids.push(context.lock_id);
		}

		let expiration_height = LocksById::<T>::get(expiring_lock_ids[0])
			.ok_or(BenchmarkError::Stop("missing expiring Lock"))?
			.vault_claim_height;
		seed_bitcoin_heights(expiration_height, expiration_height);

		#[block]
		{
			let expirations = PendingLockExpirations::<T>::iter_keys().collect::<Vec<_>>();
			let _ = Pallet::<T>::process_expiring_locks(
				expirations,
				expiration_height,
				expiration_height,
			);
		}

		for lock_id in expiring_lock_ids {
			assert!(!LocksById::<T>::contains_key(lock_id));
			assert!(!PendingLockExpirations::<T>::contains_key(lock_id));
		}

		Ok(())
	}

	#[benchmark]
	fn on_initialize_overdue_releases(
		o: Linear<1, OVERDUE_RELEASES_BENCH_RANGE_END>,
	) -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let current_frame = T::CurrentFrameId::get();
		let mut overdue_lock_ids = Vec::new();

		for index in 0..o {
			let context = create_funded_lock::<T>(40u8.saturating_add(index as u8))?;
			seed_overdue_release_request::<T>(&context, current_frame)?;
			overdue_lock_ids.push(context.lock_id);
		}

		#[block]
		{
			let _ = Pallet::<T>::process_overdue_releases(overdue_lock_ids);
		}

		Ok(())
	}

	#[benchmark]
	fn on_initialize_orphan_expirations(
		r: Linear<1, ORPHAN_EXPIRATIONS_BENCH_RANGE_END>,
	) -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let mut orphan_expirations = Vec::new();

		for index in 0..r {
			let context = create_unfunded_lock::<T>(70u8.saturating_add(index as u8))?;
			let orphan_ref = benchmark_utxo_ref(20_000u32.saturating_add(index));
			seed_orphan_with_request::<T>(&context, orphan_ref.clone())?;
			orphan_expirations.push((context.owner.clone(), orphan_ref));
		}

		#[block]
		{
			let _ = Pallet::<T>::process_orphaned_utxo_expirations(orphan_expirations);
		}

		Ok(())
	}

	#[benchmark]
	fn on_initialize_securitization_hold_expirations(
		p: Linear<1, SECURITIZATION_HOLD_EXPIRATIONS_BENCH_RANGE_END>,
	) -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let mut expiring_lock_ids = Vec::new();

		for index in 0..p {
			let context = create_unfunded_lock::<T>(100u8.saturating_add(index as u8))?;
			PendingLockExpirations::<T>::insert(context.lock_id, ());
			expiring_lock_ids.push(context.lock_id);
		}

		let expiration_height = LocksById::<T>::get(expiring_lock_ids[0])
			.and_then(|lock| lock.securitization_hold_expiration_bitcoin_height)
			.ok_or(BenchmarkError::Stop("missing funding expiration"))?;

		seed_bitcoin_heights(expiration_height, expiration_height);

		#[block]
		{
			let _ = Pallet::<T>::process_expiring_locks(
				expiring_lock_ids.iter().copied(),
				expiration_height,
				expiration_height,
			);
		}

		for lock_id in expiring_lock_ids {
			let lock = LocksById::<T>::get(lock_id)
				.ok_or(BenchmarkError::Stop("expired Lock must remain"))?;
			assert!(lock.securitization_hold_expiration_bitcoin_height.is_none());
			assert!(lock.cosigner_guarantee.guaranteed_microgons.is_zero());
		}

		Ok(())
	}

	#[benchmark]
	fn admin_modify_minimum_locked_sats() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let new_minimum = benchmark_satoshis().saturating_add(1_000);
		LockReleaseRequestsById::<T>::insert(
			1,
			LockReleaseRequest {
				lock_id: 1,
				vault_id: 1,
				release_number: 1,
				bitcoin_network_fee: 1_000,
				destination_satoshis: new_minimum,
				change_satoshis: new_minimum,
				cosign_due_frame: T::CurrentFrameId::get(),
				to_script_pubkey: benchmark_script_pubkey(20)?,
				expected_transaction_id: H256Le([20; 32]),
				securitization_at_risk: <T as Config>::Balance::zero(),
			},
		);
		PendingPartialReleaseByLockId::<T>::insert(
			2,
			PendingPartialRelease {
				release_number: 1,
				expected_change_utxo_ref: benchmark_utxo_ref(20),
				change_satoshis: new_minimum,
			},
		);

		#[extrinsic_call]
		_(RawOrigin::Root, new_minimum);

		assert_eq!(MinimumSatoshis::<T>::get(), new_minimum);
		Ok(())
	}

	#[benchmark]
	fn request_orphaned_utxo_release() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_unfunded_lock::<T>(6)?;
		let orphan_ref = benchmark_utxo_ref(1_001);
		let release_script_pubkey = benchmark_script_pubkey(3)?;
		seed_orphan::<T>(&context, orphan_ref.clone())?;
		let owner = context.owner.clone();
		whitelist_account!(owner);

		#[extrinsic_call]
		_(RawOrigin::Signed(owner), orphan_ref.clone(), release_script_pubkey.clone(), 1_000);

		let orphan = OrphanedUtxosByAccount::<T>::get(&context.owner, &orphan_ref)
			.ok_or(BenchmarkError::Stop("missing orphan after release request"))?;
		assert!(orphan.cosign_request.is_some());
		Ok(())
	}

	#[benchmark]
	fn cosign_orphaned_utxo_release() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_unfunded_lock::<T>(7)?;
		LocksById::<T>::mutate(context.lock_id, |lock| {
			fill_lock_collections::<T>(lock.as_mut().unwrap());
		});
		let orphan_ref = benchmark_utxo_ref(1_002);
		seed_orphan_with_request::<T>(&context, orphan_ref.clone())?;
		let signature = benchmark_signature()?;
		let operator = context.operator.clone();
		whitelist_account!(operator);

		#[extrinsic_call]
		_(RawOrigin::Signed(operator), context.owner.clone(), orphan_ref.clone(), signature);

		assert!(!OrphanedUtxosByAccount::<T>::contains_key(&context.owner, &orphan_ref));
		Ok(())
	}

	#[benchmark]
	fn set_guarantee() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_unfunded_lock::<T>(9)?;
		let lock = LocksById::<T>::get(context.lock_id)
			.ok_or(BenchmarkError::Stop("missing benchmark lock"))?;
		let securitized_satoshis = context.satoshis.saturating_add(10_000);
		let microgons_at_target_per_btc = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		seed_microgons_at_target_per_btc_history::<T>(microgons_at_target_per_btc)?;
		seed_bitcoin_heights(100, 101);
		let owner = context.owner.clone();
		whitelist_account!(owner);

		#[extrinsic_call]
		set_guarantee(
			RawOrigin::Signed(owner),
			context.lock_id,
			securitized_satoshis,
			Some(LockOptions {
				microgons_at_target_per_btc,
				fee_coupon: Some(benchmark_fee_coupon::<T>(lock.vault_id)?),
			}),
		);

		let lock = LocksById::<T>::get(context.lock_id)
			.ok_or(BenchmarkError::Stop("missing lock after setting guarantee"))?;
		assert_eq!(lock.cosigner_guarantee.basis.satoshis, securitized_satoshis);
		Ok(())
	}

	#[benchmark]
	fn set_flexible() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_funded_lock::<T>(17)?;
		let mut lock = LocksById::<T>::get(context.lock_id)
			.ok_or(BenchmarkError::Stop("missing benchmark lock"))?;
		LockIdsByOwnerAccount::<T>::remove(&context.owner, context.lock_id);
		lock.owner_account = context.operator.clone();
		LocksById::<T>::insert(context.lock_id, lock);
		LockIdsByOwnerAccount::<T>::insert(&context.operator, context.lock_id, ());
		let operator = context.operator;
		whitelist_account!(operator);

		#[extrinsic_call]
		_(RawOrigin::Signed(operator), context.lock_id, true);

		assert!(
			LocksById::<T>::get(context.lock_id)
				.ok_or(BenchmarkError::Stop("missing flexible lock"))?
				.is_flexible
		);
		Ok(())
	}

	#[benchmark]
	fn provider_fission_satoshis() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_funded_lock::<T>(18)?;
		let lock = LocksById::<T>::get(context.lock_id)
			.ok_or(BenchmarkError::Stop("missing benchmark lock"))?;
		let fissioned_satoshis = context.satoshis / 2;
		let rate = lock
			.cosigner_guarantee
			.basis
			.microgons_at_target_per_btc
			.saturating_mul(2u32.into());
		seed_microgons_at_target_per_btc_history::<T>(rate)?;
		let coupon = benchmark_fee_coupon::<T>(lock.vault_id)?;

		#[block]
		{
			<Pallet<T> as BitcoinFissionLockProvider<
				T::AccountId,
				<T as Config>::Balance,
			>>::fission_satoshis(
				&context.owner,
				context.lock_id,
				fissioned_satoshis,
				rate,
				Some(coupon),
			)
			.map_err(|_| BenchmarkError::Stop("Fission allocation failed"))?;
		}

		assert_eq!(
			LocksById::<T>::get(context.lock_id)
				.ok_or(BenchmarkError::Stop("missing allocated lock"))?
				.fissioned_satoshis,
			fissioned_satoshis
		);
		Ok(())
	}

	#[benchmark]
	fn provider_update_fission_guarantee() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_funded_lock::<T>(19)?;
		let lock = LocksById::<T>::get(context.lock_id)
			.ok_or(BenchmarkError::Stop("missing benchmark lock"))?;
		let fissioned_satoshis = context.satoshis / 2;
		seed_microgons_at_target_per_btc_history::<T>(
			lock.cosigner_guarantee.basis.microgons_at_target_per_btc,
		)?;
		let (liquidity_promised, last_ratchet_price_tick, mut cosigner_guarantee) = <Pallet<T> as BitcoinFissionLockProvider<
			T::AccountId,
			<T as Config>::Balance,
		>>::fission_satoshis(
			&context.owner,
			context.lock_id,
			fissioned_satoshis,
			lock.cosigner_guarantee.basis.microgons_at_target_per_btc,
			None,
		)
		.map_err(|_| BenchmarkError::Stop("failed to seed Fission allocation"))?;
		FissionByOwnerAndId::<T>::insert(
			&context.owner,
			0,
			Fission {
				liquid_id: 0,
				lock_id: context.lock_id,
				satoshis: fissioned_satoshis,
				microgons_at_target_per_btc: lock
					.cosigner_guarantee
					.basis
					.microgons_at_target_per_btc,
				last_ratchet_price_tick,
				liquidity_promised,
				cosigner_guarantee: cosigner_guarantee.clone(),
				created_at_argon_block: System::<T>::block_number(),
				ratchet_number: 0,
				last_updated_argon_block: System::<T>::block_number(),
			},
		);
		FissionIdsByLockId::<T>::try_mutate(context.lock_id, |fission_ids| {
			fission_ids.try_insert(0).map(|_| ())
		})
		.map_err(|_| BenchmarkError::Stop("failed to index benchmark Fission"))?;

		let rate = lock
			.cosigner_guarantee
			.basis
			.microgons_at_target_per_btc
			.saturating_mul(2u32.into());
		seed_microgons_at_target_per_btc_history::<T>(rate)?;
		let coupon = benchmark_fee_coupon::<T>(lock.vault_id)?;

		set_benchmark_lock_fission_guarantees(
			context.lock_id,
			&[(cosigner_guarantee.basis, cosigner_guarantee.clone())],
		);

		#[block]
		{
			<Pallet<T> as BitcoinFissionLockProvider<
				T::AccountId,
				<T as Config>::Balance,
			>>::update_fission_guarantee(
				&context.owner,
				context.lock_id,
				fissioned_satoshis,
				&mut cosigner_guarantee,
				rate,
				lock.cosigner_guarantee.basis.tick,
				Some(coupon),
			)
			.map_err(|_| BenchmarkError::Stop("Fission validation failed"))?;
		}

		Ok(())
	}

	#[benchmark]
	fn provider_calculate_liquidity_promised() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		seed_price_state(100_000, 1, 1);
		let fissioned_satoshis = benchmark_satoshis() / 2;
		let microgons_at_target_per_btc = benchmark_microgons_at_target_per_btc::<T>()?;
		let liquidity_promised;

		#[block]
		{
			liquidity_promised = <Pallet<T> as BitcoinFissionLockProvider<
				T::AccountId,
				<T as Config>::Balance,
			>>::calculate_liquidity_promised(
				fissioned_satoshis, microgons_at_target_per_btc
			)
			.map_err(|_| BenchmarkError::Stop("Fission liability calculation failed"))?;
		}

		assert!(!liquidity_promised.is_zero());
		Ok(())
	}

	#[benchmark]
	fn provider_get_lock_expiration() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_funded_lock::<T>(20)?;
		LocksById::<T>::mutate(context.lock_id, |lock| {
			fill_lock_collections::<T>(lock.as_mut().unwrap())
		});
		#[block]
		{
			<Pallet<T> as BitcoinFissionLockProvider<T::AccountId, <T as Config>::Balance>>::get_lock_expiration(context.lock_id)
			.map_err(|_| BenchmarkError::Stop("missing Lock expiration"))?;
		}
		Ok(())
	}

	#[benchmark]
	fn provider_calculate_fission_redemption() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		// Exercise the below-target curve, including its fixed-point division.
		seed_price_state(100_000, 1, 1_000);
		let satoshis = benchmark_satoshis();
		let cap = benchmark_microgons_at_target_per_btc::<T>()?;
		#[block]
		{
			// Bound both current-price redemption and the extension's caller-selected price.
			for rate in [None, Some(cap)] {
				<Pallet<T> as BitcoinFissionLockProvider<T::AccountId, <T as Config>::Balance>>::calculate_redemption_amount(satoshis, cap, rate)
					.map_err(|_| BenchmarkError::Stop("redemption quote unavailable"))?;
			}
		}
		Ok(())
	}

	// Measure the combined proof of the populated Lock and both expiration buckets.
	#[benchmark(pov_mode = Measured)]
	fn provider_fuse_satoshis() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_funded_lock::<T>(20)?;
		LocksById::<T>::mutate(context.lock_id, |lock| {
			let lock = lock.as_mut().unwrap();
			lock.cosigner_guarantee.basis.satoshis *= 2;
			lock.cosigner_guarantee.guaranteed_microgons *= 2u128.into();
			fill_lock_collections::<T>(lock);
		});
		let lock = LocksById::<T>::get(context.lock_id)
			.ok_or(BenchmarkError::Stop("missing benchmark lock"))?;
		let fissioned_satoshis = context.satoshis / 2;
		seed_microgons_at_target_per_btc_history::<T>(
			lock.cosigner_guarantee.basis.microgons_at_target_per_btc,
		)?;
		let (liquidity_promised, last_ratchet_price_tick, mut guarantee) = <Pallet<T> as BitcoinFissionLockProvider<
			T::AccountId,
			<T as Config>::Balance,
		>>::fission_satoshis(
			&context.owner,
			context.lock_id,
			fissioned_satoshis,
			lock.cosigner_guarantee.basis.microgons_at_target_per_btc,
			None,
		)
		.map_err(|_| BenchmarkError::Stop("failed to seed Fission allocation"))?;

		LocksById::<T>::mutate(context.lock_id, |lock| {
			fill_lock_collections::<T>(lock.as_mut().unwrap())
		});
		guarantee.fund_hold_extensions.clear();
		let held: u128 = guarantee.guaranteed_microgons.into();
		let per_hold = held / u128::from(MAX_SECURITIZATION_RELEASE_SCHEDULE_ENTRIES);
		for height in 1..=MAX_SECURITIZATION_RELEASE_SCHEDULE_ENTRIES {
			guarantee
				.fund_hold_extensions
				.try_insert(lock.vault_claim_height + u64::from(height), per_hold.into())
				.unwrap();
		}

		FissionByOwnerAndId::<T>::insert(
			&context.owner,
			0,
			Fission {
				liquid_id: 0,
				lock_id: context.lock_id,
				satoshis: fissioned_satoshis,
				microgons_at_target_per_btc: lock
					.cosigner_guarantee
					.basis
					.microgons_at_target_per_btc,
				last_ratchet_price_tick,
				liquidity_promised,
				cosigner_guarantee: guarantee.clone(),
				created_at_argon_block: System::<T>::block_number(),
				ratchet_number: 0,
				last_updated_argon_block: System::<T>::block_number(),
			},
		);
		FissionIdsByLockId::<T>::try_mutate(context.lock_id, |ids| ids.try_insert(0))
			.map_err(|_| BenchmarkError::Stop("failed to index benchmark Fission"))?;

		let new_height = T::BitcoinBlockHeightChange::get()
			.1
			.saturating_add(T::SecuritizationHoldBlocks::get())
			.saturating_add(1);
		let old_height = new_height - 1;
		LocksById::<T>::mutate(context.lock_id, |lock| {
			lock.as_mut().unwrap().securitization_hold_expiration_bitcoin_height = Some(old_height);
		});
		let mut upcoming: BoundedBTreeSet<BitcoinLockId, T::MaxConcurrentlyExpiringLocks> =
			BoundedBTreeSet::new();
		for n in 1..T::MaxConcurrentlyExpiringLocks::get() {
			upcoming.try_insert(u64::MAX - u64::from(n)).unwrap();
		}
		let mut previous = upcoming.clone();
		previous.try_insert(context.lock_id).unwrap();
		SecuritizationHoldExpirationsByBitcoinHeight::<T>::insert(old_height, previous);
		SecuritizationHoldExpirationsByBitcoinHeight::<T>::insert(new_height, upcoming);

		set_benchmark_lock_fission_guarantees(
			context.lock_id,
			&[(guarantee.basis, guarantee.clone())],
		);

		#[block]
		{
			<Pallet<T> as BitcoinFissionLockProvider<
				T::AccountId,
				<T as Config>::Balance,
			>>::fuse_satoshis(
				&context.owner,
				context.lock_id,
				fissioned_satoshis,
				guarantee,)
			.map_err(|_| BenchmarkError::Stop("Fission deallocation failed"))?;
		}

		assert_eq!(
			LocksById::<T>::get(context.lock_id)
				.ok_or(BenchmarkError::Stop("missing deallocated lock"))?
				.fissioned_satoshis,
			0
		);
		Ok(())
	}

	#[benchmark]
	fn provider_utxo_detected() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_unfunded_lock::<T>(11)?;
		let input_count = T::MaxUtxosPerLock::get();
		fund_lock_with_utxos::<T>(&context, input_count, 30_000)?;
		MinimumSatoshis::<T>::put(1);
		let release_script_pubkey = benchmark_script_pubkey(11)?;
		let bitcoin_network_fee = 1_000;
		let destination_satoshis = context.satoshis / 2;
		Pallet::<T>::request_release(
			RawOrigin::Signed(context.owner.clone()).into(),
			context.lock_id,
			release_script_pubkey,
			destination_satoshis,
			bitcoin_network_fee,
		)
		.map_err(|_| BenchmarkError::Stop("failed to seed partial release request"))?;
		let request = LockReleaseRequestsById::<T>::get(context.lock_id)
			.ok_or(BenchmarkError::Stop("missing release request"))?;
		let lock = LocksById::<T>::get(context.lock_id).unwrap();
		let releaser = Pallet::<T>::create_release_releaser(
			&lock,
			request.to_script_pubkey.clone(),
			request.destination_satoshis,
			request.change_satoshis,
		)
		.map_err(|_| BenchmarkError::Stop("release transaction failed"))?;
		let signatures = benchmark_signatures::<T>(releaser, 11)?;

		Pallet::<T>::cosign_release(
			RawOrigin::Signed(context.operator.clone()).into(),
			context.lock_id,
			signatures,
		)
		.map_err(|_| BenchmarkError::Stop("failed to seed partial release cosign"))?;
		let change_ref = UtxoRef { txid: request.expected_transaction_id.clone(), output_index: 1 };
		PendingPartialReleaseByLockId::<T>::insert(
			context.lock_id,
			PendingPartialRelease {
				release_number: request.release_number,
				expected_change_utxo_ref: change_ref.clone(),
				change_satoshis: request.change_satoshis,
			},
		);
		let expiration_height = LocksById::<T>::get(context.lock_id)
			.ok_or(BenchmarkError::Stop("missing partial release Lock"))?
			.vault_claim_height;
		seed_bitcoin_heights(expiration_height, expiration_height);

		#[block]
		{
			<Pallet<T> as BitcoinUtxoEvents<T::AccountId>>::utxo_detected(
				context.lock_id,
				change_ref,
				request.change_satoshis,
				expiration_height,
			)
			.map_err(|_| BenchmarkError::Stop("utxo_detected failed"))?;
		}

		assert!(!LocksById::<T>::contains_key(context.lock_id));
		assert!(!LockReleaseRequestsById::<T>::contains_key(context.lock_id));
		assert!(!PendingPartialReleaseByLockId::<T>::contains_key(context.lock_id));
		Ok(())
	}

	#[benchmark]
	fn provider_spent() -> Result<(), BenchmarkError> {
		reset_benchmark_environment::<T>();
		let context = create_funded_lock::<T>(16)?;
		MinimumSatoshis::<T>::put(1);
		let orphan_ref = benchmark_utxo_ref(1_104);
		let release_script_pubkey = benchmark_script_pubkey(11)?;
		seed_orphan_with_request::<T>(&context, orphan_ref)?;
		Pallet::<T>::request_release(
			RawOrigin::Signed(context.owner.clone()).into(),
			context.lock_id,
			release_script_pubkey,
			(context.satoshis / 2).saturating_sub(1_000),
			1_000,
		)
		.map_err(|_| BenchmarkError::Stop("failed to seed release request"))?;
		#[block]
		{
			let funding_ref = LocksById::<T>::get(context.lock_id)
				.and_then(|lock| lock.funding_utxos.keys().next().cloned())
				.ok_or(BenchmarkError::Stop("missing funding UTXO ref"))?;
			<Pallet<T> as BitcoinUtxoEvents<T::AccountId>>::spent(
				context.lock_id,
				funding_ref,
				T::BitcoinBlockHeightChange::get().1,
			)
			.map_err(|_| BenchmarkError::Stop("spent failed"))?;
		}

		assert!(!LocksById::<T>::contains_key(context.lock_id));
		assert!(!LockReleaseRequestsById::<T>::contains_key(context.lock_id));
		Ok(())
	}

	#[cfg(test)]
	mod tests {
		use super::*;

		#[test]
		fn closing_benchmark_includes_its_fission_in_the_position() {
			crate::mock::new_test_ext().execute_with(|| {
				assert!(Pallet::<crate::mock::Test>::test_bench_by_name(b"provider_fuse_satoshis")
					.is_ok());
			});
		}
	}
}

struct LockBenchmarkContext<T: Config> {
	owner: T::AccountId,
	operator: T::AccountId,
	lock_id: BitcoinLockId,
	satoshis: Satoshis,
}

fn reset_benchmark_environment<T: Config>()
where
	T::AccountId: Ord,
{
	reset_benchmark_price_provider_state();
	reset_benchmark_bitcoin_utxo_tracker_state();
	reset_benchmark_mining_clock();
	reset_benchmark_bitcoin_vault_provider_state();
	set_benchmark_lock_fission_guarantees::<T::Balance>(0, &[]);
	set_benchmark_price_provider_state(BenchmarkPriceProviderState::default());
	set_benchmark_bitcoin_utxo_tracker_state(BenchmarkBitcoinUtxoTrackerState {
		bitcoin_network: BitcoinNetwork::Regtest,
		bitcoin_block_height_change: (100, 100),
		..Default::default()
	});
	set_benchmark_mining_clock(BenchmarkMiningClock::default());
	System::<T>::set_block_number(1u32.into());
	NextBitcoinLockId::<T>::kill();
	MinimumSatoshis::<T>::put(benchmark_satoshis().saturating_sub(1));
	MicrogonsAtTargetPerBtcHistory::<T>::kill();
}

fn benchmark_satoshis() -> Satoshis {
	100_000_000
}

fn benchmark_vault_securitization() -> u128 {
	200_000_000_000
}

fn benchmark_microgons_at_target_per_btc<T: Config>() -> Result<T::Balance, BenchmarkError> {
	let market_rate = T::PriceProvider::get_btc_price_in_market_microgons(SATOSHIS_PER_BITCOIN)
		.ok_or(BenchmarkError::Stop("benchmark bitcoin price should be available"))?;
	let r = T::PriceProvider::get_redemption_r_value()
		.ok_or(BenchmarkError::Stop("benchmark redemption r value should be available"))?;
	Ok(r.saturating_mul_int(market_rate))
}

fn seed_microgons_at_target_per_btc_history<T: Config>(
	microgons_at_target_per_btc: T::Balance,
) -> Result<(), BenchmarkError> {
	let history = BoundedVec::try_from(vec![(T::CurrentTick::get(), microgons_at_target_per_btc)])
		.map_err(|_| BenchmarkError::Stop("benchmark microgons per btc history overflow"))?;
	MicrogonsAtTargetPerBtcHistory::<T>::put(history);
	Ok(())
}

fn benchmark_block_hash(seed: u8) -> H256Le {
	H256Le([seed; 32])
}

fn benchmark_fee_coupon<T: Config>(vault_id: VaultId) -> Result<FeeCoupon<T>, BenchmarkError> {
	let mut state = benchmark_bitcoin_vault_provider_state::<T::AccountId, T::Balance>();
	state
		.vaults
		.get_mut(&vault_id)
		.ok_or(BenchmarkError::Stop("missing benchmark vault"))?
		.delegate_account_id = Some(account("bitcoin-lock-delegate", 0, 0));
	set_benchmark_bitcoin_vault_provider_state(state);

	let signature = T::FeeCouponSignature::decode(
		&mut polkadot_sdk::sp_runtime::traits::TrailingZeroInput::zeroes(),
	)
	.map_err(|_| BenchmarkError::Stop("failed to decode benchmark fee coupon signature"))?;
	Ok(FeeCoupon {
		fee_discount: T::Balance::zero(),
		securitization_space_to_unreserve: T::Balance::zero(),
		expires_at_frame: T::CurrentFrameId::get(),
		nonce: 1,
		signature,
	})
}

fn benchmark_signature() -> Result<BitcoinSignature, BenchmarkError> {
	BitcoinSignature::try_from(vec![1u8; 73])
		.map_err(|_| BenchmarkError::Stop("benchmark bitcoin signature should fit"))
}

fn benchmark_utxo_ref(seed: u32) -> UtxoRef {
	UtxoRef { txid: benchmark_block_hash(seed as u8), output_index: seed }
}

fn benchmark_script_pubkey(seed: u8) -> Result<BitcoinScriptPubkey, BenchmarkError> {
	BitcoinScriptPubkey::try_from(vec![seed; 32])
		.map_err(|_| BenchmarkError::Stop("benchmark script pubkey should fit"))
}

fn benchmark_pubkey<T: Config>(seed_hint: u8) -> Result<CompressedBitcoinPubkey, BenchmarkError> {
	let mut seed = [0u8; 32];
	seed[0] = seed_hint;
	let xpriv = xpriv_from_seed(&seed, T::GetBitcoinNetwork::get())
		.map_err(|_| BenchmarkError::Stop("benchmark xpriv generation failed"))?;
	let xpub = derive_xpub(&xpriv, "m/84'/0'/0'")
		.map_err(|_| BenchmarkError::Stop("benchmark xpub derivation failed"))?;
	Ok(xpub.public_key.serialize().into())
}

fn benchmark_xpub<T: Config>(seed_hint: u8) -> Result<BitcoinXPub, BenchmarkError> {
	let mut seed = [0u8; 32];
	seed[0] = seed_hint;
	let xpriv = xpriv_from_seed(&seed, T::GetBitcoinNetwork::get())
		.map_err(|_| BenchmarkError::Stop("benchmark xpriv generation failed"))?;
	let xpub = derive_xpub(&xpriv, "m/84'/0'/0'")
		.map_err(|_| BenchmarkError::Stop("benchmark xpub derivation failed"))?;
	BitcoinXPub::try_from(OpaqueBitcoinXpub::from(xpub))
		.map_err(|_| BenchmarkError::Stop("benchmark xpub conversion failed"))
}

fn seed_price_state(btc_usd_price: u128, argon_usd_price: u128, argon_target_price: u128) {
	set_benchmark_price_provider_state(BenchmarkPriceProviderState {
		btc_price_in_usd: Some(FixedU128::saturating_from_integer(btc_usd_price)),
		argon_price_in_usd: Some(FixedU128::saturating_from_integer(argon_usd_price)),
		argonot_price_in_usd: Some(FixedU128::saturating_from_integer(argon_usd_price)),
		argon_target_price_in_usd: Some(FixedU128::saturating_from_integer(argon_target_price)),
		circulation: 1_000_000,
	});
}

fn seed_bitcoin_heights(previous_height: BitcoinHeight, current_height: BitcoinHeight) {
	let mut state = benchmark_bitcoin_utxo_tracker_state();
	state.bitcoin_block_height_change = (previous_height, current_height);
	set_benchmark_bitcoin_utxo_tracker_state(state);
}

fn create_vault<T>(
	operator: &T::AccountId,
	seed_hint: u8,
	securitization: u128,
) -> Result<VaultId, BenchmarkError>
where
	T: Config,
	T::AccountId: Ord,
{
	let vault_id = seed_hint as VaultId + 1;
	let terms = VaultTerms {
		bitcoin_annual_percent_rate: FixedU128::from_rational(110u128, 100u128),
		bitcoin_base_fee: 1_000u128.into(),
	};
	let vault = Vault {
		operator_account_id: operator.clone(),
		delegate_account_id: None,
		securitization: securitization.into(),
		securitization_target: securitization.into(),
		securitization_locked: T::Balance::zero(),
		flexible_securitization_locked: T::Balance::zero(),
		reserved_securitization_space: T::Balance::zero(),
		securitization_pending_activation: T::Balance::zero(),
		total_satoshis: 0,
		securitized_satoshis: 0,
		securitization_release_schedule: BoundedBTreeMap::default(),
		committed_microgons: T::Balance::zero(),
		is_closed: false,
		terms,
		pending_terms: None,
		opened_tick: 1,
	};
	let mut state = benchmark_bitcoin_vault_provider_state::<T::AccountId, T::Balance>();
	state.vaults.insert(vault_id, vault);
	state.vault_xpubs_by_id.insert(
		vault_id,
		(benchmark_xpub::<T>(seed_hint)?, benchmark_xpub::<T>(seed_hint.saturating_add(1))?),
	);
	set_benchmark_bitcoin_vault_provider_state(state);
	Ok(vault_id)
}

fn create_unfunded_lock<T>(seed_hint: u8) -> Result<LockBenchmarkContext<T>, BenchmarkError>
where
	T: Config,
	T::AccountId: Ord,
{
	let owner: T::AccountId = account("benchmark-lock-owner", seed_hint as u32, 0);
	let operator: T::AccountId = account("benchmark-vault-operator", seed_hint as u32, 0);
	let satoshis = benchmark_satoshis();
	let owner_pubkey = benchmark_pubkey::<T>(seed_hint.saturating_add(100))?;
	seed_price_state(100_000, 1, 1);
	seed_bitcoin_heights(100, 100);
	let vault_id = create_vault::<T>(&operator, seed_hint, benchmark_vault_securitization())?;
	Pallet::<T>::create_receive_address(
		RawOrigin::Signed(owner.clone()).into(),
		vault_id,
		satoshis,
		owner_pubkey,
		None,
	)
	.map_err(|_| BenchmarkError::Stop("failed to create benchmark lock"))?;
	let lock_id =
		NextBitcoinLockId::<T>::get().ok_or(BenchmarkError::Stop("missing benchmark utxo id"))?;
	Ok(LockBenchmarkContext { owner, operator, lock_id, satoshis })
}

fn create_funded_lock<T>(seed_hint: u8) -> Result<LockBenchmarkContext<T>, BenchmarkError>
where
	T: Config,
	T::AccountId: Ord,
{
	let context = create_unfunded_lock::<T>(seed_hint)?;
	fund_lock_with_utxos::<T>(&context, 1, 10_000u32.saturating_add(seed_hint as u32))?;
	Ok(context)
}

/// Saturate the decoded Lock collections used by provider reads and guarantee merging.
fn fill_lock_collections<T: Config>(lock: &mut LockedBitcoin<T>) {
	let count = T::MaxUtxosPerLock::get();
	lock.funding_utxos.clear();
	let per_utxo = lock.funded_satoshis / u64::from(count);
	for i in 0..count {
		let amount =
			if i + 1 == count { lock.funded_satoshis - per_utxo * u64::from(i) } else { per_utxo };
		lock.funding_utxos.try_insert(benchmark_utxo_ref(i), amount).unwrap();
	}
	let held: u128 = lock.cosigner_guarantee.guaranteed_microgons.into();
	let per_hold = held / u128::from(MAX_SECURITIZATION_RELEASE_SCHEDULE_ENTRIES);
	for height in 1..=MAX_SECURITIZATION_RELEASE_SCHEDULE_ENTRIES {
		lock.cosigner_guarantee
			.fund_hold_extensions
			.try_insert(lock.vault_claim_height + u64::from(height), per_hold.into())
			.unwrap();
	}
}

fn fund_lock_with_utxos<T>(
	context: &LockBenchmarkContext<T>,
	input_count: u32,
	first_seed: u32,
) -> Result<(), BenchmarkError>
where
	T: Config,
{
	if input_count == 0 || input_count > T::MaxUtxosPerLock::get() {
		return Err(BenchmarkError::Stop("invalid benchmark UTXO count"))
	}
	let satoshis_per_utxo = context.satoshis / input_count as u64;
	for index in 0..input_count {
		let satoshis = if index + 1 == input_count {
			context.satoshis.saturating_sub(satoshis_per_utxo.saturating_mul(index as u64))
		} else {
			satoshis_per_utxo
		};
		<Pallet<T> as BitcoinUtxoEvents<T::AccountId>>::utxo_detected(
			context.lock_id,
			benchmark_utxo_ref(first_seed.saturating_add(index)),
			satoshis,
			T::BitcoinBlockHeightChange::get().1,
		)
		.map_err(|_| BenchmarkError::Stop("failed to fund benchmark lock"))?;
	}
	Ok(())
}

fn seed_orphan<T>(
	context: &LockBenchmarkContext<T>,
	utxo_ref: UtxoRef,
) -> Result<(), BenchmarkError>
where
	T: Config,
{
	Pallet::<T>::orphaned_utxo_detected(context.lock_id, context.satoshis, utxo_ref)
		.map_err(|_| BenchmarkError::Stop("failed to seed orphan"))
}

fn seed_orphan_with_request<T>(
	context: &LockBenchmarkContext<T>,
	utxo_ref: UtxoRef,
) -> Result<(), BenchmarkError>
where
	T: Config,
{
	seed_orphan::<T>(context, utxo_ref.clone())?;
	Pallet::<T>::request_orphaned_utxo_release(
		RawOrigin::Signed(context.owner.clone()).into(),
		utxo_ref,
		benchmark_script_pubkey(9)?,
		1_000,
	)
	.map_err(|_| BenchmarkError::Stop("failed to seed orphan release request"))
}

fn seed_overdue_release_request<T>(
	context: &LockBenchmarkContext<T>,
	current_frame: FrameId,
) -> Result<(), BenchmarkError>
where
	T: Config,
{
	Pallet::<T>::request_release(
		RawOrigin::Signed(context.owner.clone()).into(),
		context.lock_id,
		benchmark_script_pubkey(10)?,
		context.satoshis.saturating_sub(1_000),
		1_000,
	)
	.map_err(|_| BenchmarkError::Stop("failed to seed release request"))?;
	let mut request = LockReleaseRequestsById::<T>::get(context.lock_id)
		.ok_or(BenchmarkError::Stop("missing seeded release request"))?;
	let cosign_due_frame = request.cosign_due_frame;
	LockCosignDueByFrame::<T>::mutate(cosign_due_frame, |entries| {
		entries.remove(&context.lock_id);
	});
	request.cosign_due_frame = current_frame;
	LockReleaseRequestsById::<T>::insert(context.lock_id, request);
	LockCosignDueByFrame::<T>::try_mutate(current_frame, |entries| {
		entries
			.try_insert(context.lock_id)
			.map_err(|_| BenchmarkError::Stop("overdue cosign set overflow"))
	})?;
	Ok(())
}

fn rollover_owner_signatures<T: Config>(
	lock_id: BitcoinLockId,
	fee: Satoshis,
) -> Result<BoundedVec<BitcoinSignature, T::MaxUtxosPerLock>, BenchmarkError> {
	let lock = LocksById::<T>::get(lock_id).unwrap();
	let destination = CosignScript::new(
		CosignScriptArgs {
			vault_pubkey: lock.vault_pubkey,
			vault_claim_pubkey: lock.vault_claim_pubkey,
			owner_pubkey: lock.owner_pubkey,
			vault_claim_height: 400 + T::LockDurationBlocks::get(),
			open_claim_height: 400 + T::LockDurationBlocks::get() + T::LockReclamationBlocks::get(),
			created_at_height: 400,
		},
		T::GetBitcoinNetwork::get().into(),
	)
	.map_err(|_| BenchmarkError::Stop("rollover destination script failed"))?;
	let releaser =
		Pallet::<T>::create_rollover_releaser(&lock, destination.get_script_pubkey(), fee)
			.map_err(|_| BenchmarkError::Stop("rollover transaction failed"))?;
	benchmark_signatures::<T>(releaser, 121)
}

fn benchmark_signatures<T: Config>(
	mut releaser: CosignReleaser,
	key_seed: u8,
) -> Result<BoundedVec<BitcoinSignature, T::MaxUtxosPerLock>, BenchmarkError> {
	let mut seed = [0u8; 32];
	seed[0] = key_seed;
	let xpriv = xpriv_from_seed(&seed, T::GetBitcoinNetwork::get())
		.map_err(|_| BenchmarkError::Stop("benchmark signing key failed"))?;
	releaser
		.sign_derived(xpriv, "m/84'/0'/0'".parse().unwrap())
		.map_err(|_| BenchmarkError::Stop("benchmark Bitcoin signing failed"))?
		.into_iter()
		.map(|(signature, _)| signature.try_into().unwrap())
		.collect::<Vec<BitcoinSignature>>()
		.try_into()
		.map_err(|_| BenchmarkError::Stop("too many benchmark signatures"))
}

fn rollover_request<T: Config>(
	context: &LockBenchmarkContext<T>,
	fee: Satoshis,
) -> Result<LockRolloverRequest<T>, BenchmarkError> {
	Pallet::<T>::request_rollover(
		RawOrigin::Signed(context.owner.clone()).into(),
		context.lock_id,
		400 + T::LockDurationBlocks::get(),
		fee,
		MicrogonsAtTargetPerBtcHistory::<T>::get().first().unwrap().1,
		u128::MAX.into(),
		rollover_owner_signatures::<T>(context.lock_id, fee)?,
	)?;
	Ok(LockRolloverRequestsById::<T>::get(context.lock_id).unwrap())
}

fn rollover_context<T>(
	inputs: u32,
	with_fissions: bool,
) -> Result<LockBenchmarkContext<T>, BenchmarkError>
where
	T: Config,
	T::AccountId: Ord,
{
	let context = create_unfunded_lock::<T>(21)?;
	fund_lock_with_utxos::<T>(&context, inputs, 40_000)?;
	let rate = benchmark_microgons_at_target_per_btc::<T>()?;
	let price_count = T::MaxBtcPriceTickAge::get();
	set_benchmark_mining_clock(BenchmarkMiningClock {
		current_tick: u64::from(price_count) + 1,
		..Default::default()
	});
	// Select the oldest eligible quote to measure a complete history scan and its proof.
	let history = (0..price_count)
		.map(|index| (u64::from(index) + 1, rate.saturating_add(index.into())))
		.collect::<Vec<_>>();
	MicrogonsAtTargetPerBtcHistory::<T>::put(
		BoundedVec::<_, T::MaxBtcPriceTickAge>::try_from(history).unwrap(),
	);
	MinimumSatoshis::<T>::put(1);
	let mut lock = LocksById::<T>::get(context.lock_id).unwrap();
	let first_hold = get_rounded_up_bitcoin_day_height(400 + T::LockDurationBlocks::get()) + 144;
	fill_guarantee_holds::<T>(&mut lock.cosigner_guarantee, first_hold);
	let mut guarantees = Vec::new();
	if with_fissions {
		let count = T::FissionsProvider::max_fissions_per_lock();
		let per_fission = context.satoshis / 2 / u64::from(count);
		lock.fissioned_satoshis = per_fission * u64::from(count);
		for _ in 0..count {
			let basis = BitcoinSecuritizationBasis {
				satoshis: per_fission,
				..lock.cosigner_guarantee.basis
			};
			let amount = basis.btc_value_in_microgons();
			let mut guarantee = CosignerGuarantee {
				basis,
				guaranteed_microgons: amount,
				fund_hold_extensions: Default::default(),
			};
			fill_guarantee_holds::<T>(&mut guarantee, first_hold);
			guarantees.push((basis, guarantee));
		}
	}
	set_benchmark_lock_fission_guarantees(context.lock_id, &guarantees);
	let mut state =
		benchmark_bitcoin_vault_provider_state::<T::AccountId, <T as Config>::Balance>();
	let vault = state.vaults.get_mut(&lock.vault_id).unwrap();
	vault.securitization_release_schedule.clear();
	let extra = guarantees.iter().fold(<T as Config>::Balance::zero(), |total, (_, guarantee)| {
		total.saturating_add(guarantee.guaranteed_microgons)
	});
	vault.securitization_locked =
		lock.cosigner_guarantee.guaranteed_microgons.saturating_add(extra);
	vault.securitization_pending_activation = vault
		.securitization_locked
		.saturating_sub(lock.lock_held_securitization().activated_securitization)
		.saturating_sub(extra);
	for guarantee in core::iter::once(&lock.cosigner_guarantee)
		.chain(guarantees.iter().map(|(_, guarantee)| guarantee))
	{
		vault
			.update_locked_commitments(
				guarantee,
				lock.vault_claim_height,
				0u128.into(),
				guarantee.guaranteed_microgons,
				true,
			)
			.map_err(|_| BenchmarkError::Stop("rollover commitment fixture overflow"))?;
	}
	set_benchmark_bitcoin_vault_provider_state(state);
	LocksById::<T>::insert(context.lock_id, lock);
	seed_bitcoin_heights(400, 400);
	let request_expiry =
		(400 + T::RolloverRequestLifetimeBlocks::get()).min(100 + T::LockDurationBlocks::get());
	LockRolloverExpirationsByBitcoinHeight::<T>::mutate(request_expiry, |ids| {
		fill_expiration_bucket::<T>(ids, 1);
	});
	LockExpirationsByBitcoinHeight::<T>::mutate(400 + T::LockDurationBlocks::get(), |ids| {
		fill_expiration_bucket::<T>(ids, 1);
	});
	Ok(context)
}

fn fill_expiration_bucket<T: Config>(
	ids: &mut BoundedBTreeSet<BitcoinLockId, T::MaxConcurrentlyExpiringLocks>,
	free_slots: u32,
) {
	let count = T::MaxConcurrentlyExpiringLocks::get().saturating_sub(free_slots) as usize;
	let mut id = BitcoinLockId::MAX;
	while ids.len() < count {
		ids.try_insert(id).unwrap();
		id -= 1;
	}
}

fn fill_guarantee_holds<T: Config>(
	guarantee: &mut CosignerGuarantee<T::Balance>,
	first_height: BitcoinHeight,
) {
	let total: u128 = guarantee.guaranteed_microgons.into();
	let entries = MAX_SECURITIZATION_RELEASE_SCHEDULE_ENTRIES;
	let per_hold = total / u128::from(entries);
	for index in 0..entries {
		let amount =
			if index + 1 == entries { total - per_hold * u128::from(index) } else { per_hold };
		guarantee
			.fund_hold_extensions
			.try_insert(first_height + 144 * u64::from(index), amount.into())
			.unwrap();
	}
}

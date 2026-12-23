#![allow(clippy::zero_prefixed_literal)]
#![allow(clippy::multiple_bound_locations)]
#![allow(clippy::inconsistent_digit_grouping)]

use codec::Encode;
use pallet_bitcoin_fissions::{Error as FissionError, FissionByOwnerAndId, FissionIdsByLockId};
use pallet_prelude::*;

use crate::{
	mock::*,
	pallet::{
		LastFeeCouponNonceByVaultAndAccount, LastProcessedSecuritizationHoldBitcoinHeight,
		LastRetriedLockExpiration, LockCosignDueByFrame, LockIdsByOwnerAccount, LockIdsByVaultId,
		LockReleaseCosignHeightById, LockReleaseRequestsById, LocksById, PendingLockExpirations,
		PendingPartialReleaseByLockId, SecuritizationHoldExpirationsByBitcoinHeight,
	},
	Error, Event, FeeCoupon, LockExpirationsByBitcoinHeight, LockOptions, LockReleaseCosignHeight,
	MicrogonsAtTargetPerBtcHistory, OrphanedUtxoExpirationByFrame, OrphanedUtxosByAccount,
	PendingPartialRelease, FEE_COUPON_MESSAGE_KEY,
};
use argon_bitcoin::{Amount, CosignReleaser, CosignScriptArgs, ReleaseStep};
use argon_primitives::{
	bitcoin::{
		BitcoinBlock, BitcoinLockId, BitcoinScriptPubkey, BitcoinSignature,
		CompressedBitcoinPubkey, H256Le, LiquidRepayPrices, Satoshis, UtxoRef,
		SATOSHIS_PER_BITCOIN,
	},
	inherents::{BitcoinUtxoFunding, BitcoinUtxoSyncV2},
	providers::{BitcoinFissionLockError, BitcoinFissionLockProvider},
	vault::BitcoinSecuritizationBasis,
	BitcoinFissionsProvider, BitcoinUtxoEvents, BitcoinUtxoTracker, PriceProvider,
	MICROGONS_PER_ARGON,
};

const FEE_COUPON_TARGET_RATE: Balance = 62_000 * MICROGONS_PER_ARGON;

fn spent(lock_id: BitcoinLockId) -> DispatchResult {
	let Some(lock) = LocksById::<Test>::get(lock_id) else { return Ok(()) };
	let utxo_ref = lock.funding_utxos.keys().next().cloned().or_else(|| {
		OrphanedUtxosByAccount::<Test>::iter_prefix(lock.owner_account)
			.find_map(|(utxo_ref, orphan)| (orphan.lock_id == lock_id).then_some(utxo_ref))
	});
	let utxo_ref = utxo_ref.expect("spent test requires a tracked funding or orphan UTXO");
	<BitcoinLocks as BitcoinUtxoEvents<u64>>::spent(
		lock_id,
		utxo_ref,
		BitcoinBlockHeightChange::get().1,
	)
	.map(|_| ())
}

#[test]
fn create_receive_address_stores_lock_accounting() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		#[cfg(feature = "try-runtime")]
		<BitcoinLocks as frame_support::traits::OnGenesis>::on_genesis();
		System::set_block_number(1);

		set_argons(2, 2_000_000);
		let pubkey = CompressedBitcoinPubkey([1; 33]);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			None
		));
		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.owner_account, 2);
		assert_eq!(lock.funded_satoshis, 0);
		assert_eq!(lock.fissioned_satoshis, 0);
		assert_eq!(lock.cosigner_guarantee.basis.satoshis, SATOSHIS_PER_BITCOIN);
		assert_eq!(
			lock.cosigner_guarantee.basis.microgons_at_target_per_btc,
			StaticPriceProvider::get_btc_price_in_target_microgons(SATOSHIS_PER_BITCOIN)
				.expect("should have price")
		);

		assert_eq!(WatchedUtxosById::get().len(), 1);
		assert!(LockExpirationsByBitcoinHeight::<Test>::get(lock.vault_claim_height).contains(&1));
		assert!(LockIdsByVaultId::<Test>::contains_key(1, 1));
		#[cfg(feature = "try-runtime")]
		assert_ok!(BitcoinLocks::try_state(1));
	});
}

#[test]
fn create_receive_address_uses_the_redemption_curve_for_securitization() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		let target_rate = 500_000 * MICROGONS_PER_ARGON;
		ArgonPriceInUsd::set(Some(FixedU128::from_float(1.0)));
		ArgonTargetPriceInUsd::set(Some(FixedU128::from_float(1.1)));
		DefaultVault::mutate(|vault| vault.securitization = 600_000 * MICROGONS_PER_ARGON);
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((1, target_rate));
		});
		set_argons(2, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			Some(LockOptions { microgons_at_target_per_btc: target_rate, fee_coupon: None }),
		));

		let lock = LocksById::<Test>::get(1).expect("lock");
		assert_eq!(lock.cosigner_guarantee.guaranteed_microgons, 491_735_537_190);
		assert_eq!(
			DefaultVault::get().securitization_locked,
			lock.cosigner_guarantee.guaranteed_microgons
		);
		assert_eq!(
			lock.security_fees,
			FixedU128::from_float(0.1)
				.saturating_mul_int(lock.cosigner_guarantee.guaranteed_microgons)
		);
	});
}

#[test]
fn first_output_funds_without_creating_liquidity() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));

		let funded_satoshis = SATOSHIS_PER_BITCOIN - 3_000;
		assert_ok!(funding_received(1, funded_satoshis));

		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.funded_satoshis, funded_satoshis);
		assert_eq!(lock.fissioned_satoshis, 0);
	});
}

#[test]
fn multiple_outputs_fill_one_securitization_hold() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		#[cfg(feature = "try-runtime")]
		<BitcoinLocks as frame_support::traits::OnGenesis>::on_genesis();
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		let expiration_height = LocksById::<Test>::get(1)
			.unwrap()
			.securitization_hold_expiration_bitcoin_height
			.unwrap_or_default();
		let first_ref = UtxoRef { txid: H256Le([1; 32]), output_index: 0 };
		let second_ref = UtxoRef { txid: H256Le([2; 32]), output_index: 1 };

		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			first_ref.clone(),
			40_000_000,
			12,
		));
		let partially_funded = LocksById::<Test>::get(1).unwrap();
		assert_eq!(partially_funded.funded_satoshis, 40_000_000);
		assert_eq!(partially_funded.funding_utxos.get(&first_ref), Some(&40_000_000));
		assert!(SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(expiration_height)
			.contains(&1));

		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			second_ref.clone(),
			60_000_000,
			13,
		));
		let funded = LocksById::<Test>::get(1).unwrap();
		assert_eq!(funded.funded_satoshis, SATOSHIS_PER_BITCOIN);
		assert_eq!(funded.funding_utxos.get(&first_ref), Some(&40_000_000));
		assert_eq!(funded.funding_utxos.get(&second_ref), Some(&60_000_000));
		assert!(!SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(expiration_height)
			.contains(&1));
		assert!(OrphanedUtxosByAccount::<Test>::iter().next().is_none());

		let vault = DefaultVault::get();
		assert_eq!(vault.securitized_satoshis, SATOSHIS_PER_BITCOIN);
		assert_eq!(vault.securitization_pending_activation, 0);
		#[cfg(feature = "try-runtime")]
		assert_ok!(BitcoinLocks::try_state(1));
	});
}

#[test]
fn outputs_over_the_lock_limit_are_orphaned() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));

		for value in 1..=10 {
			assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
				1,
				UtxoRef { txid: H256Le([value; 32]), output_index: 0 },
				1_000_000,
				12,
			));
		}
		let overflow_ref = UtxoRef { txid: H256Le([11; 32]), output_index: 0 };
		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			overflow_ref.clone(),
			1_000_000,
			12,
		));

		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.funding_utxos.len(), 10);
		assert_eq!(lock.funded_satoshis, 10_000_000);
		assert!(OrphanedUtxosByAccount::<Test>::contains_key(2, &overflow_ref));
		System::assert_has_event(
			Event::<Test>::OrphanedUtxoReceived {
				lock_id: 1,
				utxo_ref: overflow_ref,
				vault_id: 1,
				satoshis: 1_000_000,
			}
			.into(),
		);
	});
}

#[test]
fn release_request_freezes_funding_utxos() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		let secp = bitcoin::secp256k1::Secp256k1::new();
		let owner_pubkey =
			bitcoin::secp256k1::SecretKey::new(&mut bitcoin::secp256k1::rand::thread_rng())
				.public_key(&secp)
				.serialize();
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			owner_pubkey.into(),
			None,
		));
		let funding_ref = UtxoRef { txid: H256Le([1; 32]), output_index: 0 };
		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			funding_ref.clone(),
			SATOSHIS_PER_BITCOIN,
			12,
		));
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(2),
			1,
			make_script_pubkey(&[2; 32]),
			SATOSHIS_PER_BITCOIN - 1_000,
			1_000,
		));

		let late_ref = UtxoRef { txid: H256Le([2; 32]), output_index: 1 };
		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			late_ref.clone(),
			10_000,
			13,
		));

		let lock = LocksById::<Test>::get(1).expect("lock");
		assert_eq!(lock.funded_satoshis, SATOSHIS_PER_BITCOIN);
		assert_eq!(lock.funding_utxos.len(), 1);
		assert_eq!(lock.funding_utxos.get(&funding_ref), Some(&SATOSHIS_PER_BITCOIN));
		assert!(!lock.funding_utxos.contains_key(&late_ref));
		assert_eq!(
			OrphanedUtxosByAccount::<Test>::get(2, &late_ref)
				.expect("late output should be orphaned")
				.satoshis,
			10_000,
		);

		let signature = BitcoinSignature(BoundedVec::truncate_from([0u8; 73].to_vec()));
		assert_ok!(BitcoinLocks::cosign_release(
			RuntimeOrigin::signed(1),
			1,
			BoundedVec::truncate_from(vec![signature]),
		));
	});
}

#[test]
fn partial_release_keeps_the_lock_pending_until_the_bitcoin_transaction_is_observed() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		#[cfg(feature = "try-runtime")]
		<BitcoinLocks as frame_support::traits::OnGenesis>::on_genesis();
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		let secp = bitcoin::secp256k1::Secp256k1::new();
		let owner_pubkey =
			bitcoin::secp256k1::SecretKey::new(&mut bitcoin::secp256k1::rand::thread_rng())
				.public_key(&secp)
				.serialize();
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			owner_pubkey.into(),
			None,
		));
		for (utxo_ref, satoshis) in [
			(UtxoRef { txid: H256Le([1; 32]), output_index: 0 }, 40_000_000),
			(UtxoRef { txid: H256Le([2; 32]), output_index: 1 }, 60_000_000),
		] {
			assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
				1, utxo_ref, satoshis, 12,
			));
		}
		let lock = LocksById::<Test>::get(1).expect("lock");
		let collateral = lock.cosigner_guarantee.guaranteed_microgons;
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(2, 1).activated_securitization,
			collateral
		);
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(2, 1).allocated_securitization,
			collateral
		);
		let target_rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, target_rate));
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			40_000_000,
			target_rate,
			None
		));

		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(2),
			1,
			make_script_pubkey(&[3; 32]),
			30_000_000,
			1_000,
		));
		let request = LockReleaseRequestsById::<Test>::get(1).expect("release request");
		assert_eq!(request.release_number, 1);
		assert_eq!(request.destination_satoshis, 30_000_000);
		assert_eq!(request.change_satoshis, 69_999_000);
		assert_eq!(
			request.cosign_due_frame,
			CurrentFrameId::get() + LockReleaseCosignDeadlineFrames::get()
		);
		let transaction_id = request.expected_transaction_id;
		let signature = BitcoinSignature(BoundedVec::truncate_from([0u8; 73].to_vec()));
		assert_ok!(BitcoinLocks::cosign_release(
			RuntimeOrigin::signed(1),
			1,
			BoundedVec::truncate_from(vec![signature.clone(), signature]),
		));

		assert!(LocksById::<Test>::contains_key(1));
		#[cfg(feature = "try-runtime")]
		assert_ok!(BitcoinLocks::try_state(1));
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(2, 1).activated_securitization,
			collateral
		);
		assert!(!LockReleaseRequestsById::<Test>::contains_key(1));
		assert_eq!(
			LockReleaseCosignHeightById::<Test>::get(1),
			Some(LockReleaseCosignHeight {
				cosign_height: 1,
				previous_cosign_height: None,
				release_number: 1,
			})
		);

		let change_ref = UtxoRef { txid: transaction_id.clone(), output_index: 1 };
		assert_eq!(
			PendingPartialReleaseByLockId::<Test>::get(1),
			Some(PendingPartialRelease {
				release_number: 1,
				expected_change_utxo_ref: change_ref.clone(),
				change_satoshis: 69_999_000,
			})
		);
		assert_noop!(
			BitcoinLocks::request_release(
				RuntimeOrigin::signed(2),
				1,
				make_script_pubkey(&[4; 32]),
				10_000_000,
				1_000,
			),
			Error::<Test>::LockInProcessOfRelease
		);
		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			change_ref.clone(),
			69_999_000,
			13,
		));

		let lock = LocksById::<Test>::get(1).expect("partial release keeps the Lock");
		assert_eq!(lock.funded_satoshis, 69_999_000);
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(2, 1).activated_securitization,
			lock.total_securitization(1).activated_securitization
		);
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(2, 1).allocated_securitization,
			DefaultVault::get().securitization_locked
		);
		assert_eq!(lock.fissioned_satoshis, 40_000_000);
		assert_eq!(lock.funding_utxos.len(), 1);
		assert_eq!(lock.funding_utxos.get(&change_ref), Some(&69_999_000));
		assert!(!LockReleaseRequestsById::<Test>::contains_key(1));
		assert!(!PendingPartialReleaseByLockId::<Test>::contains_key(1));
		assert_eq!(
			LockReleaseCosignHeightById::<Test>::get(1),
			Some(LockReleaseCosignHeight {
				cosign_height: 1,
				previous_cosign_height: None,
				release_number: 1,
			})
		);
		assert_eq!(DefaultVault::get().securitized_satoshis, 69_999_000);
		assert!(FissionByOwnerAndId::<Test>::contains_key(2, 0));
		#[cfg(feature = "try-runtime")]
		assert_ok!(BitcoinLocks::try_state(1));
		System::assert_has_event(
			Event::<Test>::BitcoinSpentAfterRelease {
				lock_id: 1,
				vault_id: 1,
				release_number: 1,
				bitcoin_height: 13,
			}
			.into(),
		);

		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(2),
			1,
			make_script_pubkey(&[4; 32]),
			10_000_000,
			1_000,
		));
		System::set_block_number(2);
		let second_request =
			LockReleaseRequestsById::<Test>::get(1).expect("second release request");
		assert_eq!(second_request.release_number, 2);
		assert_ne!(second_request.expected_transaction_id, transaction_id);
		let second_change_ref =
			UtxoRef { txid: second_request.expected_transaction_id.clone(), output_index: 1 };
		assert_ok!(BitcoinLocks::cosign_release(
			RuntimeOrigin::signed(1),
			1,
			BoundedVec::truncate_from(vec![BitcoinSignature(BoundedVec::truncate_from(
				[0u8; 73].to_vec()
			))]),
		));
		assert!(!LockReleaseRequestsById::<Test>::contains_key(1));
		assert_eq!(
			PendingPartialReleaseByLockId::<Test>::get(1),
			Some(PendingPartialRelease {
				release_number: 2,
				expected_change_utxo_ref: second_change_ref,
				change_satoshis: 59_998_000,
			})
		);
		assert_eq!(
			LockReleaseCosignHeightById::<Test>::get(1),
			Some(LockReleaseCosignHeight {
				cosign_height: 2,
				previous_cosign_height: Some(1),
				release_number: 2,
			})
		);
	});
}

#[test]
fn partial_release_shrinks_the_lock_guarantee_and_preserves_assigned_fissions() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 1_000_000 * MICROGONS_PER_ARGON);
		let bitcoin = SATOSHIS_PER_BITCOIN / 10;
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			3 * bitcoin,
			DefaultVaultBitcoinPubkey::get().into(),
			None,
		));
		assert_ok!(funding_received(1, 3 * bitcoin));
		let rate = LocksById::<Test>::get(1)
			.unwrap()
			.cosigner_guarantee
			.basis
			.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|history| {
			history.try_push((12, rate)).unwrap();
			history.try_push((13, 2 * rate)).unwrap();
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			bitcoin,
			rate,
			None
		));
		assert_ok!(BitcoinFissions::ratchet(RuntimeOrigin::signed(2), 0, 2 * rate, None));

		assert_ok!(BitcoinFissions::close(RuntimeOrigin::signed(2), 0));
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			1,
			78,
			1,
			bitcoin,
			rate,
			None
		));
		let assigned = FissionByOwnerAndId::<Test>::get(2, 1).unwrap();
		let before = LocksById::<Test>::get(1).unwrap();
		let weak = before.cosigner_guarantee.clone();
		let vault_before = DefaultVault::get();

		let withdrawn = bitcoin / 2;
		let bitcoin_network_fee = 1_000;
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(2),
			1,
			make_script_pubkey(&[3; 32]),
			withdrawn - bitcoin_network_fee,
			bitcoin_network_fee,
		));
		let request = LockReleaseRequestsById::<Test>::get(1).unwrap();
		let change_ref = UtxoRef { txid: request.expected_transaction_id, output_index: 1 };
		assert_ok!(BitcoinLocks::cosign_release(
			RuntimeOrigin::signed(1),
			1,
			BoundedVec::truncate_from(vec![BitcoinSignature(BoundedVec::truncate_from(
				[0u8; 73].to_vec()
			))]),
		));
		assert_eq!(
			LocksById::<Test>::get(1).unwrap().cosigner_guarantee,
			before.cosigner_guarantee
		);
		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			change_ref,
			3 * bitcoin - withdrawn,
			14,
		));

		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.funded_satoshis, 3 * bitcoin - withdrawn);
		assert_eq!(lock.fissioned_satoshis, bitcoin);
		assert_eq!(FissionByOwnerAndId::<Test>::get(2, 1), Some(assigned.clone()));
		let retained = &lock.cosigner_guarantee;
		assert_eq!(
			retained.basis.satoshis,
			(3 * bitcoin - withdrawn - bitcoin).min(weak.basis.satoshis)
		);
		assert_eq!(
			retained.guaranteed_microgons,
			weak.securitization_for_satoshis(retained.basis.satoshis)
		);
		assert!(lock.securitization_hold_expiration_bitcoin_height.is_none());
		assert_eq!(lock.security_fees, before.security_fees);
		assert_eq!(lock.coupon_paid_fees, before.coupon_paid_fees);
		let vault = DefaultVault::get();
		assert_eq!(vault.total_satoshis, lock.funded_satoshis);
		assert_eq!(
			vault.securitized_satoshis,
			lock.funding_and_securitization().securitized_satoshis +
				assigned.cosigner_guarantee.securitized_satoshis(assigned.satoshis)
		);
		assert_eq!(vault.securitization_pending_activation, 0);
		assert_eq!(
			vault.securitization_locked,
			vault_before.securitization_locked - weak.guaranteed_microgons +
				retained.guaranteed_microgons
		);
		assert_eq!(
			vault.get_relock_capacity(),
			vault_before.get_relock_capacity() + weak.guaranteed_microgons -
				retained.guaranteed_microgons
		);
		assert_eq!(
			vault.get_activated_securitization(),
			lock.total_securitization(1).activated_securitization
		);
	});
}

#[test]
fn partial_release_preserves_the_funding_window_then_expires_to_remaining_bitcoin() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			DefaultVaultBitcoinPubkey::get().into(),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN / 2));
		let before = LocksById::<Test>::get(1).unwrap();
		let deadline = before.securitization_hold_expiration_bitcoin_height.unwrap();

		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(2),
			1,
			make_script_pubkey(&[3; 32]),
			10_000_000,
			1_000,
		));
		let request = LockReleaseRequestsById::<Test>::get(1).unwrap();
		let signature = BitcoinSignature(BoundedVec::truncate_from(vec![0; 73]));
		assert_ok!(BitcoinLocks::cosign_release(
			RuntimeOrigin::signed(1),
			1,
			BoundedVec::truncate_from(vec![signature]),
		));
		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			UtxoRef { txid: request.expected_transaction_id, output_index: 1 },
			request.change_satoshis,
			14,
		));

		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.cosigner_guarantee, before.cosigner_guarantee);
		assert_eq!(lock.securitization_hold_expiration_bitcoin_height, Some(deadline));
		assert!(SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(deadline).contains(&1));
		assert_eq!(lock.funded_satoshis, request.change_satoshis);
		let activated = lock.funding_and_securitization().activated_securitization;
		let vault = DefaultVault::get();
		assert_eq!(vault.total_satoshis, request.change_satoshis);
		assert_eq!(vault.securitized_satoshis, request.change_satoshis);
		assert_eq!(vault.securitization_locked, before.cosigner_guarantee.guaranteed_microgons);
		assert_eq!(vault.get_activated_securitization(), activated);
		let position = MockTreasuryPositionProvider::bitcoin_position(2, 1);
		assert_eq!(position.activated_securitization, activated);
		assert_eq!(position.allocated_securitization, vault.securitization_locked);

		BitcoinBlockHeightChange::set((deadline, deadline + 1));
		BitcoinLocks::on_initialize(2);

		let expired = LocksById::<Test>::get(1).unwrap();
		assert!(expired.securitization_hold_expiration_bitcoin_height.is_none());
		assert!(SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(deadline).is_empty());
		assert_eq!(expired.cosigner_guarantee.basis.satoshis, request.change_satoshis);
		assert_eq!(expired.cosigner_guarantee.guaranteed_microgons, activated);
		assert_eq!(DefaultVault::get().securitization_locked, activated);
		assert_eq!(DefaultVault::get().securitization_pending_activation, 0);
		let position = MockTreasuryPositionProvider::bitcoin_position(2, 1);
		assert_eq!(position.activated_securitization, activated);
		assert_eq!(position.allocated_securitization, activated);
	});
}

#[test]
fn cosigned_partial_release_expires_after_late_change_is_observed() {
	set_bitcoin_height(1);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			DefaultVaultBitcoinPubkey::get().into(),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(2),
			1,
			make_script_pubkey(&[5; 32]),
			30_000_000,
			1_000,
		));
		let request = LockReleaseRequestsById::<Test>::get(1).expect("release request");
		let change_satoshis = request.change_satoshis;
		let change_ref = UtxoRef { txid: request.expected_transaction_id.clone(), output_index: 1 };
		let signature = BitcoinSignature(BoundedVec::truncate_from([0u8; 73].to_vec()));
		assert_ok!(BitcoinLocks::cosign_release(
			RuntimeOrigin::signed(1),
			1,
			BoundedVec::truncate_from(vec![signature]),
		));
		let expiration_height = LocksById::<Test>::get(1).expect("lock").vault_claim_height;

		BitcoinBlockHeightChange::set((expiration_height, expiration_height.saturating_add(1)));
		BitcoinLocks::on_initialize(2);

		assert!(LocksById::<Test>::contains_key(1));
		assert!(!LockReleaseRequestsById::<Test>::contains_key(1));
		assert_eq!(
			PendingPartialReleaseByLockId::<Test>::get(1),
			Some(PendingPartialRelease {
				release_number: 1,
				expected_change_utxo_ref: change_ref.clone(),
				change_satoshis,
			})
		);
		assert!(WatchedUtxosById::get().contains_key(&1));

		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			change_ref.clone(),
			change_satoshis,
			expiration_height.saturating_sub(1),
		));

		assert!(!LocksById::<Test>::contains_key(1));
		assert!(!LockReleaseRequestsById::<Test>::contains_key(1));
		assert!(!PendingPartialReleaseByLockId::<Test>::contains_key(1));
		assert_eq!(
			LockReleaseCosignHeightById::<Test>::get(1),
			Some(LockReleaseCosignHeight {
				cosign_height: 1,
				previous_cosign_height: None,
				release_number: 1,
			})
		);
		assert!(!WatchedUtxosById::get().contains_key(&1));
	});
}

#[test]
fn partial_release_change_settles_if_the_cosign_block_was_reorged() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			DefaultVaultBitcoinPubkey::get().into(),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(2),
			1,
			make_script_pubkey(&[5; 32]),
			30_000_000,
			1_000,
		));
		let request = LockReleaseRequestsById::<Test>::get(1).expect("release request");
		let change_ref = UtxoRef { txid: request.expected_transaction_id.clone(), output_index: 1 };
		let signature = BitcoinSignature(BoundedVec::truncate_from([0u8; 73].to_vec()));
		assert_ok!(BitcoinLocks::cosign_release(
			RuntimeOrigin::signed(1),
			1,
			BoundedVec::truncate_from(vec![signature]),
		));

		// Model canonical state after the Argon cosign block is reorged, while its published
		// Bitcoin signatures remain usable and the exact transaction later confirms.
		PendingPartialReleaseByLockId::<Test>::remove(1);
		LockReleaseCosignHeightById::<Test>::remove(1);
		LockReleaseRequestsById::<Test>::insert(1, request.clone());
		LockCosignDueByFrame::<Test>::mutate(request.cosign_due_frame, |locks| {
			locks.try_insert(1).expect("release deadline has capacity");
		});

		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			change_ref.clone(),
			request.change_satoshis,
			13,
		));

		let lock = LocksById::<Test>::get(1).expect("partial release keeps the Lock");
		assert_eq!(lock.funding_utxos.get(&change_ref), Some(&request.change_satoshis));
		assert!(!LockReleaseRequestsById::<Test>::contains_key(1));
		assert!(!LockCosignDueByFrame::<Test>::get(request.cosign_due_frame).contains(&1));
		assert!(!LockReleaseCosignHeightById::<Test>::contains_key(1));
	});
}

#[test]
fn partial_release_rejects_invalid_destination_and_change_amounts() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			DefaultVaultBitcoinPubkey::get().into(),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let lock = LocksById::<Test>::get(1).expect("lock");
		let lock_script: bitcoin::ScriptBuf = lock.utxo_script_pubkey.into();

		assert_noop!(
			BitcoinLocks::request_release(
				RuntimeOrigin::signed(2),
				1,
				make_script_pubkey(&[0x6a]),
				0,
				1_000,
			),
			Error::<Test>::InvalidBitcoinReleaseAmount
		);
		assert_noop!(
			BitcoinLocks::request_release(
				RuntimeOrigin::signed(2),
				1,
				make_script_pubkey(&[4; 32]),
				1,
				1_000,
			),
			Error::<Test>::InvalidBitcoinReleaseAmount
		);
		assert_noop!(
			BitcoinLocks::request_release(
				RuntimeOrigin::signed(2),
				1,
				make_script_pubkey(&[4; 32]),
				SATOSHIS_PER_BITCOIN,
				1,
			),
			Error::<Test>::InvalidBitcoinReleaseAmount
		);
		assert_noop!(
			BitcoinLocks::request_release(
				RuntimeOrigin::signed(2),
				1,
				make_script_pubkey(&[4; 32]),
				SATOSHIS_PER_BITCOIN - MinimumLockSatoshis::get(),
				1,
			),
			Error::<Test>::BitcoinReleaseChangeBelowMinimum
		);
		assert_noop!(
			BitcoinLocks::request_release(
				RuntimeOrigin::signed(2),
				1,
				lock_script.into(),
				SATOSHIS_PER_BITCOIN - 1_000,
				1_000,
			),
			Error::<Test>::BitcoinReleaseDestinationIsLockScript
		);
	});
}

#[test]
fn minimum_satoshis_cannot_be_set_below_p2wsh_dust() {
	new_test_ext().execute_with(|| {
		assert_noop!(
			BitcoinLocks::admin_modify_minimum_locked_sats(RuntimeOrigin::root(), 329),
			Error::<Test>::BitcoinReleaseChangeBelowMinimum
		);
		assert_ok!(BitcoinLocks::admin_modify_minimum_locked_sats(RuntimeOrigin::root(), 330));
	});
}

#[test]
fn minimum_satoshis_cannot_increase_while_a_release_is_pending() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			DefaultVaultBitcoinPubkey::get().into(),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(2),
			1,
			make_script_pubkey(&[4; 32]),
			30_000_000,
			1_000,
		));
		let request = LockReleaseRequestsById::<Test>::get(1).expect("release request");
		let change_ref = UtxoRef { txid: request.expected_transaction_id.clone(), output_index: 1 };
		let required_change = request.change_satoshis;
		let too_high = required_change.saturating_add(1);

		assert_noop!(
			BitcoinLocks::admin_modify_minimum_locked_sats(RuntimeOrigin::root(), too_high),
			Error::<Test>::MinimumSatoshisIncreaseBlockedByPendingRelease
		);
		assert_ok!(BitcoinLocks::admin_modify_minimum_locked_sats(
			RuntimeOrigin::root(),
			required_change,
		));
		assert_ok!(BitcoinLocks::admin_modify_minimum_locked_sats(
			RuntimeOrigin::root(),
			required_change.saturating_sub(1),
		));

		let signature = BitcoinSignature(BoundedVec::truncate_from([0u8; 73].to_vec()));
		assert_ok!(BitcoinLocks::cosign_release(
			RuntimeOrigin::signed(1),
			1,
			BoundedVec::truncate_from(vec![signature]),
		));
		assert_noop!(
			BitcoinLocks::admin_modify_minimum_locked_sats(RuntimeOrigin::root(), too_high),
			Error::<Test>::MinimumSatoshisIncreaseBlockedByPendingRelease
		);

		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			change_ref,
			required_change,
			13,
		));
		assert_ok!(
			BitcoinLocks::admin_modify_minimum_locked_sats(RuntimeOrigin::root(), too_high,)
		);
	});
}

#[test]
fn securitization_hold_expiration_preserves_activation_and_keeps_watching() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		DefaultVault::mutate(|vault| vault.securitization = 500_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			3 * SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		let first_ref = UtxoRef { txid: H256Le([3; 32]), output_index: 0 };
		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			first_ref,
			SATOSHIS_PER_BITCOIN,
			12,
		));
		let lock = LocksById::<Test>::get(1).unwrap();
		let expiration_height =
			lock.securitization_hold_expiration_bitcoin_height.unwrap_or_default();
		let before = DefaultVault::get();
		let activated = before.securitization_locked - before.securitization_pending_activation;

		// A one-third fill must use the same exact amount for funding and expiry.
		assert_eq!(
			lock.cosigner_guarantee.securitization_for_satoshis(SATOSHIS_PER_BITCOIN),
			activated,
		);
		set_bitcoin_height(expiration_height);
		BitcoinLocks::on_initialize(2);
		let expired = LocksById::<Test>::get(1).unwrap();
		assert_eq!(expired.funded_satoshis, SATOSHIS_PER_BITCOIN);
		assert_eq!(expired.cosigner_guarantee.basis.satoshis, SATOSHIS_PER_BITCOIN);
		assert_eq!(expired.cosigner_guarantee.guaranteed_microgons, activated);
		assert_eq!(DefaultVault::get().securitization_pending_activation, 0);
		assert_eq!(DefaultVault::get().securitization_locked, activated);

		let late_ref = UtxoRef { txid: H256Le([4; 32]), output_index: 1 };
		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			late_ref.clone(),
			20_000_000,
			expiration_height,
		));
		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.funded_satoshis, SATOSHIS_PER_BITCOIN + 20_000_000);
		assert_eq!(lock.cosigner_guarantee.basis.satoshis, SATOSHIS_PER_BITCOIN);
		assert_eq!(lock.funding_utxos.get(&late_ref), Some(&20_000_000));
		assert!(OrphanedUtxosByAccount::<Test>::iter().next().is_none());

		assert_ok!(spent(1));
		assert_eq!(DefaultVault::get().securitization_pending_activation, 0);
		assert_eq!(DefaultVault::get().securitization_locked, 0);
	});
}

#[test]
fn fission_uses_funded_coverage_and_the_existing_redemption_formula() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN / 2));

		let lock = LocksById::<Test>::get(1).expect("lock");
		let microgons_at_target_per_btc = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, microgons_at_target_per_btc));
		});
		let fissioned_satoshis = SATOSHIS_PER_BITCOIN / 4;
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			fissioned_satoshis,
			microgons_at_target_per_btc,
			None
		));
		let fission = FissionByOwnerAndId::<Test>::get(2, 0).expect("fission");
		assert_eq!(fission.last_ratchet_price_tick, 12);

		assert_eq!(
			fission.liquidity_promised,
			BitcoinLocks::calculate_redemption_amount_from_satoshis(&fissioned_satoshis, None)
				.expect("redemption amount")
		);
		assert_eq!(LocksById::<Test>::get(1).expect("lock").fissioned_satoshis, fissioned_satoshis);

		let up_rate = microgons_at_target_per_btc + 10_000 * MICROGONS_PER_ARGON;
		let down_rate = microgons_at_target_per_btc - 10_000 * MICROGONS_PER_ARGON;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((13, up_rate));
			_ = rates.try_push((14, down_rate));
		});
		let inventory = LocksById::<Test>::get(1).unwrap().cosigner_guarantee;
		let mut guarantee = fission.cosigner_guarantee.clone();
		assert_eq!(
			BitcoinLocks::update_fission_guarantee(
				&2,
				1,
				guarantee.basis.satoshis,
				&mut guarantee,
				up_rate,
				12,
				None
			),
			Ok(13)
		);
		FissionByOwnerAndId::<Test>::mutate(2, 0, |fission| {
			fission.as_mut().unwrap().cosigner_guarantee = guarantee.clone()
		});
		assert_eq!(
			BitcoinLocks::update_fission_guarantee(
				&2,
				1,
				guarantee.basis.satoshis,
				&mut guarantee,
				down_rate,
				13,
				None
			),
			Ok(14)
		);
		assert_eq!(LocksById::<Test>::get(1).unwrap().cosigner_guarantee, inventory);

		assert_eq!(
			BitcoinLocks::calculate_liquidity_promised(
				fissioned_satoshis,
				up_rate - microgons_at_target_per_btc,
			),
			Ok(2_500 * MICROGONS_PER_ARGON)
		);
		assert_eq!(
			BitcoinLocks::calculate_liquidity_promised(fissioned_satoshis, down_rate),
			Ok(13_000 * MICROGONS_PER_ARGON)
		);
		assert_eq!(LocksById::<Test>::get(1).expect("lock").fissioned_satoshis, fissioned_satoshis);
		for satoshis in [SATOSHIS_PER_BITCOIN / 2, Satoshis::MAX] {
			assert_eq!(
				BitcoinLocks::fission_satoshis(&2, 1, satoshis, microgons_at_target_per_btc, None),
				Err(BitcoinFissionLockError::InsufficientFundedSatoshis)
			);
		}
		assert_eq!(LocksById::<Test>::get(1).unwrap().fissioned_satoshis, fissioned_satoshis);
		assert_eq!(
			BitcoinLocks::fission_satoshis(&3, 1, 1, microgons_at_target_per_btc, None),
			Err(BitcoinFissionLockError::NoPermissions)
		);

		BitcoinPriceInUsd::set(Some(FixedU128::saturating_from_integer(31_000)));
		assert_eq!(
			BitcoinLocks::calculate_redemption_amount_from_satoshis(
				&guarantee.basis.satoshis,
				None
			)
			.unwrap(),
			7_750 * MICROGONS_PER_ARGON
		);
		assert_eq!(
			BitcoinLocks::fuse_satoshis(&2, 1, guarantee.basis.satoshis, guarantee.clone(),),
			Ok(())
		);
		FissionByOwnerAndId::<Test>::remove(2, 0);
		FissionIdsByLockId::<Test>::remove(1);
		assert_eq!(LocksById::<Test>::get(1).expect("lock").fissioned_satoshis, 0);
		assert_eq!(
			BitcoinLocks::fuse_satoshis(&2, 1, guarantee.basis.satoshis, guarantee.clone(),),
			Err(BitcoinFissionLockError::InsufficientFissionedSatoshis)
		);

		let (_, _, second_guarantee) = BitcoinLocks::fission_satoshis(
			&2,
			1,
			fissioned_satoshis,
			microgons_at_target_per_btc,
			None,
		)
		.expect("second allocation");
		BitcoinPriceInUsd::set(None);
		assert!(BitcoinLocks::calculate_redemption_amount_from_satoshis(
			&second_guarantee.basis.satoshis,
			None
		)
		.is_err());
		assert_eq!(
			BitcoinLocks::fuse_satoshis(&2, 1, second_guarantee.basis.satoshis, second_guarantee,),
			Ok(())
		);
		assert_eq!(LocksById::<Test>::get(1).expect("lock").fissioned_satoshis, 0);
	});
}

#[test]
fn fission_creation_rents_the_curve_adjusted_shortfall() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));

		let lock = LocksById::<Test>::get(1).expect("lock");
		let rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, rate));
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			rate,
			None
		));

		ArgonPriceInUsd::set(Some(FixedU128::from_rational(1, 2)));
		let paid_before = LocksById::<Test>::get(1)
			.unwrap()
			.total_securitization(1)
			.allocated_securitization;
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			1,
			78,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			rate,
			None
		));
		let liquid = FissionByOwnerAndId::<Test>::get(2, 1).unwrap();
		assert_eq!(liquid.cosigner_guarantee.guaranteed_microgons, liquid.liquidity_promised);
		assert!(
			LocksById::<Test>::get(1)
				.unwrap()
				.total_securitization(1)
				.allocated_securitization >
				paid_before
		);
		assert_ok!(spent(1));
		assert_eq!(DefaultVault::get().total_satoshis, 0);
		assert_eq!(DefaultVault::get().securitized_satoshis, 0);
		assert_eq!(DefaultVault::get().securitization_pending_activation, 0);
	});
}

#[test]
fn fission_creation_preserves_the_higher_paid_basis_for_an_older_requested_rate() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));

		let lock = LocksById::<Test>::get(1).expect("lock");
		let stale_rate = lock
			.cosigner_guarantee
			.basis
			.microgons_at_target_per_btc
			.saturating_sub(10_000 * MICROGONS_PER_ARGON);
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((lock.cosigner_guarantee.basis.tick.saturating_sub(1), stale_rate));
		});

		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			stale_rate,
			None
		));
		let liquid = FissionByOwnerAndId::<Test>::get(2, 0).unwrap();
		assert_eq!(
			liquid.cosigner_guarantee.basis,
			BitcoinSecuritizationBasis {
				satoshis: SATOSHIS_PER_BITCOIN / 2,
				..lock.cosigner_guarantee.basis
			}
		);
		let after = LocksById::<Test>::get(1).unwrap();
		assert_eq!(after.security_fees, lock.security_fees);
		assert_eq!(
			after.cosigner_guarantee.guaranteed_microgons +
				liquid.cosigner_guarantee.guaranteed_microgons,
			lock.cosigner_guarantee.guaranteed_microgons
		);
	});
}

#[test]
fn set_guarantee_replaces_available_rental_with_one_requested_position() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));

		let old_lock = LocksById::<Test>::get(1).unwrap();
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, old_lock.cosigner_guarantee.basis.microgons_at_target_per_btc));
		});
		let securitized_satoshis = SATOSHIS_PER_BITCOIN / 2;
		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			securitized_satoshis,
			lock_options(old_lock.cosigner_guarantee.basis.microgons_at_target_per_btc),
		));

		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.cosigner_guarantee.basis.satoshis, securitized_satoshis);
		assert_eq!(
			DefaultVault::get().securitization_locked,
			lock.lock_held_securitization().allocated_securitization
		);
		assert_eq!(DefaultVault::get().securitized_satoshis, securitized_satoshis);
		assert_eq!(DefaultVault::get().total_satoshis, SATOSHIS_PER_BITCOIN);

		assert_eq!(
			DefaultVault::get().get_relock_capacity(),
			old_lock.cosigner_guarantee.guaranteed_microgons / 2
		);
	});
}

#[test]
fn splitting_initial_funding_keeps_vault_and_position_rounding_in_sync() {
	MinimumLockSatoshis::set(1);
	set_bitcoin_height(12);
	for (reserved_satoshis, btc_price, funded_satoshis, before, after) in
		[(3, 100, 1, 1, 1), (4, 150, 2, 3, 2)]
	{
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			BitcoinPriceInUsd::set(Some(FixedU128::from_u32(btc_price)));
			set_argons(2, 2_000_000);
			assert_ok!(BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				reserved_satoshis,
				CompressedBitcoinPubkey([1; 33]),
				None,
			));
			assert_ok!(funding_received(1, funded_satoshis));
			assert_eq!(DefaultVault::get().get_activated_securitization(), before);

			let rate = btc_price as u128 * MICROGONS_PER_ARGON;
			MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
				_ = rates.try_push((12, rate));
			});
			assert_ok!(BitcoinFissions::create(RuntimeOrigin::signed(2), 0, 77, 1, 1, rate, None));

			let lock = LocksById::<Test>::get(1).unwrap();
			let fission = FissionByOwnerAndId::<Test>::get(2, 0).unwrap();
			assert_eq!(fission.satoshis, 1);
			assert_eq!(fission.cosigner_guarantee.guaranteed_microgons, 1);
			assert_eq!(lock.total_securitization(1).activated_securitization, after);
			assert_eq!(DefaultVault::get().get_activated_securitization(), after);
			assert_eq!(DefaultVault::get().total_satoshis, funded_satoshis);
			assert_eq!(
				MockTreasuryPositionProvider::bitcoin_position(2, 1).activated_securitization,
				after
			);
		});
	}
}

#[test]
fn set_guarantee_can_reserve_more_bitcoin_after_initial_funding() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 100_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN / 2,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN / 2));
		assert!(LocksById::<Test>::get(1)
			.unwrap()
			.securitization_hold_expiration_bitcoin_height
			.is_none());
		let rate = LocksById::<Test>::get(1)
			.unwrap()
			.cosigner_guarantee
			.basis
			.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| rates.try_push((12, rate)).unwrap());

		set_bitcoin_height(20);
		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			lock_options(rate)
		));
		let deadline = 20 + SecuritizationHoldBlocks::get() + 1;
		assert_eq!(
			LocksById::<Test>::get(1).unwrap().securitization_hold_expiration_bitcoin_height,
			Some(deadline)
		);
		assert_eq!(DefaultVault::get().securitization_pending_activation, rate / 2);

		set_bitcoin_height(30);
		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			2 * SATOSHIS_PER_BITCOIN,
			lock_options(rate)
		));
		let renewed_deadline = 30 + SecuritizationHoldBlocks::get() + 1;
		assert_eq!(
			LocksById::<Test>::get(1).unwrap().securitization_hold_expiration_bitcoin_height,
			Some(renewed_deadline)
		);
		assert!(!SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(deadline).contains(&1));
		assert!(SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(renewed_deadline)
			.contains(&1));
	});
}

#[test]
fn set_guarantee_reduces_initial_reservation_to_one_funded_position() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(100_000)));
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			30_000_000,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, 10_000_000));

		let lock = LocksById::<Test>::get(1).expect("lock");
		// The funded third and the replacement both activate exactly 10,000 Argons.
		assert_eq!(DefaultVault::get().get_activated_securitization(), 10_000_000_000);
		let deadline = lock.securitization_hold_expiration_bitcoin_height;
		let rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, rate));
		});
		assert!(SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(
			lock.securitization_hold_expiration_bitcoin_height.unwrap_or_default(),
		)
		.contains(&1));

		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			10_000_000,
			lock_options(rate),
		));

		let lock = LocksById::<Test>::get(1).expect("updated Lock");
		assert_eq!(DefaultVault::get().get_activated_securitization(), 10_000_000_000);
		assert_eq!(DefaultVault::get().securitized_satoshis, 10_000_000);

		assert_eq!(lock.securitization_hold_expiration_bitcoin_height, None);
		assert!(!SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(deadline.unwrap())
			.contains(&1));
		assert_eq!(DefaultVault::get().securitization_pending_activation, 0);
		assert_eq!(
			DefaultVault::get().securitization_pending_activation,
			lock.lock_held_securitization().allocated_securitization -
				lock.lock_held_securitization().activated_securitization
		);
	});
}

#[test]
fn set_guarantee_preserves_curve_adjusted_fission_coverage() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		ArgonPriceInUsd::set(Some(FixedU128::from_rational(1, 2)));
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));

		let lock = LocksById::<Test>::get(1).expect("lock");
		let rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, rate));
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			rate,
			None
		));

		ArgonPriceInUsd::set(Some(FixedU128::one()));
		let assigned = FissionByOwnerAndId::<Test>::get(2, 0).unwrap();
		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN / 2,
			lock_options(rate)
		));
		assert_eq!(FissionByOwnerAndId::<Test>::get(2, 0), Some(assigned));
	});
}

#[test]
fn fission_ratchet_rejects_a_target_value_from_before_its_previous_ratchet() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 100_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));

		let first_rate = 40_000 * MICROGONS_PER_ARGON;
		let second_rate = 50_000 * MICROGONS_PER_ARGON;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, first_rate));
			_ = rates.try_push((13, second_rate));
		});

		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			first_rate,
			None
		));
		assert_eq!(
			FissionByOwnerAndId::<Test>::get(2, 0).expect("fission").last_ratchet_price_tick,
			12
		);
		assert_ok!(BitcoinFissions::ratchet(RuntimeOrigin::signed(2), 0, second_rate, None));
		assert_eq!(
			FissionByOwnerAndId::<Test>::get(2, 0).expect("fission").last_ratchet_price_tick,
			13
		);
		assert_noop!(
			BitcoinFissions::ratchet(RuntimeOrigin::signed(2), 0, first_rate, None),
			FissionError::<Test>::MicrogonsAtTargetPerBtcTickOlderThanCurrent
		);
	});
}

#[test]
fn lock_guarantee_update_is_independent_of_the_active_fission_tick() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 100_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));

		let lock = LocksById::<Test>::get(1).expect("lock");
		let original_rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		let replacement_rate = original_rate - 10_000 * MICROGONS_PER_ARGON;
		let fission_rate = original_rate - 20_000 * MICROGONS_PER_ARGON;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, original_rate));
			_ = rates.try_push((13, replacement_rate));
			_ = rates.try_push((14, fission_rate));
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			original_rate,
			None
		));
		assert_ok!(BitcoinFissions::ratchet(RuntimeOrigin::signed(2), 0, fission_rate, None));

		let assigned = FissionByOwnerAndId::<Test>::get(2, 0).unwrap();
		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN / 2,
			lock_options(replacement_rate)
		));
		assert_eq!(FissionByOwnerAndId::<Test>::get(2, 0), Some(assigned));
	});
}

#[test]
fn lock_guarantee_update_cannot_reduce_an_assigned_guarantee() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));

		let lock = LocksById::<Test>::get(1).expect("lock");
		let fission_rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		let replacement_rate = fission_rate - 10_000 * MICROGONS_PER_ARGON;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, fission_rate));
			_ = rates.try_push((13, replacement_rate));
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			fission_rate,
			None
		));

		let assigned = FissionByOwnerAndId::<Test>::get(2, 0).unwrap();
		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN / 4,
			lock_options(fission_rate)
		));
		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN / 2,
			lock_options(replacement_rate)
		));
		assert_eq!(FissionByOwnerAndId::<Test>::get(2, 0), Some(assigned));
	});
}

#[test]
fn set_guarantee_allows_a_target_value_reduction_after_the_fission_ratchets_lower() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 100_000 * MICROGONS_PER_ARGON);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));

		let lock = LocksById::<Test>::get(1).expect("lock");
		let original_rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		let fission_rate = original_rate - 20_000 * MICROGONS_PER_ARGON;
		let replacement_rate = original_rate - 10_000 * MICROGONS_PER_ARGON;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, original_rate));
			_ = rates.try_push((13, fission_rate));
			_ = rates.try_push((14, replacement_rate));
		});

		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			original_rate,
			None
		));
		assert_ok!(BitcoinFissions::ratchet(RuntimeOrigin::signed(2), 0, fission_rate, None));

		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN / 2,
			lock_options(replacement_rate),
		));
		assert_eq!(
			LocksById::<Test>::get(1)
				.expect("lock")
				.cosigner_guarantee
				.basis
				.microgons_at_target_per_btc,
			replacement_rate
		);
	});
}

#[test]
fn set_guarantee_replaces_pending_vault_backing_without_activating_bitcoin() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));

		let old_lock = LocksById::<Test>::get(1).unwrap();
		let replacement_rate = old_lock.cosigner_guarantee.basis.microgons_at_target_per_btc + 1;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, old_lock.cosigner_guarantee.basis.microgons_at_target_per_btc));
		});
		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN / 2,
			lock_options(old_lock.cosigner_guarantee.basis.microgons_at_target_per_btc),
		));
		let reduced = LocksById::<Test>::get(1).unwrap();

		assert_eq!(reduced.cosigner_guarantee.basis.satoshis, SATOSHIS_PER_BITCOIN / 2);
		assert_eq!(
			reduced.securitization_hold_expiration_bitcoin_height,
			old_lock.securitization_hold_expiration_bitcoin_height
		);
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			rates.try_push((13, replacement_rate)).unwrap();
		});
		let securitized_satoshis = SATOSHIS_PER_BITCOIN;
		CurrentTick::set(CurrentTick::get() + 1);
		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			securitized_satoshis,
			lock_options(replacement_rate)
		));

		// Repricing the whole reservation downward keeps one pending record and its deadline.
		let lower_rate = replacement_rate / 2;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			rates.try_push((14, lower_rate)).unwrap();
		});
		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			securitized_satoshis,
			lock_options(lower_rate)
		));
		let lock = LocksById::<Test>::get(1).unwrap();

		assert_eq!(
			lock.securitization_hold_expiration_bitcoin_height,
			old_lock.securitization_hold_expiration_bitcoin_height
		);
		let vault = DefaultVault::get();
		assert!(!lock.is_funded());
		assert_eq!(lock.cosigner_guarantee.basis.satoshis, securitized_satoshis);
		assert_eq!(
			vault.securitization_locked,
			lock.lock_held_securitization().allocated_securitization
		);
		assert_eq!(vault.securitization_pending_activation, vault.securitization_locked);
		assert_eq!(vault.securitized_satoshis, 0);
	});
}

#[test]
fn set_guarantee_rejects_an_ineligible_target_value() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));

		let lock = LocksById::<Test>::get(1).unwrap();
		assert_err!(
			BitcoinLocks::set_guarantee(
				RuntimeOrigin::signed(2),
				1,
				lock.cosigner_guarantee.basis.satoshis,
				lock_options(
					lock.cosigner_guarantee.basis.microgons_at_target_per_btc.saturating_add(1),
				),
			),
			Error::<Test>::IneligibleMicrogonsAtTargetPerBtcRequested
		);
		assert_eq!(LocksById::<Test>::get(1).expect("lock").encode(), lock.encode());
	});
}

#[test]
fn zero_securitization_still_tracks_funded_satoshis() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			0,
			CompressedBitcoinPubkey([1; 33]),
			None
		));

		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));

		let lock = LocksById::<Test>::get(1).unwrap();
		let vault = DefaultVault::get();
		assert!(lock.is_funded());
		assert!(lock.securitization_hold_expiration_bitcoin_height.is_none());
		assert_eq!(lock.cosigner_guarantee.basis.btc_value_in_microgons(), 0);
		assert_eq!(vault.securitization_locked, 0);
		assert_eq!(vault.securitized_satoshis, 0);
	});
}

#[test]
fn funding_after_securitization_expires_remains_in_the_unsecuritized_lock() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		let expiration_height =
			BitcoinBlockHeightChange::get().1 + SecuritizationHoldBlocks::get() + 1;
		CurrentTick::set(
			CurrentTick::get() + 2 * SecuritizationHoldBlocks::get() * TicksPerBitcoinBlock::get(),
		);
		BitcoinLocks::on_initialize(2);
		assert!(LocksById::<Test>::get(1)
			.unwrap()
			.securitization_hold_expiration_bitcoin_height
			.is_some());
		set_bitcoin_height(expiration_height);
		BitcoinLocks::on_initialize(2);

		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.cosigner_guarantee.guaranteed_microgons, 0);
		assert!(WatchedUtxosById::get().contains_key(&1));

		let funding_ref = UtxoRef { txid: H256Le([0; 32]), output_index: 0 };
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let lock = LocksById::<Test>::get(1).unwrap();
		assert!(lock.is_funded());
		assert_eq!(lock.funding_utxos.get(&funding_ref), Some(&SATOSHIS_PER_BITCOIN));
		assert!(OrphanedUtxosByAccount::<Test>::iter().next().is_none());
	});
}

#[test]
fn funding_is_processed_before_the_securitization_hold_expires() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		let lock = LocksById::<Test>::get(1).expect("lock");
		let expiration_height =
			lock.securitization_hold_expiration_bitcoin_height.unwrap_or_default();
		let prior_block = BitcoinBlock::new(expiration_height - 1, H256Le([1; 32]));
		let expiration_block = BitcoinBlock::new(expiration_height, H256Le([2; 32]));
		pallet_bitcoin_utxos::ConfirmedBitcoinBlockTip::<Test>::put(expiration_block.clone());
		pallet_bitcoin_utxos::SynchedBitcoinBlock::<Test>::put(prior_block);
		<BitcoinUtxos as BitcoinUtxoTracker>::watch_for_utxo(1, lock.utxo_script_pubkey)
			.expect("watch address");
		set_bitcoin_height(expiration_height);
		CurrentTick::set(
			CurrentTick::get() + 2 * SecuritizationHoldBlocks::get() * TicksPerBitcoinBlock::get(),
		);

		BitcoinLocks::on_initialize(2);
		assert_ne!(LocksById::<Test>::get(1).expect("lock").cosigner_guarantee.basis.satoshis, 0);

		assert_ok!(BitcoinUtxos::sync(
			RuntimeOrigin::none(),
			BitcoinUtxoSyncV2 {
				spent: vec![],
				funded: vec![BitcoinUtxoFunding {
					lock_id: 1,
					utxo_ref: UtxoRef { txid: H256Le([3; 32]), output_index: 0 },
					satoshis: SATOSHIS_PER_BITCOIN,
					expected_satoshis: SATOSHIS_PER_BITCOIN,
					bitcoin_height: expiration_height - 1,
				}],
				sync_to_block: expiration_block,
			},
		));
		set_bitcoin_height(expiration_height);
		BitcoinLocks::on_initialize(3);

		assert!(LocksById::<Test>::get(1).expect("lock").is_funded());
	});
}

#[test]
fn set_guarantee_allows_expired_lock_to_receive_funding() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		let original_lock = LocksById::<Test>::get(1).expect("lock");
		let expiration_height =
			BitcoinBlockHeightChange::get().1 + SecuritizationHoldBlocks::get() + 1;

		set_bitcoin_height(expiration_height);
		BitcoinLocks::on_initialize(2);
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((
				CurrentTick::get(),
				original_lock.cosigner_guarantee.basis.microgons_at_target_per_btc,
			));
		});

		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			original_lock.cosigner_guarantee.basis.satoshis,
			lock_options(original_lock.cosigner_guarantee.basis.microgons_at_target_per_btc),
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));

		let lock = LocksById::<Test>::get(1).expect("lock");
		assert_eq!(lock.funded_satoshis, SATOSHIS_PER_BITCOIN);
		assert_eq!(lock.funding_utxos.keys().next().expect("funding ref").output_index, 0);
		assert!(OrphanedUtxosByAccount::<Test>::iter_prefix(2).next().is_none());
	});
}

#[test]
fn set_guarantee_starts_a_new_funding_window() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		let original_lock = LocksById::<Test>::get(1).expect("lock");
		let expiration_height =
			BitcoinBlockHeightChange::get().1 + SecuritizationHoldBlocks::get() + 1;

		set_bitcoin_height(expiration_height);
		BitcoinLocks::on_initialize(2);
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((
				CurrentTick::get(),
				original_lock.cosigner_guarantee.basis.microgons_at_target_per_btc,
			));
		});

		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			original_lock.cosigner_guarantee.basis.satoshis,
			lock_options(original_lock.cosigner_guarantee.basis.microgons_at_target_per_btc),
		));

		let renewed_expiration_height = expiration_height + SecuritizationHoldBlocks::get() + 1;
		set_bitcoin_height(renewed_expiration_height);
		BitcoinLocks::on_initialize(3);

		let lock = LocksById::<Test>::get(1).expect("lock");
		assert_eq!(lock.cosigner_guarantee.guaranteed_microgons, 0);
	});
}

#[test]
fn release_is_rejected_while_funded_satoshis_are_fissioned() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		LocksById::<Test>::mutate(1, |lock| {
			lock.as_mut().unwrap().fissioned_satoshis = 40_000_000;
		});

		assert_noop!(
			BitcoinLocks::request_release(
				RuntimeOrigin::signed(2),
				1,
				make_script_pubkey(&[1; 32]),
				SATOSHIS_PER_BITCOIN - 1_000,
				1_000
			),
			Error::<Test>::LockHasActiveFissions
		);
		assert_noop!(
			BitcoinLocks::request_release(
				RuntimeOrigin::signed(2),
				1,
				make_script_pubkey(&[1; 32]),
				SATOSHIS_PER_BITCOIN - 40_000_000,
				1,
			),
			Error::<Test>::InsufficientSatoshisForFissions
		);
	});
}

#[test]
fn can_lock_a_bitcoin_utxo_with_a_preset_target_value() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		DefaultVault::mutate(|x| {
			x.securitization = 500_000 * MICROGONS_PER_ARGON;
		});

		set_argons(2, 2_000_000);
		let pubkey = CompressedBitcoinPubkey([1; 33]);

		assert_err!(
			BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN,
				pubkey,
				Some(LockOptions {
					microgons_at_target_per_btc: 500_000 * MICROGONS_PER_ARGON,
					fee_coupon: None,
				})
			),
			Error::<Test>::IneligibleMicrogonsAtTargetPerBtcRequested
		);

		BitcoinPriceInUsd::set(Some(FixedU128::saturating_from_integer(100_000)));
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|x| {
			_ = x.try_push((1, 500_000 * MICROGONS_PER_ARGON));
			_ = x.try_push((2, 100_000 * MICROGONS_PER_ARGON));
		});

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			Some(LockOptions {
				microgons_at_target_per_btc: 500_000 * MICROGONS_PER_ARGON,
				fee_coupon: None,
			})
		));
		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.owner_account, 2);
		assert!(!lock.is_funded());
		assert_eq!(
			lock.cosigner_guarantee.basis.btc_value_in_microgons(),
			500_000 * MICROGONS_PER_ARGON
		);
	});
}

#[test]
fn cancels_an_unfunded_lock_on_release_request() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		let who = 1;
		set_argons(who, 2_000_000);
		let pubkey = CompressedBitcoinPubkey([1; 33]);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			None
		));
		let price = StaticPriceProvider::get_btc_price_in_market_microgons(SATOSHIS_PER_BITCOIN)
			.expect("should have price");
		assert_eq!(DefaultVault::get().securitization_locked, price);
		let expiry = LocksById::<Test>::get(1).unwrap().vault_claim_height;
		PendingLockExpirations::<Test>::insert(1, ());

		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(who),
			1,
			make_script_pubkey(&[0; 32]),
			0,
			0,
		));
		assert!(LocksById::<Test>::get(1).is_none());
		assert!(!PendingLockExpirations::<Test>::contains_key(1));

		set_bitcoin_height(expiry);
		BitcoinLocks::on_initialize(2);
		assert!(!PendingLockExpirations::<Test>::contains_key(1));
		assert!(LockExpirationsByBitcoinHeight::<Test>::get(expiry).is_empty());
	});
}

#[test]
fn expires_the_securitization_hold_without_unwatching_the_lock() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let who = 1;
		set_argons(who, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert!(
			MockTreasuryPositionProvider::bitcoin_position(who, 1).allocated_securitization > 0
		);
		let expiration_height =
			BitcoinBlockHeightChange::get().1 + SecuritizationHoldBlocks::get() + 1;
		assert!(SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(expiration_height)
			.contains(&1));

		set_bitcoin_height(expiration_height);
		BitcoinLocks::on_initialize(2);

		let lock = LocksById::<Test>::get(1).expect("lock should remain watched");
		assert!(lock.securitization_hold_expiration_bitcoin_height.is_none());
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(who, 1).allocated_securitization,
			0
		);
		assert_eq!(DefaultVault::get().securitization_locked, 0);
		assert_eq!(DefaultVault::get().securitization_pending_activation, 0);
		assert!(LockIdsByVaultId::<Test>::contains_key(1, 1));
		assert!(LockIdsByOwnerAccount::<Test>::contains_key(who, 1));
		assert_eq!(WatchedUtxosById::get().len(), 1);
		assert!(
			SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(expiration_height).is_empty()
		);
	});
}

#[test]
fn retries_securitization_hold_expiration_after_provider_error() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(1, 2_000_000);

		for height in [12, 13] {
			set_bitcoin_height(height);
			assert_ok!(BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(1),
				1,
				SATOSHIS_PER_BITCOIN,
				CompressedBitcoinPubkey([height as u8; 33]),
				None
			));
		}
		let expiration_height = LocksById::<Test>::get(2)
			.unwrap()
			.securitization_hold_expiration_bitcoin_height
			.unwrap();

		BitcoinLocks::on_initialize(1);
		FailReturnSecuritization::set(true);
		set_bitcoin_height(expiration_height);
		BitcoinLocks::on_initialize(2);

		// Both heights advance into the shared retry set, even while cleanup fails.
		assert!(PendingLockExpirations::<Test>::contains_key(1));
		assert!(PendingLockExpirations::<Test>::contains_key(2));
		assert!(SecuritizationHoldExpirationsByBitcoinHeight::<Test>::iter().next().is_none());
		assert_eq!(
			LastProcessedSecuritizationHoldBitcoinHeight::<Test>::get(),
			Some(expiration_height)
		);
		assert_ne!(DefaultVault::get().securitization_pending_activation, 0);

		FailReturnSecuritization::set(false);
		set_bitcoin_height(expiration_height + 1);
		BitcoinLocks::on_initialize(3);
		assert_eq!(PendingLockExpirations::<Test>::iter_keys().count(), 1);
		BitcoinLocks::on_initialize(4);

		assert!(PendingLockExpirations::<Test>::iter_keys().next().is_none());
		assert_eq!(DefaultVault::get().securitization_locked, 0);
		assert_eq!(DefaultVault::get().securitization_pending_activation, 0);
		assert!(LocksById::<Test>::contains_key(1));
		assert!(LocksById::<Test>::contains_key(2));
	});
}

#[test]
fn funding_remains_eligible_after_expiration_cleanup_fails() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(1, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(1),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		let expiration_height = LocksById::<Test>::get(1)
			.expect("lock")
			.securitization_hold_expiration_bitcoin_height
			.unwrap_or_default();

		FailReturnSecuritization::set(true);
		set_bitcoin_height(expiration_height);
		BitcoinLocks::on_initialize(2);
		FailReturnSecuritization::set(false);

		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let lock = LocksById::<Test>::get(1).expect("lock");
		assert!(lock.is_funded());
		assert!(lock.securitization_hold_expiration_bitcoin_height.is_none());
		assert!(OrphanedUtxosByAccount::<Test>::iter_prefix(1).next().is_none());

		BitcoinLocks::on_initialize(3);
		assert!(!PendingLockExpirations::<Test>::contains_key(1));
		assert_eq!(LocksById::<Test>::get(1).unwrap().encode(), lock.encode());
	});
}

#[test]
fn terminal_expiration_clears_a_failed_funding_expiration() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(1, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(1),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		let lock = LocksById::<Test>::get(1).unwrap();
		FailReturnSecuritization::set(true);
		set_bitcoin_height(lock.securitization_hold_expiration_bitcoin_height.unwrap());
		BitcoinLocks::on_initialize(2);
		assert!(PendingLockExpirations::<Test>::contains_key(1));
		assert_eq!(LocksById::<Test>::get(1).unwrap().encode(), lock.encode());

		set_bitcoin_height(lock.vault_claim_height);
		BitcoinLocks::on_initialize(3);
		assert!(!LocksById::<Test>::contains_key(1));
		assert!(!PendingLockExpirations::<Test>::contains_key(1));
		assert_eq!(DefaultVault::get().securitization_locked, 0);
		assert!(WatchedUtxosById::get().is_empty());
	});
}

#[test]
fn expiration_retry_does_not_depend_on_future_bucket_capacity() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(1, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(1),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		let expiration_height = LocksById::<Test>::get(1)
			.expect("lock")
			.securitization_hold_expiration_bitcoin_height
			.unwrap_or_default();
		let retry_height = expiration_height + 1;
		let mut saturated_retry_bucket = BoundedBTreeSet::<_, ConstU32<100>>::new();
		for lock_id in 1000..1100 {
			saturated_retry_bucket.try_insert(lock_id).expect("bucket has capacity");
		}
		SecuritizationHoldExpirationsByBitcoinHeight::<Test>::insert(
			retry_height,
			saturated_retry_bucket,
		);

		FailReturnSecuritization::set(true);
		set_bitcoin_height(expiration_height);
		BitcoinLocks::on_initialize(2);

		assert!(PendingLockExpirations::<Test>::contains_key(1));
		assert!(
			SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(expiration_height).is_empty()
		);
		assert_eq!(
			SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(retry_height).len(),
			100
		);
		assert_eq!(
			LocksById::<Test>::get(1)
				.expect("lock")
				.securitization_hold_expiration_bitcoin_height
				.unwrap_or_default(),
			expiration_height,
		);
	});
}

#[test]
fn create_receive_address_applies_a_delegate_signed_fee_discount() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		allow_fee_coupon_target_rate();
		let pubkey = CompressedBitcoinPubkey([1; 33]);
		let fee = StaticPriceProvider::get_btc_price_in_market_microgons(SATOSHIS_PER_BITCOIN)
			.expect("should have price") /
			10;

		DefaultVault::mutate(|vault| vault.delegate_account_id = Some(9));
		ChargeFee::set(true);
		set_argons(2, fee);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			Some(LockOptions {
				microgons_at_target_per_btc: FEE_COUPON_TARGET_RATE,
				fee_coupon: Some(fee_coupon(2, SATOSHIS_PER_BITCOIN, fee / 2, 0, 2, 1)),
			}),
		));

		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.owner_account, 2);
		assert_eq!(lock.cosigner_guarantee.basis.btc_value_in_microgons(), FEE_COUPON_TARGET_RATE);
		assert_eq!(lock.coupon_paid_fees, fee / 2);
		assert_eq!(Balances::free_balance(2), fee / 2);
	});
	set_bitcoin_height(12);
}

#[test]
fn set_guarantee_coupon_discounts_the_fee_and_unreserves_vault_space() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		allow_fee_coupon_target_rate();
		DefaultVault::mutate(|vault| {
			vault.delegate_account_id = Some(9);
			vault.reserved_securitization_space = 150_000 * MICROGONS_PER_ARGON;
		});
		ChargeFee::set(true);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			0,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));

		let fee = FEE_COUPON_TARGET_RATE / 10;
		set_argons(2, fee / 2);
		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			Some(LockOptions {
				microgons_at_target_per_btc: FEE_COUPON_TARGET_RATE,
				fee_coupon: Some(set_guarantee_fee_coupon(
					2,
					1,
					SATOSHIS_PER_BITCOIN,
					fee / 2,
					150_000 * MICROGONS_PER_ARGON,
					2,
					1,
				)),
			}),
		));

		let lock = LocksById::<Test>::get(1).expect("updated Lock");
		assert_eq!(lock.security_fees, fee);
		assert_eq!(lock.coupon_paid_fees, fee / 2);
		assert_eq!(Balances::free_balance(2), 0);
		assert_eq!(DefaultVault::get().reserved_securitization_space, 0);
		assert_eq!(LastFeeCouponNonceByVaultAndAccount::<Test>::get(1, 2), Some(1));
	});
}

#[test]
fn set_guarantee_coupon_is_bound_to_its_lock_and_nonce() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		allow_fee_coupon_target_rate();
		DefaultVault::mutate(|vault| vault.delegate_account_id = Some(9));
		ChargeFee::set(true);

		for pubkey_byte in 1..=2 {
			assert_ok!(BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				0,
				CompressedBitcoinPubkey([pubkey_byte; 33]),
				None,
			));
		}

		let coupon = set_guarantee_fee_coupon(
			2,
			1,
			SATOSHIS_PER_BITCOIN,
			FEE_COUPON_TARGET_RATE / 10,
			0,
			2,
			1,
		);
		let options = Some(LockOptions {
			microgons_at_target_per_btc: FEE_COUPON_TARGET_RATE,
			fee_coupon: Some(coupon),
		});

		assert_noop!(
			BitcoinLocks::set_guarantee(
				RuntimeOrigin::signed(2),
				2,
				SATOSHIS_PER_BITCOIN,
				options.clone(),
			),
			Error::<Test>::InvalidFeeCouponSignature
		);
		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			options.clone(),
		));
		assert_noop!(
			BitcoinLocks::set_guarantee(RuntimeOrigin::signed(2), 1, SATOSHIS_PER_BITCOIN, options,),
			Error::<Test>::FeeCouponAlreadyUsed
		);
	});
}

#[test]
fn fee_coupon_must_match_the_lock_and_delegate_signature() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		DefaultVault::mutate(|vault| vault.delegate_account_id = Some(9));
		set_argons(2, 2_000_000);
		let nonce = System::block_number();

		let create_receive_address = |coupon| {
			BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN,
				CompressedBitcoinPubkey([1; 33]),
				Some(LockOptions {
					microgons_at_target_per_btc: FEE_COUPON_TARGET_RATE,
					fee_coupon: Some(coupon),
				}),
			)
		};

		assert_err!(
			create_receive_address(fee_coupon(3, SATOSHIS_PER_BITCOIN, 100, 0, 2, nonce)),
			Error::<Test>::InvalidFeeCouponSignature
		);

		let mut invalid_signature = fee_coupon(2, SATOSHIS_PER_BITCOIN, 100, 0, 2, nonce);
		invalid_signature.signature = polkadot_sdk::sp_runtime::testing::TestSignature(8, vec![]);
		assert_err!(
			create_receive_address(invalid_signature),
			Error::<Test>::InvalidFeeCouponSignature
		);

		let mut tampered_discount = fee_coupon(2, SATOSHIS_PER_BITCOIN, 100, 0, 2, nonce);
		tampered_discount.fee_discount += 1;
		assert_err!(
			create_receive_address(tampered_discount),
			Error::<Test>::InvalidFeeCouponSignature
		);

		let mut tampered_flexible = fee_coupon(2, SATOSHIS_PER_BITCOIN, 100, 100, 2, nonce);
		tampered_flexible.securitization_space_to_unreserve += 1;
		assert_err!(
			create_receive_address(tampered_flexible),
			Error::<Test>::InvalidFeeCouponSignature
		);

		CurrentFrameId::set(3);
		assert_err!(
			create_receive_address(fee_coupon(2, SATOSHIS_PER_BITCOIN, 100, 0, 2, nonce)),
			Error::<Test>::FeeCouponExpired
		);
	});
}

#[test]
fn fee_coupon_rejects_tampered_lock_terms() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		DefaultVault::mutate(|vault| vault.delegate_account_id = Some(9));
		set_argons(2, 2_000_000);

		let coupon = fee_coupon(2, SATOSHIS_PER_BITCOIN, 100, 0, 2, 1);
		assert_err!(
			BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN - 1,
				CompressedBitcoinPubkey([1; 33]),
				Some(LockOptions {
					microgons_at_target_per_btc: FEE_COUPON_TARGET_RATE,
					fee_coupon: Some(coupon),
				}),
			),
			Error::<Test>::InvalidFeeCouponSignature
		);

		let coupon = fee_coupon(2, SATOSHIS_PER_BITCOIN, 100, 0, 2, 1);
		assert_err!(
			BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN,
				CompressedBitcoinPubkey([1; 33]),
				Some(LockOptions {
					microgons_at_target_per_btc: FEE_COUPON_TARGET_RATE + 1,
					fee_coupon: Some(coupon),
				}),
			),
			Error::<Test>::InvalidFeeCouponSignature
		);
	});
}

#[test]
fn replacement_fee_coupons_share_the_next_nonce_until_consumed() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		allow_fee_coupon_target_rate();
		DefaultVault::mutate(|vault| vault.delegate_account_id = Some(9));
		ChargeFee::set(true);
		let fee = StaticPriceProvider::get_btc_price_in_market_microgons(SATOSHIS_PER_BITCOIN)
			.expect("should have price") /
			10;
		set_argons(2, fee / 2);

		let original = fee_coupon(2, SATOSHIS_PER_BITCOIN, 0, 0, 2, 1);
		assert_noop!(
			BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN,
				CompressedBitcoinPubkey([1; 33]),
				Some(LockOptions {
					microgons_at_target_per_btc: FEE_COUPON_TARGET_RATE,
					fee_coupon: Some(original.clone()),
				}),
			),
			Error::<Test>::InsufficientFunds
		);
		assert_eq!(LastFeeCouponNonceByVaultAndAccount::<Test>::get(1, 2), None);

		let replacement = fee_coupon(2, SATOSHIS_PER_BITCOIN, fee / 2, 0, 2, 1);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([2; 33]),
			Some(LockOptions {
				microgons_at_target_per_btc: FEE_COUPON_TARGET_RATE,
				fee_coupon: Some(replacement),
			}),
		));
		assert_eq!(LastFeeCouponNonceByVaultAndAccount::<Test>::get(1, 2), Some(1));
		assert_err!(
			BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN,
				CompressedBitcoinPubkey([3; 33]),
				Some(LockOptions {
					microgons_at_target_per_btc: FEE_COUPON_TARGET_RATE,
					fee_coupon: Some(original),
				}),
			),
			Error::<Test>::FeeCouponAlreadyUsed
		);
	});
}

#[test]
fn fee_coupon_nonce_must_be_exactly_next() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		allow_fee_coupon_target_rate();
		DefaultVault::mutate(|vault| vault.delegate_account_id = Some(9));
		set_argons(2, 2_000_000);

		let create_receive_address = |nonce, pubkey_byte| {
			BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN,
				CompressedBitcoinPubkey([pubkey_byte; 33]),
				Some(LockOptions {
					microgons_at_target_per_btc: FEE_COUPON_TARGET_RATE,
					fee_coupon: Some(fee_coupon(2, SATOSHIS_PER_BITCOIN, 100, 0, 2, nonce)),
				}),
			)
		};

		assert_err!(create_receive_address(2, 1), Error::<Test>::FeeCouponAlreadyUsed);
		assert_ok!(create_receive_address(1, 2));
		assert_err!(create_receive_address(3, 3), Error::<Test>::FeeCouponAlreadyUsed);
		assert_ok!(create_receive_address(2, 4));
	});
}

#[test]
fn fee_coupon_replay_is_rejected_after_consumption() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		allow_fee_coupon_target_rate();
		DefaultVault::mutate(|vault| vault.delegate_account_id = Some(9));
		set_argons(2, 2_000_000);
		let coupon = fee_coupon(2, SATOSHIS_PER_BITCOIN, 100, 0, 2, 1);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			Some(LockOptions {
				microgons_at_target_per_btc: FEE_COUPON_TARGET_RATE,
				fee_coupon: Some(coupon.clone()),
			}),
		));
		assert_err!(
			BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN,
				CompressedBitcoinPubkey([2; 33]),
				Some(LockOptions {
					microgons_at_target_per_btc: FEE_COUPON_TARGET_RATE,
					fee_coupon: Some(coupon),
				}),
			),
			Error::<Test>::FeeCouponAlreadyUsed
		);
	});
}

#[test]
fn fee_coupon_unreserves_securitization_space_atomically() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		allow_fee_coupon_target_rate();
		let satoshis = SATOSHIS_PER_BITCOIN;
		let required_collateral =
			StaticPriceProvider::get_btc_price_in_market_microgons(satoshis).expect("price");
		DefaultVault::mutate(|vault| {
			vault.securitization = required_collateral;
			vault.securitization_target = required_collateral;
		});
		set_argons(1, required_collateral);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(1),
			1,
			satoshis,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, satoshis));
		assert_ok!(BitcoinLocks::set_flexible(RuntimeOrigin::signed(1), 1, true));
		DefaultVault::mutate(|vault| {
			vault
				.set_reserved_securitization_space(required_collateral)
				.expect("reserve securitization space");
		});

		assert_noop!(
			BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				satoshis,
				CompressedBitcoinPubkey([2; 33]),
				None,
			),
			Error::<Test>::InsufficientVaultFunds
		);
		DefaultVault::mutate(|vault| vault.delegate_account_id = Some(9));
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			satoshis,
			CompressedBitcoinPubkey([2; 33]),
			Some(LockOptions {
				microgons_at_target_per_btc: FEE_COUPON_TARGET_RATE,
				fee_coupon: Some(fee_coupon(
					2,
					satoshis,
					0,
					required_collateral.saturating_mul(2),
					2,
					1,
				)),
			}),
		));
		assert_eq!(DefaultVault::get().reserved_securitization_space, 0);
		assert_eq!(LocksById::<Test>::get(2).expect("new lock").owner_account, 2);
		assert_noop!(
			BitcoinLocks::set_flexible(RuntimeOrigin::signed(1), 1, false),
			Error::<Test>::InsufficientVaultFunds
		);
		assert!(LocksById::<Test>::get(1).expect("flexible lock").is_flexible);
	});
}

#[test]
fn set_flexible_rejects_a_missing_vault() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(1, 100_000 * MICROGONS_PER_ARGON);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(1),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		LocksById::<Test>::mutate(1, |lock| {
			lock.as_mut().expect("lock should exist").vault_id = 2;
		});

		assert_noop!(
			BitcoinLocks::set_flexible(RuntimeOrigin::signed(1), 1, true),
			Error::<Test>::VaultNotFound
		);
	});
}

/// Records orphaned UTXOs without funding the lock.
#[test]
fn records_orphaned_utxos_while_lock_pending() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		let who = 1;
		set_argons(who, 2_000_000);
		let pubkey = CompressedBitcoinPubkey([1; 33]);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			None
		));
		let price = StaticPriceProvider::get_btc_price_in_market_microgons(SATOSHIS_PER_BITCOIN)
			.expect("should have price");
		assert_eq!(DefaultVault::get().securitization_locked, price);

		let utxo_ref = UtxoRef { txid: H256Le([0; 32]), output_index: 0 };
		assert_ok!(BitcoinLocks::orphaned_utxo_detected(1, 10_000, utxo_ref.clone()));
		assert!(OrphanedUtxosByAccount::<Test>::contains_key(who, &utxo_ref));
		// still waiting for funding
		let lock = LocksById::<Test>::get(1).unwrap();
		assert!(!lock.is_funded());
	});
}

/// Requests an orphaned UTXO release, tracks cosign state, and clears it after cosign.
#[test]
fn allows_users_to_reclaim_orphaned_utxos() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		let who = 1;
		let vault_id = 1;
		set_argons(who, 2_000_000);
		let secp = bitcoin::secp256k1::Secp256k1::new();
		let rng = &mut bitcoin::secp256k1::rand::thread_rng();
		let keypair = bitcoin::secp256k1::SecretKey::new(rng);
		let pubkey = keypair.public_key(&secp).serialize();

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			vault_id,
			SATOSHIS_PER_BITCOIN,
			pubkey.into(),
			None
		));
		let price = StaticPriceProvider::get_btc_price_in_market_microgons(SATOSHIS_PER_BITCOIN)
			.expect("should have price");
		assert_eq!(DefaultVault::get().securitization_locked, price);
		let utxo_ref = UtxoRef { txid: H256Le([0; 32]), output_index: 0 };
		assert_ok!(BitcoinLocks::orphaned_utxo_detected(1, 10_000, utxo_ref.clone()));
		assert!(OrphanedUtxosByAccount::<Test>::contains_key(who, &utxo_ref));
		assert!(OrphanedUtxosByAccount::<Test>::contains_key(who, &utxo_ref));

		let release_script_pubkey = make_script_pubkey(&[0; 32]);
		for (fee, error) in [
			(10_001, Error::<Test>::BitcoinFeeTooHigh),
			(9_999, Error::<Test>::InvalidBitcoinReleaseAmount),
		] {
			assert_noop!(
				BitcoinLocks::request_orphaned_utxo_release(
					RuntimeOrigin::signed(who),
					utxo_ref.clone(),
					release_script_pubkey.clone(),
					fee,
				),
				error
			);
			assert!(OrphanedUtxosByAccount::<Test>::get(who, &utxo_ref)
				.unwrap()
				.cosign_request
				.is_none());
			assert!(!VaultViewOfOrphanedUtxoCosigns::get().contains_key(&vault_id));
		}

		assert_ok!(BitcoinLocks::request_orphaned_utxo_release(
			RuntimeOrigin::signed(who),
			utxo_ref.clone(),
			release_script_pubkey.clone(),
			1000
		));
		assert_eq!(
			VaultViewOfOrphanedUtxoCosigns::get()
				.get(&vault_id)
				.and_then(|entries| entries.get(&who))
				.copied(),
			Some(1)
		);

		let orphan_entry = OrphanedUtxosByAccount::<Test>::get(who, &utxo_ref).unwrap();
		let orphaned_cosign = orphan_entry.cosign_request.unwrap();
		assert_eq!(orphaned_cosign.to_script_pubkey, release_script_pubkey.clone());
		assert_eq!(orphaned_cosign.bitcoin_network_fee, 1000);
		assert_eq!(orphaned_cosign.created_at_argon_block_number, 1);

		let signature = BitcoinSignature(BoundedVec::truncate_from([0u8; 73].to_vec()));
		assert_ok!(BitcoinLocks::cosign_orphaned_utxo_release(
			RuntimeOrigin::signed(1),
			who,
			utxo_ref.clone(),
			signature.clone(),
		));
		System::assert_last_event(
			Event::<Test>::OrphanedUtxoCosigned {
				lock_id: orphan_entry.lock_id,
				vault_id,
				utxo_ref: utxo_ref.clone(),
				account_id: who,
				signature,
			}
			.into(),
		);
		assert_eq!(OrphanedUtxosByAccount::<Test>::get(who, &utxo_ref), None);
		assert!(!VaultViewOfOrphanedUtxoCosigns::get().contains_key(&vault_id));
	});
}

/// Allows orphaned UTXO release requests after a lock is canceled.
#[test]
fn allows_orphan_release_after_cancel() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		let who = 1;
		let vault_id = 1;
		set_argons(who, 2_000_000);
		let pubkey = CompressedBitcoinPubkey([1; 33]);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			vault_id,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			None
		));
		let utxo_ref = UtxoRef { txid: H256Le([0; 32]), output_index: 0 };
		assert_ok!(BitcoinLocks::orphaned_utxo_detected(1, 10_000, utxo_ref.clone()));
		assert!(OrphanedUtxosByAccount::<Test>::contains_key(who, &utxo_ref));

		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(who),
			1,
			make_script_pubkey(&[0; 32]),
			0,
			0,
		));
		assert!(LocksById::<Test>::get(1).is_none());

		let release_script_pubkey = make_script_pubkey(&[0; 32]);
		assert_ok!(BitcoinLocks::request_orphaned_utxo_release(
			RuntimeOrigin::signed(who),
			utxo_ref.clone(),
			release_script_pubkey.clone(),
			1000
		));
		assert!(OrphanedUtxosByAccount::<Test>::get(who, &utxo_ref)
			.unwrap()
			.cosign_request
			.is_some());
		assert_eq!(
			VaultViewOfOrphanedUtxoCosigns::get()
				.get(&vault_id)
				.and_then(|entries| entries.get(&who))
				.copied(),
			Some(1)
		);
	});
}

/// Expires orphaned UTXO release requests after the configured window.
#[test]
fn orphan_release_requests_expire() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		let who = 1;
		set_argons(who, 2_000_000);
		let pubkey = CompressedBitcoinPubkey([1; 33]);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			None
		));
		let utxo_ref = UtxoRef { txid: H256Le([0; 32]), output_index: 0 };
		assert_ok!(BitcoinLocks::orphaned_utxo_detected(1, 10_000, utxo_ref.clone()));
		assert!(OrphanedUtxosByAccount::<Test>::contains_key(who, &utxo_ref));

		let release_script_pubkey = make_script_pubkey(&[0; 32]);
		assert_ok!(BitcoinLocks::request_orphaned_utxo_release(
			RuntimeOrigin::signed(who),
			utxo_ref.clone(),
			release_script_pubkey,
			1000
		));
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(who),
			1,
			make_script_pubkey(&[0; 32]),
			0,
			0,
		));
		assert!(LocksById::<Test>::get(1).is_none());

		let expires_at = CurrentFrameId::get() + OrphanedUtxoReleaseExpiryFrames::get();
		assert!(OrphanedUtxoExpirationByFrame::<Test>::get(expires_at)
			.contains(&(who, utxo_ref.clone())));
		CurrentFrameId::set(expires_at);
		BitcoinLocks::on_initialize(3);

		assert_eq!(OrphanedUtxosByAccount::<Test>::get(who, &utxo_ref), None);
	});
}

#[test]
fn lock_release_schedules_all_orphans_for_cleanup() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		let who = 1;
		set_argons(who, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		for output_index in 1..=11 {
			assert_ok!(BitcoinLocks::orphaned_utxo_detected(
				1,
				10_000_000,
				UtxoRef { txid: H256Le([8; 32]), output_index },
			));
		}

		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(who),
			1,
			make_script_pubkey(&[0; 32]),
			0,
			0,
		));

		let expires_at = CurrentFrameId::get() + OrphanedUtxoReleaseExpiryFrames::get();
		assert_eq!(OrphanedUtxoExpirationByFrame::<Test>::get(expires_at).len(), 11);
		assert_eq!(OrphanedUtxosByAccount::<Test>::iter_prefix(who).count(), 11);
	});
}

/// Clears orphaned release requests when a lock is externally spent.
#[test]
fn external_spend_clears_orphan_release_requests() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		let who = 1;
		let vault_id = 1;
		set_argons(who, 2_000_000);
		let pubkey = CompressedBitcoinPubkey([1; 33]);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			vault_id,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			None
		));
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			vault_id,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			None
		));

		let utxo_ref = UtxoRef { txid: H256Le([7; 32]), output_index: 0 };
		assert_ok!(BitcoinLocks::orphaned_utxo_detected(1, 10_000, utxo_ref.clone()));
		assert!(OrphanedUtxosByAccount::<Test>::contains_key(who, &utxo_ref));
		let other_utxo_ref = UtxoRef { txid: H256Le([8; 32]), output_index: 0 };
		assert_ok!(BitcoinLocks::orphaned_utxo_detected(2, 15_000, other_utxo_ref.clone()));
		assert!(OrphanedUtxosByAccount::<Test>::contains_key(who, &other_utxo_ref));

		let release_script_pubkey = make_script_pubkey(&[2; 32]);
		assert_ok!(BitcoinLocks::request_orphaned_utxo_release(
			RuntimeOrigin::signed(who),
			utxo_ref.clone(),
			release_script_pubkey,
			1000
		));
		assert!(OrphanedUtxosByAccount::<Test>::get(who, &utxo_ref)
			.unwrap()
			.cosign_request
			.is_some());
		assert_eq!(
			VaultViewOfOrphanedUtxoCosigns::get()
				.get(&vault_id)
				.and_then(|entries| entries.get(&who))
				.copied(),
			Some(1)
		);

		assert_ok!(spent(1));

		assert_eq!(OrphanedUtxosByAccount::<Test>::get(who, &utxo_ref), None);
		assert!(OrphanedUtxosByAccount::<Test>::contains_key(who, &other_utxo_ref));
		assert!(!VaultViewOfOrphanedUtxoCosigns::get().contains_key(&vault_id));
	});
}

#[test]
fn external_spend_clears_all_orphans_for_the_lock() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		let who = 1;
		set_argons(who, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));

		for output_index in 1..=11 {
			assert_ok!(BitcoinLocks::orphaned_utxo_detected(
				1,
				10_000_000,
				UtxoRef { txid: H256Le([9; 32]), output_index },
			));
		}

		assert_ok!(spent(1));

		assert_eq!(OrphanedUtxosByAccount::<Test>::iter_prefix(who).count(), 0);
	});
}

/// Rejects duplicate orphaned UTXO release requests.
#[test]
fn orphan_release_request_is_rejected_when_duplicate() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		let who = 1;
		set_argons(who, 2_000_000);
		let pubkey = CompressedBitcoinPubkey([1; 33]);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			None
		));
		let utxo_ref = UtxoRef { txid: H256Le([3; 32]), output_index: 0 };
		assert_ok!(BitcoinLocks::orphaned_utxo_detected(1, 10_000, utxo_ref.clone()));
		assert!(OrphanedUtxosByAccount::<Test>::contains_key(who, &utxo_ref));

		let release_script_pubkey = make_script_pubkey(&[1; 32]);
		assert_ok!(BitcoinLocks::request_orphaned_utxo_release(
			RuntimeOrigin::signed(who),
			utxo_ref.clone(),
			release_script_pubkey.clone(),
			1000
		));
		assert_noop!(
			BitcoinLocks::request_orphaned_utxo_release(
				RuntimeOrigin::signed(who),
				utxo_ref,
				release_script_pubkey,
				1000
			),
			Error::<Test>::OrphanedUtxoReleaseRequested
		);
	});
}

/// Rejects orphaned UTXO releases that target the funding UTXO ref.
#[test]
fn rejects_release_for_funding_utxo_ref() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		let who = 1;
		set_argons(who, 2_000_000);
		let pubkey = CompressedBitcoinPubkey([1; 33]);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			None
		));
		let utxo_ref = UtxoRef { txid: H256Le([4; 32]), output_index: 0 };
		LocksById::<Test>::mutate(1, |lock| {
			lock.as_mut()
				.unwrap()
				.funding_utxos
				.try_insert(utxo_ref.clone(), 10_000)
				.unwrap();
		});
		assert_ok!(BitcoinLocks::orphaned_utxo_detected(1, 10_000, utxo_ref.clone()));
		assert!(OrphanedUtxosByAccount::<Test>::contains_key(who, &utxo_ref));

		let release_script_pubkey = make_script_pubkey(&[2; 32]);
		assert_noop!(
			BitcoinLocks::request_orphaned_utxo_release(
				RuntimeOrigin::signed(who),
				utxo_ref.clone(),
				release_script_pubkey,
				1000
			),
			Error::<Test>::FundingUtxoCannotBeReleased
		);
		assert_noop!(
			BitcoinLocks::cosign_orphaned_utxo_release(
				RuntimeOrigin::signed(1),
				who,
				utxo_ref,
				BitcoinSignature(BoundedVec::truncate_from(vec![0; 73])),
			),
			Error::<Test>::FundingUtxoCannotBeReleased
		);
	});
}

/// Allows release requests even when orphaned releases are pending.
#[test]
fn request_release_allows_pending_orphaned_releases() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		let who = 1;
		set_argons(who, 2_000_000);
		let pubkey = CompressedBitcoinPubkey([1; 33]);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			None
		));
		let utxo_ref = UtxoRef { txid: H256Le([0; 32]), output_index: 0 };
		assert_ok!(BitcoinLocks::orphaned_utxo_detected(1, 10_000, utxo_ref.clone()));

		let release_script_pubkey = make_script_pubkey(&[0; 32]);
		assert_ok!(BitcoinLocks::request_orphaned_utxo_release(
			RuntimeOrigin::signed(who),
			utxo_ref,
			release_script_pubkey,
			1000
		));

		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(who),
			1,
			make_script_pubkey(&[1; 32]),
			SATOSHIS_PER_BITCOIN - 1_000,
			1000
		));
	});
}

/// Scales lock values and emits events when securitization is increased.

#[test]
fn preset_target_value_is_stored_as_securitization() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		let target_rate = 500_000 * MICROGONS_PER_ARGON;
		ArgonPriceInUsd::set(Some(FixedU128::from_float(1.0)));
		ArgonTargetPriceInUsd::set(Some(FixedU128::from_float(1.1)));
		DefaultVault::mutate(|x| {
			x.securitization = 600_000 * MICROGONS_PER_ARGON;
		});
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|x| {
			_ = x.try_push((1, target_rate));
		});

		set_argons(2, 2_000_000);
		let pubkey = CompressedBitcoinPubkey([1; 33]);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			Some(LockOptions { microgons_at_target_per_btc: target_rate, fee_coupon: None })
		));
		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.cosigner_guarantee.basis.microgons_at_target_per_btc, target_rate);
		assert_eq!(
			lock.cosigner_guarantee.basis.btc_value_in_microgons(),
			500_000 * MICROGONS_PER_ARGON
		);
	});
}

#[test]
fn attaches_all_outputs_that_fit_in_the_lock() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(1, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(1),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		let funding_ref = UtxoRef { txid: H256Le([1; 32]), output_index: 0 };
		assert_ok!(BitcoinLocks::utxo_detected(1, funding_ref.clone(), SATOSHIS_PER_BITCOIN, 12,));
		assert!(LocksById::<Test>::get(1).unwrap().funding_utxos.contains_key(&funding_ref));

		let second_ref = UtxoRef { txid: H256Le([2; 32]), output_index: 0 };
		assert_ok!(BitcoinLocks::utxo_detected(1, second_ref.clone(), 10_000, 13));
		assert!(LocksById::<Test>::get(1).unwrap().funding_utxos.contains_key(&second_ref));
		assert!(OrphanedUtxosByAccount::<Test>::iter().next().is_none());
	});
}

#[test]
fn funding_is_accepted_after_the_securitization_hold_expires() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(1, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(1),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		let funding_ref = UtxoRef { txid: H256Le([3; 32]), output_index: 0 };
		assert_ok!(BitcoinLocks::utxo_detected(
			1,
			funding_ref.clone(),
			SATOSHIS_PER_BITCOIN,
			BitcoinBlockHeightChange::get().1 + SecuritizationHoldBlocks::get() + 1,
		));

		assert!(LocksById::<Test>::get(1).unwrap().funding_utxos.contains_key(&funding_ref));
	});
}

#[test]
fn calculates_redemption_amounts() {
	new_test_ext().execute_with(|| {
		struct Scenario {
			argon_price: &'static str,
			btc_price: &'static str,
			expected_redemption: &'static str,
		}
		fn parse_price(price: &str) -> FixedU128 {
			let price: f64 = price
				.replace(",", "")
				.parse()
				.unwrap_or_else(|_| panic!("should parse price {price}"));

			FixedU128::from_float(price)
		}
		fn test_scenario(name: &str, scenario: Scenario) {
			ArgonPriceInUsd::set(Some(parse_price(scenario.argon_price)));
			ArgonTargetPriceInUsd::set(Some(FixedU128::from_u32(1)));
			BitcoinPriceInUsd::set(Some(parse_price(scenario.btc_price)));
			let new_price = BitcoinLocks::calculate_redemption_amount_from_satoshis(
				&SATOSHIS_PER_BITCOIN,
				None,
			)
			.expect("should have price");
			let expected_price = parse_price(scenario.expected_redemption);
			let expected_microgons = expected_price.saturating_mul_int(MICROGONS_PER_ARGON);
			let diff = new_price.abs_diff(expected_microgons);
			assert!(diff <= 1, "{name}: redemption price {new_price} != {expected_microgons}");
		}
		test_scenario(
			">= 1.0 tier",
			Scenario { argon_price: "1.00", btc_price: "1.00", expected_redemption: "1.00" },
		);
		test_scenario(
			">= 0.9 tier",
			Scenario { argon_price: "0.95", btc_price: "1.00", expected_redemption: "0.95" },
		);
		test_scenario(
			"0.01 >= r < 0.9 tier (0.8)",
			Scenario { argon_price: "0.80", btc_price: "1.00", expected_redemption: "1.0548" },
		);
		test_scenario(
			"0.01 >= r < 0.9 tier (0.2)",
			Scenario { argon_price: "0.20", btc_price: "1.00", expected_redemption: "2.5338" },
		);

		test_scenario(
			"r < 0.01 tier (0.001)",
			Scenario { argon_price: "0.001", btc_price: "1.00", expected_redemption: "400.576" },
		);

		test_scenario(
			"r < 0.01 tier (0.0001)",
			Scenario { argon_price: "0.0001", btc_price: "1.00", expected_redemption: "4,000.576" },
		);
	});
}

#[test]
fn can_release_a_bitcoin() {
	new_test_ext().execute_with(|| {
		set_bitcoin_height(1);
		System::set_block_number(1);

		let pubkey = DefaultVaultBitcoinPubkey::get().into();
		let who = 1;
		set_argons(who, 2_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			SATOSHIS_PER_BITCOIN,
			pubkey,
			None
		));
		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(
			DefaultVault::get().securitization_locked,
			lock.cosigner_guarantee.basis.btc_value_in_microgons()
		);
		let expiration_block = lock.vault_claim_height;
		// first verify
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		// Mint the argons into account
		assert_ok!(Balances::mint_into(
			&who,
			lock.cosigner_guarantee.basis.btc_value_in_microgons()
		));

		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(65_000)));
		// now the user goes to release
		// 1. We would create a psbt and output address
		let release_script_pubkey = make_script_pubkey(&[0; 32]);
		let ticks_per_bitcoin_block = TicksPerBitcoinBlock::get();
		let cosign_due_ticks = LockReleaseCosignDeadlineFrames::get() * TicksPerFrame::get();
		// must be the right user!
		assert_err!(
			BitcoinLocks::request_release(
				RuntimeOrigin::signed(2),
				1,
				release_script_pubkey.clone(),
				SATOSHIS_PER_BITCOIN - 1_000,
				1000
			),
			Error::<Test>::NoPermissions
		);
		// must be before the cutoff
		set_bitcoin_height(expiration_block - 1);
		assert_err!(
			BitcoinLocks::request_release(
				RuntimeOrigin::signed(who),
				1,
				release_script_pubkey.clone(),
				SATOSHIS_PER_BITCOIN - 1_000,
				1000
			),
			Error::<Test>::BitcoinReleaseInitiationDeadlinePassed
		);
		set_bitcoin_height(expiration_block - (cosign_due_ticks / ticks_per_bitcoin_block) - 1);
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(who),
			1,
			release_script_pubkey.clone(),
			SATOSHIS_PER_BITCOIN - 1_000,
			1000
		));
		assert!(LocksById::<Test>::get(1).is_some());
		let securitization_at_risk = BitcoinLocks::calculate_redemption_amount_from_satoshis(
			&SATOSHIS_PER_BITCOIN,
			Some(lock.cosigner_guarantee.basis.btc_value_in_microgons()),
		)
		.expect("should calculate securitization at risk");
		let request = LockReleaseRequestsById::<Test>::get(1).unwrap();
		assert_eq!(request.lock_id, 1);
		assert_eq!(request.vault_id, 1);
		assert_eq!(request.release_number, 1);
		assert_eq!(
			request.cosign_due_frame,
			CurrentFrameId::get() + LockReleaseCosignDeadlineFrames::get()
		);
		assert_eq!(request.securitization_at_risk, securitization_at_risk);
		assert_eq!(request.to_script_pubkey, release_script_pubkey);
		assert_eq!(request.destination_satoshis, SATOSHIS_PER_BITCOIN - 1_000);
		assert_eq!(request.change_satoshis, 0);
		assert_eq!(request.bitcoin_network_fee, 1000);
		assert!(LockCosignDueByFrame::<Test>::get(
			CurrentFrameId::get() + LockReleaseCosignDeadlineFrames::get()
		)
		.contains(&1));
		assert!(VaultViewOfCosignPendingLocks::get().contains_key(&1));
		assert!(LocksById::<Test>::get(1).is_some());
		System::assert_last_event(
			Event::<Test>::BitcoinUtxoCosignRequested {
				vault_id: 1,
				lock_id: 1,
				release_number: 1,
			}
			.into(),
		);

		assert_eq!(
			Balances::free_balance(who),
			2_000 + lock.cosigner_guarantee.basis.btc_value_in_microgons()
		);
	});
}

#[test]
fn externally_spent_bitcoin_without_fissions_releases_the_vault_securitization() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let who = 1;
		let securitized_satoshis = SATOSHIS_PER_BITCOIN;
		set_argons(who, 2_000);
		BitcoinPriceInUsd::set(Some(FixedU128::saturating_from_integer(62_000)));
		ArgonPriceInUsd::set(Some(FixedU128::from_rational(95, 100)));
		let allocated = DefaultVault::get().securitization;

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			securitized_satoshis,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, securitized_satoshis));
		let locked_before_spend = DefaultVault::get().securitization_locked;

		assert_ok!(spent(1));

		assert!(!LocksById::<Test>::contains_key(1));
		assert_eq!(WatchedUtxosById::get().len(), 0);
		assert_eq!(DefaultVault::get().securitization_locked, 0);
		assert_eq!(DefaultVault::get().securitization, allocated);
		assert_eq!(DefaultVault::get().get_relock_capacity(), locked_before_spend);
		assert!(System::events().iter().any(|record| matches!(
			record.event,
			RuntimeEvent::BitcoinLocks(Event::<Test>::BitcoinLockTerminated {
				lock_id: 1,
				was_utxo_spent: true,
				burned_argons: 0,
				..
			})
		)));
	});
}

#[test]
fn outside_spend_and_expiry_burn_the_same_fission_redemption_value() {
	set_bitcoin_height(12);
	let mut outcomes = Vec::new();
	for is_externally_spent in [true, false] {
		outcomes.push(new_test_ext().execute_with(|| {
			System::set_block_number(1);
			ArgonPriceInUsd::set(Some(FixedU128::one()));
			let account_id = 2;
			set_argons(account_id, 100_000 * MICROGONS_PER_ARGON);
			assert_ok!(BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(account_id),
				1,
				SATOSHIS_PER_BITCOIN,
				CompressedBitcoinPubkey([1; 33]),
				None,
			));
			assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
			let lock = LocksById::<Test>::get(1).expect("funded lock");
			let rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
			MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
				_ = rates.try_push((12, rate));
			});
			assert_ok!(BitcoinFissions::create(
				RuntimeOrigin::signed(account_id),
				0,
				77,
				1,
				SATOSHIS_PER_BITCOIN / 2,
				rate,
				None
			));
			ArgonPriceInUsd::set(Some(FixedU128::from_rational(1, 2)));
			let fission = FissionByOwnerAndId::<Test>::get(account_id, 0).expect("active fission");
			let fission_basis = BitcoinSecuritizationBasis {
				satoshis: fission.satoshis,
				microgons_at_target_per_btc: fission.microgons_at_target_per_btc,
				tick: 0,
			};
			let redemption = BitcoinLocks::calculate_redemption_amount_from_satoshis(
				&fission.satoshis,
				Some(fission_basis.btc_value_in_microgons()),
			)
			.expect("redemption quote");
			let whole_lock_redemption = BitcoinLocks::calculate_redemption_amount_from_satoshis(
				&lock.funded_satoshis,
				Some(lock.cosigner_guarantee.basis.btc_value_in_microgons()),
			)
			.expect("whole-Lock redemption quote");
			assert!(redemption < whole_lock_redemption);
			let insured_fission_amount =
				lock.cosigner_guarantee.securitization_for_satoshis(fission.satoshis);
			assert!(
				insured_fission_amount <
					lock.cosigner_guarantee.securitization_for_satoshis(lock.funded_satoshis)
			);
			let vault_before = DefaultVault::get();

			if is_externally_spent {
				assert_ok!(spent(1));
			} else {
				set_bitcoin_height(LocksById::<Test>::get(1).unwrap().vault_claim_height);
				BitcoinLocks::on_initialize(2);
			}
			let vault_after = DefaultVault::get();
			let burned = vault_before.securitization - vault_after.securitization;
			assert!(redemption > insured_fission_amount);
			assert_eq!(burned, redemption);
			assert!(System::events().iter().any(|record| matches!(
				record.event,
				RuntimeEvent::BitcoinLocks(Event::<Test>::BitcoinLockTerminated {
					lock_id: 1,
					was_utxo_spent,
					burned_argons,
					..
				}) if was_utxo_spent == is_externally_spent && burned_argons == burned
			)));
			assert_eq!(vault_after.total_satoshis, 0);
			assert_eq!(vault_after.securitized_satoshis, 0);
			assert_eq!(vault_after.securitization_locked, 0);
			assert_eq!(
				vault_after.get_relock_capacity(),
				vault_before.get_relock_capacity() +
					lock.cosigner_guarantee.securitization_for_satoshis(lock.funded_satoshis) -
					burned
			);
			assert!(!LocksById::<Test>::contains_key(1));
			burned
		}));
	}
	assert_eq!(outcomes[0], outcomes[1]);
}

#[test]
fn failed_expiry_retries_after_bitcoin_advances_without_blocking_other_locks() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(62_000)));
		ArgonPriceInUsd::set(Some(FixedU128::one()));
		set_argons(2, 100_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let microgons_at_target_per_btc = LocksById::<Test>::get(1)
			.unwrap()
			.cosigner_guarantee
			.basis
			.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|history| {
			history.try_push((12, microgons_at_target_per_btc)).unwrap()
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			microgons_at_target_per_btc,
			None
		));

		let lock = LocksById::<Test>::get(1).unwrap();
		let liquid = FissionByOwnerAndId::<Test>::get(2, 0).unwrap();
		let pending_mint = pallet_mint::PendingBitcoinMintsByIndex::<Test>::get(0).unwrap();
		let expiry = lock.vault_claim_height;

		// A second failed Lock must get a turn even while prices remain unavailable.
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([2; 33]),
			None,
		));
		assert_ok!(funding_received(2, SATOSHIS_PER_BITCOIN));
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			1,
			78,
			2,
			SATOSHIS_PER_BITCOIN / 2,
			microgons_at_target_per_btc,
			None,
		));
		let reported_position = MockTreasuryPositionProvider::bitcoin_position(2, 1);

		// A third Lock has no Liquid debt and can expire without a price quote.
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([3; 33]),
			None,
		));
		assert_ok!(funding_received(3, SATOSHIS_PER_BITCOIN));
		BitcoinPriceInUsd::set(None);
		set_bitcoin_height(expiry);
		BitcoinLocks::on_initialize(2);

		assert_eq!(LocksById::<Test>::get(1).unwrap().encode(), lock.encode());
		assert_eq!(FissionByOwnerAndId::<Test>::get(2, 0), Some(liquid));
		assert_eq!(MockTreasuryPositionProvider::bitcoin_position(2, 1), reported_position);
		assert!(PendingLockExpirations::<Test>::contains_key(1));
		assert!(LockExpirationsByBitcoinHeight::<Test>::get(expiry).is_empty());
		assert!(!LocksById::<Test>::contains_key(3));
		assert!(!PendingLockExpirations::<Test>::contains_key(3));
		assert!(PendingLockExpirations::<Test>::contains_key(2));

		// The original expiry bucket is gone and Bitcoin has advanced; the retry remains durable.
		set_bitcoin_height(expiry + 1);
		BitcoinLocks::on_initialize(3);
		let first_retried = LastRetriedLockExpiration::<Test>::get().unwrap();
		BitcoinLocks::on_initialize(4);
		let second_retried = LastRetriedLockExpiration::<Test>::get().unwrap();
		assert_ne!(first_retried, second_retried);
		assert_eq!(PendingLockExpirations::<Test>::iter_keys().count(), 2);
		assert!(PendingLockExpirations::<Test>::contains_key(1));
		assert!(LocksById::<Test>::contains_key(1));
		assert_eq!(FissionIdsByLockId::<Test>::get(1).into_iter().collect::<Vec<_>>(), vec![0]);
		assert!(LockIdsByVaultId::<Test>::contains_key(1, 1));

		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(62_000)));
		set_bitcoin_height(expiry + 2);
		BitcoinLocks::on_initialize(5);
		assert_eq!(PendingLockExpirations::<Test>::iter_keys().count(), 1);
		BitcoinLocks::on_initialize(6);

		assert_eq!(PendingLockExpirations::<Test>::iter_keys().count(), 0);
		assert!(!LocksById::<Test>::contains_key(2));
		assert!(!FissionByOwnerAndId::<Test>::contains_key(2, 1));
		assert!(!PendingLockExpirations::<Test>::contains_key(1));
		assert!(!LocksById::<Test>::contains_key(1));
		assert!(!FissionByOwnerAndId::<Test>::contains_key(2, 0));
		assert!(FissionIdsByLockId::<Test>::get(1).is_empty());
		assert!(!LockIdsByVaultId::<Test>::contains_key(1, 1));
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(2, 1).activated_securitization,
			0
		);
		assert_eq!(pallet_mint::PendingBitcoinMintsByIndex::<Test>::get(0), Some(pending_mint));
	});
}

#[test]
fn expiring_bitcoin_without_fissions_releases_the_vault_securitization() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(1, 2_000);
		let allocated = DefaultVault::get().securitization;
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(1),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let locked_before_expiry = DefaultVault::get().securitization_locked;
		pallet_mint::MintedBitcoinMicrogons::<Test>::set(123);

		set_bitcoin_height(LocksById::<Test>::get(1).unwrap().vault_claim_height);
		BitcoinLocks::on_initialize(2);
		assert!(!LocksById::<Test>::contains_key(1));
		assert_eq!(DefaultVault::get().securitization, allocated);
		assert_eq!(DefaultVault::get().get_relock_capacity(), locked_before_expiry);
		assert_eq!(DefaultVault::get().securitization_locked, 0);
		assert_eq!(pallet_mint::MintedBitcoinMicrogons::<Test>::get(), 123);
		assert!(System::events().iter().any(|record| matches!(
			record.event,
			RuntimeEvent::BitcoinLocks(Event::<Test>::BitcoinLockTerminated {
				lock_id: 1,
				was_utxo_spent: false,
				burned_argons: 0,
				..
			})
		)));
	});
}

#[test]
fn external_spend_closes_the_fission_without_removing_its_pending_mint() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let account_id = 2;
		set_argons(account_id, 100_000 * MICROGONS_PER_ARGON);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(account_id),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));

		let lock = LocksById::<Test>::get(1).expect("lock");
		let fission_rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, fission_rate));
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(account_id),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			fission_rate,
			None
		));

		let fission = FissionByOwnerAndId::<Test>::get(account_id, 0).expect("fission");
		let vault_securitization = DefaultVault::get().securitization;
		let pending_indices = pallet_mint::PendingMintIndicesByLockId::<Test>::get(1);
		assert_eq!(pending_indices.as_slice(), &[0]);

		ArgonPriceInUsd::set(Some(FixedU128::from_rational(1, 2)));
		let whole_lock_redemption = BitcoinLocks::calculate_redemption_amount_from_satoshis(
			&lock.funded_satoshis,
			Some(lock.cosigner_guarantee.basis.btc_value_in_microgons()),
		)
		.expect("whole-lock redemption amount");
		let fission_basis = BitcoinSecuritizationBasis {
			satoshis: fission.satoshis,
			microgons_at_target_per_btc: fission.microgons_at_target_per_btc,
			tick: 0,
		};
		let fission_redemption = BitcoinLocks::calculate_redemption_amount_from_satoshis(
			&fission.satoshis,
			Some(fission_basis.btc_value_in_microgons()),
		)
		.expect("Fission redemption amount");
		assert!(fission_redemption < whole_lock_redemption);
		assert!(fission_redemption > fission.cosigner_guarantee.guaranteed_microgons);
		pallet_mint::MintedBitcoinMicrogons::<Test>::set(fission_redemption);

		assert_ok!(spent(1));

		assert!(!LocksById::<Test>::contains_key(1));
		assert_eq!(DefaultVault::get().securitization, vault_securitization - fission_redemption);
		assert!(!FissionByOwnerAndId::<Test>::contains_key(account_id, 0));
		assert_eq!(pallet_mint::PendingMintIndicesByLockId::<Test>::get(1), pending_indices);
		assert!(pallet_mint::PendingBitcoinMintsByIndex::<Test>::contains_key(0));
		assert_eq!(pallet_mint::MintedBitcoinMicrogons::<Test>::get(), 0);
		assert_eq!(
			AccountBitcoinChanges::get(),
			vec![
				(account_id, fission.liquidity_promised, true),
				(account_id, fission.liquidity_promised, false),
			]
		);
	});
}

#[test]
fn external_spend_uses_uncommitted_vault_securitization_above_the_guarantee() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let account_id = 2;
		set_argons(account_id, 100_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(account_id),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let lock = LocksById::<Test>::get(1).expect("funded lock");
		let rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, rate));
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(account_id),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN,
			rate,
			None
		));
		ArgonPriceInUsd::set(Some(FixedU128::from_rational(1, 2)));
		let redemption = BitcoinLocks::calculate_redemption_amount_from_satoshis(
			&SATOSHIS_PER_BITCOIN,
			Some(lock.cosigner_guarantee.basis.btc_value_in_microgons()),
		)
		.expect("redemption quote");
		let coverage = lock.cosigner_guarantee.guaranteed_microgons;
		let vault_before = DefaultVault::get().securitization;
		assert!(redemption > coverage);
		assert!(redemption < vault_before);
		pallet_mint::MintedBitcoinMicrogons::<Test>::set(redemption);

		assert_ok!(spent(1));

		assert_eq!(DefaultVault::get().securitization, vault_before - redemption);
		assert_eq!(pallet_mint::MintedBitcoinMicrogons::<Test>::get(), 0);
		assert!(!FissionByOwnerAndId::<Test>::contains_key(account_id, 0));
	});
}

#[test]
fn expiring_fission_burns_its_full_redemption_without_charging_non_liquid_bitcoin() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let account_id = 2;
		set_argons(account_id, 100_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(account_id),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let lock = LocksById::<Test>::get(1).expect("lock");
		let fission_rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, fission_rate));
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(account_id),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			fission_rate,
			None
		));
		let fission = FissionByOwnerAndId::<Test>::get(account_id, 0).expect("fission");
		ArgonPriceInUsd::set(Some(FixedU128::from_rational(1, 2)));
		let fission_btc_value =
			FixedU128::from_rational(fission.satoshis as u128, SATOSHIS_PER_BITCOIN as u128)
				.saturating_mul_int(fission.microgons_at_target_per_btc);
		let redemption = BitcoinLocks::calculate_redemption_amount_from_satoshis(
			&fission.satoshis,
			Some(fission_btc_value),
		)
		.expect("redemption quote");
		let expected_burn = redemption;
		let whole_lock_redemption = BitcoinLocks::calculate_redemption_amount_from_satoshis(
			&lock.funded_satoshis,
			Some(lock.cosigner_guarantee.basis.btc_value_in_microgons()),
		)
		.expect("whole-Lock redemption quote");
		assert!(expected_burn < whole_lock_redemption);
		let allocated = DefaultVault::get().securitization;
		assert!(expected_burn < allocated);
		assert!(expected_burn > fission.cosigner_guarantee.guaranteed_microgons);
		assert!(fission_btc_value < lock.cosigner_guarantee.basis.btc_value_in_microgons());
		pallet_mint::MintedBitcoinMicrogons::<Test>::set(expected_burn);

		// Expiry must apply the Fission's price cap before converting an extreme live quote.
		BitcoinPriceInUsd::set(Some(FixedU128::from_inner(u128::MAX)));
		set_bitcoin_height(LocksById::<Test>::get(1).unwrap().vault_claim_height);
		BitcoinLocks::on_initialize(2);
		assert!(!LocksById::<Test>::contains_key(1));
		assert!(!FissionByOwnerAndId::<Test>::contains_key(account_id, 0));
		assert_eq!(DefaultVault::get().securitization, allocated - expected_burn);
		assert_eq!(pallet_mint::MintedBitcoinMicrogons::<Test>::get(), 0);
	});
}

#[test]
fn expiry_sums_each_fission_redemption_basis() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let account_id = 2;
		set_argons(account_id, 100_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(account_id),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let lock = LocksById::<Test>::get(1).expect("lock");
		let rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, rate));
			_ = rates.try_push((13, rate / 2));
		});
		for (fission_id, fission_rate) in [(0, rate), (1, rate / 2)] {
			assert_ok!(BitcoinFissions::create(
				RuntimeOrigin::signed(account_id),
				fission_id,
				77 + fission_id,
				1,
				SATOSHIS_PER_BITCOIN / 4,
				fission_rate,
				None
			));
		}
		ArgonPriceInUsd::set(Some(FixedU128::from_rational(1, 2)));
		let fission_redemption = [0, 1]
			.into_iter()
			.map(|fission_id| {
				let fission = FissionByOwnerAndId::<Test>::get(account_id, fission_id)
					.expect("active fission");
				let basis = BitcoinSecuritizationBasis {
					satoshis: fission.satoshis,
					microgons_at_target_per_btc: fission.microgons_at_target_per_btc,
					tick: 0,
				};
				BitcoinLocks::calculate_redemption_amount_from_satoshis(
					&fission.satoshis,
					Some(basis.btc_value_in_microgons()),
				)
				.expect("Fission redemption quote")
			})
			.sum::<u128>();
		let expected_burn = fission_redemption;
		let whole_lock_redemption = BitcoinLocks::calculate_redemption_amount_from_satoshis(
			&lock.funded_satoshis,
			Some(lock.cosigner_guarantee.basis.btc_value_in_microgons()),
		)
		.expect("whole-Lock redemption quote");
		assert!(expected_burn < whole_lock_redemption);
		let vault_before = DefaultVault::get().securitization;
		assert!(expected_burn < vault_before);
		assert!(expected_burn > 0);
		pallet_mint::MintedBitcoinMicrogons::<Test>::set(expected_burn);

		set_bitcoin_height(LocksById::<Test>::get(1).unwrap().vault_claim_height);
		BitcoinLocks::on_initialize(2);

		assert_eq!(DefaultVault::get().securitization, vault_before - expected_burn);
		assert_eq!(pallet_mint::MintedBitcoinMicrogons::<Test>::get(), 0);
		assert!(!FissionByOwnerAndId::<Test>::contains_key(account_id, 0));
		assert!(!FissionByOwnerAndId::<Test>::contains_key(account_id, 1));
	});
}

#[test]
fn expiring_fission_uses_uncommitted_vault_securitization_above_the_guarantee() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let account_id = 2;
		set_argons(account_id, 100_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(account_id),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let lock = LocksById::<Test>::get(1).expect("lock");
		let rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, rate));
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(account_id),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN,
			rate,
			None
		));
		ArgonPriceInUsd::set(Some(FixedU128::from_rational(1, 2)));
		let current_redemption = BitcoinLocks::calculate_redemption_amount_from_satoshis(
			&SATOSHIS_PER_BITCOIN,
			Some(lock.cosigner_guarantee.basis.btc_value_in_microgons()),
		)
		.expect("redemption quote");
		let coverage = lock.cosigner_guarantee.securitization_for_satoshis(lock.funded_satoshis);
		assert!(current_redemption > coverage);
		let vault_before = DefaultVault::get().securitization;

		set_bitcoin_height(LocksById::<Test>::get(1).unwrap().vault_claim_height);
		BitcoinLocks::on_initialize(2);
		assert_eq!(DefaultVault::get().securitization, vault_before - current_redemption);
	});
}

#[test]
fn spent_after_release_request_schedules_securitization_release() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let who = 1;
		set_argons(who, 2_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			SATOSHIS_PER_BITCOIN,
			DefaultVaultBitcoinPubkey::get().into(),
			None
		));
		let vault = DefaultVault::get();
		let lock = LocksById::<Test>::get(1).unwrap();
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(who),
			1,
			make_script_pubkey(&[0; 32]),
			SATOSHIS_PER_BITCOIN - 11,
			11
		));
		let cosign_due_frame = CurrentFrameId::get() + LockReleaseCosignDeadlineFrames::get();

		assert_ok!(spent(1));

		assert!(!LocksById::<Test>::contains_key(1));
		assert!(!LockReleaseRequestsById::<Test>::contains_key(1));
		assert!(LockCosignDueByFrame::<Test>::get(cosign_due_frame).is_empty());
		assert!(VaultViewOfCosignPendingLocks::get().get(&1).unwrap().is_empty());
		assert_eq!(DefaultVault::get().securitization_locked, 0);
		assert_eq!(
			DefaultVault::get().get_relock_capacity(),
			lock.cosigner_guarantee.basis.btc_value_in_microgons()
		);
		assert_eq!(DefaultVault::get().securitization, vault.securitization);
		System::assert_last_event(
			Event::<Test>::BitcoinSpentAfterRelease {
				vault_id: 1,
				lock_id: 1,
				release_number: 1,
				bitcoin_height: 12,
			}
			.into(),
		);
	});
}

#[test]
fn overdue_full_release_pays_insured_redemption() {
	set_bitcoin_height(1);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let who = 1;
		let funded_satoshis = SATOSHIS_PER_BITCOIN + 5_000;
		set_argons(who, 2_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			funded_satoshis,
			DefaultVaultBitcoinPubkey::get().into(),
			None
		));
		assert_ok!(funding_received(1, funded_satoshis));
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(who),
			1,
			make_script_pubkey(&[0; 32]),
			funded_satoshis - 2_000,
			2_000
		));
		let request = LockReleaseRequestsById::<Test>::get(1).unwrap();
		let cosign_due_frame = request.cosign_due_frame;
		let lock = LocksById::<Test>::get(1).expect("funded lock");
		let insurance = lock.cosigner_guarantee.securitization_for_satoshis(lock.funded_satoshis);
		let expected_compensation = insurance.min(request.securitization_at_risk);
		let vault_before = DefaultVault::get().securitization;
		assert!(insurance > 0);
		BitcoinPriceInUsd::set(Some(FixedU128::saturating_from_integer(10_000)));

		CurrentFrameId::set(cosign_due_frame);
		System::set_block_number(2);
		BitcoinLocks::on_initialize(2);

		assert!(!LocksById::<Test>::contains_key(1));
		assert!(!LockReleaseRequestsById::<Test>::contains_key(1));
		assert!(LockCosignDueByFrame::<Test>::get(cosign_due_frame).is_empty());
		assert_eq!(DefaultVault::get().securitization, vault_before - expected_compensation);
		System::assert_last_event(
			Event::<Test>::BitcoinCosignPastDue {
				vault_id: 1,
				lock_id: 1,
				release_number: 1,
				compensation_amount: expected_compensation,
				compensated_account_id: who,
			}
			.into(),
		);
	});
}

#[test]
fn overdue_partial_release_keeps_the_lock_and_fissions_active() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let owner = 2;
		set_argons(owner, 100_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(owner),
			1,
			SATOSHIS_PER_BITCOIN,
			DefaultVaultBitcoinPubkey::get().into(),
			None,
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let target_rate = LocksById::<Test>::get(1)
			.expect("funded lock")
			.cosigner_guarantee
			.basis
			.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, target_rate));
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(owner),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			target_rate,
			None
		));
		let promised = FissionByOwnerAndId::<Test>::get(owner, 0)
			.expect("active fission")
			.liquidity_promised;
		pallet_mint::MintedBitcoinMicrogons::<Test>::set(promised);
		let vault_before = DefaultVault::get().securitization;
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(owner),
			1,
			make_script_pubkey(&[3; 32]),
			SATOSHIS_PER_BITCOIN / 4,
			1_000,
		));
		assert!(
			LockReleaseRequestsById::<Test>::get(1).unwrap().change_satoshis >=
				SATOSHIS_PER_BITCOIN / 2
		);

		assert_ok!(BitcoinLocks::cosign_bitcoin_overdue(1));

		assert!(LocksById::<Test>::contains_key(1));
		assert!(!LockReleaseRequestsById::<Test>::contains_key(1));
		assert!(FissionByOwnerAndId::<Test>::contains_key(owner, 0));
		assert_eq!(pallet_mint::MintedBitcoinMicrogons::<Test>::get(), promised);
		assert_eq!(DefaultVault::get().securitization, vault_before);
		assert_eq!(WatchedUtxosById::get().len(), 1);
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(owner),
			1,
			make_script_pubkey(&[4; 32]),
			SATOSHIS_PER_BITCOIN / 4,
			1_000,
		));
	});
}

#[test]
fn cosigned_release_schedules_securitization_release() {
	set_bitcoin_height(1);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let who = 2;
		let funded_satoshis = SATOSHIS_PER_BITCOIN + 25_000;
		let secp = bitcoin::secp256k1::Secp256k1::new();
		let owner_pubkey =
			bitcoin::secp256k1::SecretKey::new(&mut bitcoin::secp256k1::rand::thread_rng())
				.public_key(&secp)
				.serialize();
		set_argons(who, 2_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			funded_satoshis,
			owner_pubkey.into(),
			None
		));
		let vault = DefaultVault::get();
		let lock = LocksById::<Test>::get(1).unwrap();
		assert_ok!(funding_received(1, funded_satoshis));
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(who),
			1,
			make_script_pubkey(&[0; 32]),
			funded_satoshis - 11,
			11
		));
		let cosign_due_frame = CurrentFrameId::get() + LockReleaseCosignDeadlineFrames::get();
		let signature = BitcoinSignature(BoundedVec::truncate_from([0u8; 73].to_vec()));
		let signatures = BoundedVec::truncate_from(vec![signature.clone()]);

		assert_err!(
			BitcoinLocks::cosign_release(RuntimeOrigin::signed(2), 1, signatures.clone()),
			Error::<Test>::NoPermissions
		);
		assert_ok!(BitcoinLocks::cosign_release(RuntimeOrigin::signed(1), 1, signatures.clone()));

		assert!(!LocksById::<Test>::contains_key(1));
		assert!(!LockReleaseRequestsById::<Test>::contains_key(1));
		assert!(LockCosignDueByFrame::<Test>::get(cosign_due_frame).is_empty());
		assert_eq!(DefaultVault::get().securitization_locked, 0);
		assert_eq!(
			DefaultVault::get().get_relock_capacity(),
			lock.cosigner_guarantee.basis.btc_value_in_microgons()
		);
		assert_eq!(DefaultVault::get().securitization, vault.securitization);
		assert_eq!(
			LockReleaseCosignHeightById::<Test>::get(1),
			Some(LockReleaseCosignHeight {
				cosign_height: 1,
				previous_cosign_height: None,
				release_number: 1,
			})
		);
		System::assert_last_event(
			Event::<Test>::BitcoinUtxoCosigned {
				vault_id: 1,
				lock_id: 1,
				release_number: 1,
				signatures,
			}
			.into(),
		);
	});
}

#[test]
fn test_redemption_amount_vs_market() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		BitcoinPriceInUsd::set(Some(FixedU128::from_rational(60_000_50, 1_00)));

		let market_rate =
			StaticPriceProvider::get_btc_price_in_market_microgons(100).expect("should have price");
		assert_eq!(market_rate, 60_000);
		assert_eq!(
			BitcoinLocks::calculate_redemption_amount_from_satoshis(&100, None).unwrap(),
			60_000
		);

		assert_eq!(
			BitcoinLocks::calculate_redemption_amount(u128::MAX, None).map_err(DispatchError::from),
			Err(Error::<Test>::OverflowError.into()),
		);
		assert_ok!(
			BitcoinLocks::calculate_redemption_amount(u128::MAX, Some(1))
				.map_err(DispatchError::from),
			1
		);
		assert_ok!(
			BitcoinLocks::calculate_redemption_amount(1, Some(u128::MAX))
				.map_err(DispatchError::from),
			1
		);
	});
}

#[test]
fn cosign_release_rejects_invalid_signature_with_real_verifier() {
	new_test_ext().execute_with(|| {
		UseRealBitcoinVerifier::set(true);
		set_bitcoin_height(1);
		System::set_block_number(1);

		let network = bitcoin::Network::Regtest;
		let secp = bitcoin::secp256k1::Secp256k1::new();

		let vault_privkey = bitcoin::PrivateKey::generate(network);
		DefaultVaultBitcoinPubkey::set(vault_privkey.public_key(&secp));
		DefaultVaultReclaimBitcoinPubkey::set(
			bitcoin::PrivateKey::generate(network).public_key(&secp),
		);

		let owner_pubkey: CompressedBitcoinPubkey =
			bitcoin::PrivateKey::generate(network).public_key(&secp).into();
		let who = 2;
		let satoshis = SATOSHIS_PER_BITCOIN + 25_000;
		set_argons(who, 2_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			satoshis,
			owner_pubkey,
			None
		));
		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.vault_pubkey, vault_privkey.public_key(&secp).into());
		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			UtxoRef { txid: H256Le([1; 32]), output_index: 0 },
			satoshis / 2,
			1,
		));
		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			UtxoRef { txid: H256Le([2; 32]), output_index: 1 },
			satoshis - satoshis / 2,
			1,
		));
		assert_ok!(Balances::mint_into(
			&who,
			lock.cosigner_guarantee.basis.btc_value_in_microgons()
		));

		let release_script_pubkey = make_script_pubkey(&[0; 32]);
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(who),
			1,
			release_script_pubkey.clone(),
			satoshis - 11,
			11
		));
		let lock = LocksById::<Test>::get(1).unwrap();
		let script_args = CosignScriptArgs {
			vault_pubkey: lock.vault_pubkey,
			owner_pubkey: lock.owner_pubkey,
			vault_claim_pubkey: lock.vault_claim_pubkey,
			created_at_height: lock.created_at_height,
			open_claim_height: lock.open_claim_height,
			vault_claim_height: lock.vault_claim_height,
		};
		let releaser = CosignReleaser::new(
			script_args,
			lock.funding_utxos
				.iter()
				.map(|(utxo_ref, satoshis)| (utxo_ref.clone(), *satoshis))
				.collect(),
			ReleaseStep::VaultCosign,
			Amount::from_sat(11),
			release_script_pubkey.clone().into(),
			GetBitcoinNetwork::get().into(),
		)
		.expect("should build releaser");

		let mut invalid_releaser = releaser.clone();
		let invalid_signatures =
			invalid_releaser.sign(bitcoin::PrivateKey::generate(network)).unwrap();
		let invalid_signatures = BoundedVec::truncate_from(
			invalid_signatures
				.into_iter()
				.map(|(signature, _)| signature.try_into().unwrap())
				.collect(),
		);

		assert_err!(
			BitcoinLocks::cosign_release(RuntimeOrigin::signed(1), 1, invalid_signatures),
			Error::<Test>::BitcoinInvalidCosignature
		);

		let mut valid_releaser = releaser;
		let valid_signatures = valid_releaser.sign(vault_privkey).unwrap();
		let valid_signatures = valid_signatures
			.into_iter()
			.map(|(signature, _)| signature.try_into().unwrap())
			.collect::<Vec<BitcoinSignature>>();
		assert!(valid_releaser
			.verify_signatures_raw(lock.vault_pubkey, &valid_signatures)
			.unwrap());
		assert_err!(
			BitcoinLocks::cosign_release(
				RuntimeOrigin::signed(1),
				1,
				BoundedVec::truncate_from(valid_signatures[..1].to_vec()),
			),
			Error::<Test>::BitcoinInvalidCosignature
		);

		assert_ok!(BitcoinLocks::cosign_release(
			RuntimeOrigin::signed(1),
			1,
			BoundedVec::truncate_from(valid_signatures)
		));

		UseRealBitcoinVerifier::set(false);
	});
}

#[test]
fn it_rejects_duplicate_release_request() {
	new_test_ext().execute_with(|| {
		set_bitcoin_height(1);
		System::set_block_number(1);

		let pubkey = DefaultVaultBitcoinPubkey::get().into();
		let who = 1;
		let satoshis = SATOSHIS_PER_BITCOIN;
		set_argons(who, 2_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			satoshis,
			pubkey,
			None
		));
		assert_ok!(funding_received(1, satoshis));
		assert_ok!(Balances::mint_into(&who, 200_000 * MICROGONS_PER_ARGON));

		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(who),
			1,
			make_script_pubkey(&[0; 32]),
			satoshis - 10,
			10
		));
		assert_noop!(
			BitcoinLocks::request_release(
				RuntimeOrigin::signed(who),
				1,
				make_script_pubkey(&[0; 32]),
				satoshis - 10,
				10
			),
			Error::<Test>::LockInProcessOfRelease
		);
	});
}

#[test]
fn funding_amount_does_not_rewrite_securitization() {
	new_test_ext().execute_with(|| {
		set_bitcoin_height(1);
		System::set_block_number(1);

		let pubkey = CompressedBitcoinPubkey([1; 33]);
		let who = 1;
		let satoshis = 150_000_000;
		BitcoinPriceInUsd::set(Some(FixedU128::saturating_from_integer(100)));
		let apr = FixedU128::from_float(0.00000001);
		DefaultVault::mutate(|a| {
			a.securitization = 250_000_000_000;
			a.terms.bitcoin_base_fee = 1000;
			a.terms.bitcoin_annual_percent_rate = apr;
		});
		set_argons(who, 5000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			satoshis,
			pubkey,
			None
		));

		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.cosigner_guarantee.basis.btc_value_in_microgons(), 150_000_000);
		assert_eq!(lock.security_fees, 1000 + 1);

		assert_ok!(funding_received(1, satoshis + 5000));
		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.cosigner_guarantee.basis.btc_value_in_microgons(), 150_000_000);
		assert_eq!(lock.funded_satoshis, satoshis + 5000);
		assert_eq!(lock.security_fees, 1000 + 1, "fees shouldn't change");
		assert_eq!(DefaultVault::get().securitized_satoshis, satoshis);

		// A smaller funding output is tracked independently from the existing coverage.
		let pubkey2 = CompressedBitcoinPubkey([2; 33]);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(who),
			1,
			100_000_000,
			pubkey2,
			None
		));
		let lock = LocksById::<Test>::get(2).unwrap();
		assert_eq!(lock.cosigner_guarantee.basis.btc_value_in_microgons(), 100_000_000);
		assert_eq!(lock.security_fees, 1000 + 1);

		let actual_sats: Satoshis = 100_000_000 - 3000;
		assert_ok!(funding_received(2, actual_sats));
		let lock = LocksById::<Test>::get(2).unwrap();
		assert_eq!(lock.cosigner_guarantee.basis.btc_value_in_microgons(), 100_000_000);
		assert_eq!(lock.funded_satoshis, actual_sats);
		assert_eq!(lock.cosigner_guarantee.basis.satoshis, 100_000_000);
		assert_eq!(lock.security_fees, 1000 + 1, "fees shouldn't change");
		assert_eq!(DefaultVault::get().securitized_satoshis, satoshis + actual_sats);
	});
}

#[test]
fn set_flexible_includes_liquids_and_only_funded_securitization() {
	new_test_ext().execute_with(|| {
		set_bitcoin_height(1);
		System::set_block_number(1);

		let securitized_satoshis = SATOSHIS_PER_BITCOIN;
		let funded_satoshis = securitized_satoshis - 3_000;
		set_argons(1, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(1),
			1,
			securitized_satoshis,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, funded_satoshis));
		BitcoinLocks::on_finalize(1);
		let rate = LocksById::<Test>::get(1)
			.unwrap()
			.cosigner_guarantee
			.basis
			.microgons_at_target_per_btc;
		for id in 0..2 {
			assert_ok!(BitcoinFissions::create(
				RuntimeOrigin::signed(1),
				id,
				id + 77,
				1,
				SATOSHIS_PER_BITCOIN / 4,
				rate,
				None
			));
		}
		let vault = DefaultVault::get();
		let activated = vault.get_activated_securitization();
		assert!(activated < vault.securitization_locked);

		assert_ok!(BitcoinLocks::set_flexible(RuntimeOrigin::signed(1), 1, true));
		assert!(LocksById::<Test>::get(1).unwrap().is_flexible);
		assert_eq!(DefaultVault::get().flexible_securitization_locked, activated);

		assert_ok!(BitcoinLocks::set_flexible(RuntimeOrigin::signed(1), 1, false));
		assert!(!LocksById::<Test>::get(1).unwrap().is_flexible);
		assert_eq!(DefaultVault::get().flexible_securitization_locked, 0);
		assert_eq!(DefaultVault::get().get_activated_securitization(), activated);
	});
}

#[test]
fn underfunded_lock_uses_funded_satoshis_when_spent_externally() {
	new_test_ext().execute_with(|| {
		set_bitcoin_height(1);
		System::set_block_number(1);

		let securitized_satoshis = SATOSHIS_PER_BITCOIN;
		let funded_satoshis = securitized_satoshis - 3_000;
		set_argons(1, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(1),
			1,
			securitized_satoshis,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		assert_ok!(funding_received(1, funded_satoshis));
		assert_ok!(spent(1));

		let vault = DefaultVault::get();
		assert_eq!(vault.securitized_satoshis, 0);
		assert!(!LocksById::<Test>::contains_key(1));
	});
}

#[test]
fn underfunded_lock_uses_funded_satoshis_when_cosign_is_overdue() {
	new_test_ext().execute_with(|| {
		set_bitcoin_height(1);
		System::set_block_number(1);

		let securitized_satoshis = SATOSHIS_PER_BITCOIN;
		let funded_satoshis = securitized_satoshis - 3_000;
		set_argons(1, 2_000_000);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(1),
			1,
			securitized_satoshis,
			DefaultVaultBitcoinPubkey::get().into(),
			None,
		));
		assert_ok!(funding_received(1, funded_satoshis));
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(1),
			1,
			make_script_pubkey(&[0; 32]),
			funded_satoshis - 1_000,
			1_000,
		));
		assert_ok!(BitcoinLocks::cosign_bitcoin_overdue(1));

		let vault = DefaultVault::get();
		assert_eq!(vault.securitized_satoshis, 0);
		assert!(!LocksById::<Test>::contains_key(1));
	});
}

#[test]
fn redemption_amount_matches_market_rate_at_non_one_dollar_target() {
	new_test_ext().execute_with(|| {
		BitcoinPriceInUsd::set(Some(FixedU128::saturating_from_integer(55_000)));
		ArgonPriceInUsd::set(Some(FixedU128::from_rational(110, 100)));
		ArgonTargetPriceInUsd::set(Some(FixedU128::from_rational(110, 100)));

		let market_rate =
			StaticPriceProvider::get_btc_price_in_market_microgons(SATOSHIS_PER_BITCOIN)
				.expect("should have price");
		let redemption_amount =
			BitcoinLocks::calculate_redemption_amount_from_satoshis(&SATOSHIS_PER_BITCOIN, None)
				.expect("should have redemption price");

		assert_eq!(market_rate, 50_000 * MICROGONS_PER_ARGON);
		assert_eq!(redemption_amount, market_rate);
	});
}

#[test]
fn it_should_record_btc_history() {
	new_test_ext().execute_with(|| {
		set_bitcoin_height(1);
		System::set_block_number(1);

		BitcoinPriceInUsd::set(Some(FixedU128::saturating_from_integer(100_000)));

		for i in 1..=12 {
			CurrentTick::set(i);
			System::initialize(
				&(System::block_number() + 1),
				&System::parent_hash(),
				&Default::default(),
			);
			BitcoinLocks::on_initialize(System::block_number());
			BitcoinLocks::on_finalize(System::block_number());
		}
		// only changes when first one expires
		assert_eq!(
			MicrogonsAtTargetPerBtcHistory::<Test>::get().to_vec(),
			vec![(12, 100_000 * MICROGONS_PER_ARGON)]
		);

		// set new price
		BitcoinPriceInUsd::set(Some(FixedU128::saturating_from_integer(120_000)));
		CurrentTick::set(13);
		System::initialize(
			&(System::block_number() + 1),
			&System::parent_hash(),
			&Default::default(),
		);
		BitcoinLocks::on_initialize(System::block_number());
		BitcoinLocks::on_finalize(System::block_number());
		assert_eq!(
			MicrogonsAtTargetPerBtcHistory::<Test>::get().to_vec(),
			vec![(12, 100_000 * MICROGONS_PER_ARGON), (13, 120_000 * MICROGONS_PER_ARGON)]
		);
	});
}

fn lock_options(microgons_at_target_per_btc: Balance) -> Option<LockOptions<Test>> {
	Some(LockOptions { microgons_at_target_per_btc, fee_coupon: None })
}

fn fee_coupon(
	beneficiary: u64,
	satoshis: Satoshis,
	fee_discount: Balance,
	securitization_space_to_unreserve: Balance,
	expires_at_frame: FrameId,
	nonce: u64,
) -> FeeCoupon<Test> {
	signed_fee_coupon(
		beneficiary,
		None,
		satoshis,
		fee_discount,
		securitization_space_to_unreserve,
		expires_at_frame,
		nonce,
	)
}

fn set_guarantee_fee_coupon(
	beneficiary: u64,
	lock_id: BitcoinLockId,
	satoshis: Satoshis,
	fee_discount: Balance,
	securitization_space_to_unreserve: Balance,
	expires_at_frame: FrameId,
	nonce: u64,
) -> FeeCoupon<Test> {
	signed_fee_coupon(
		beneficiary,
		Some(lock_id),
		satoshis,
		fee_discount,
		securitization_space_to_unreserve,
		expires_at_frame,
		nonce,
	)
}

fn signed_fee_coupon(
	beneficiary: u64,
	lock_id: Option<BitcoinLockId>,
	satoshis: Satoshis,
	fee_discount: Balance,
	securitization_space_to_unreserve: Balance,
	expires_at_frame: FrameId,
	nonce: u64,
) -> FeeCoupon<Test> {
	let genesis_hash = System::block_hash(0);
	let message = (
		FEE_COUPON_MESSAGE_KEY,
		genesis_hash,
		1u32,
		beneficiary,
		lock_id,
		satoshis,
		FEE_COUPON_TARGET_RATE,
		fee_discount,
		securitization_space_to_unreserve,
		expires_at_frame,
		nonce,
	)
		.using_encoded(blake2_256);
	FeeCoupon {
		fee_discount,
		securitization_space_to_unreserve,
		expires_at_frame,
		nonce,
		signature: polkadot_sdk::sp_runtime::testing::TestSignature(9, message.to_vec()),
	}
}

fn allow_fee_coupon_target_rate() {
	MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
		rates
			.try_push((1, FEE_COUPON_TARGET_RATE))
			.expect("fee coupon target rate should fit");
	});
}

fn make_script_pubkey(vec: &[u8]) -> BitcoinScriptPubkey {
	BitcoinScriptPubkey(BoundedVec::try_from(vec.to_vec()).unwrap())
}

#[test]
fn reports_collateral_changes_for_reservation_funding_and_termination() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		let lock = LocksById::<Test>::get(1).unwrap();
		let collateral = lock.cosigner_guarantee.guaranteed_microgons;
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(2, 1).activated_securitization,
			0
		);
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(2, 1).allocated_securitization,
			collateral
		);
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN / 2));
		let position = MockTreasuryPositionProvider::bitcoin_position(2, 1);
		assert_eq!(position.activated_securitization, collateral / 2);
		assert_eq!(position.allocated_securitization, collateral);
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|rates| {
			_ = rates.try_push((12, lock.cosigner_guarantee.basis.microgons_at_target_per_btc));
		});
		assert_ok!(BitcoinLocks::set_guarantee(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN / 2,
			lock_options(lock.cosigner_guarantee.basis.microgons_at_target_per_btc)
		));
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(2, 1).activated_securitization,
			collateral / 2
		);
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(2, 1).allocated_securitization,
			collateral / 2
		);
		assert_ok!(spent(1));
		assert!(!LocksById::<Test>::contains_key(1));
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(2, 1).activated_securitization,
			0
		);
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(2, 1).allocated_securitization,
			0
		);
	});
}

#[test]
fn funding_rolls_back_when_positions_reject_the_update() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		let lock = LocksById::<Test>::get(1).unwrap();
		let position_before_funding = MockTreasuryPositionProvider::bitcoin_position(2, 1);
		MockTreasuryPositionProvider::reject_bitcoin_updates();
		assert_ok!(BitcoinUtxos::watch_for_utxo(1, lock.utxo_script_pubkey));
		let block = BitcoinBlock { block_height: 12, block_hash: H256Le([1; 32]) };
		pallet_bitcoin_utxos::ConfirmedBitcoinBlockTip::<Test>::put(block.clone());
		assert_ok!(BitcoinUtxos::sync(
			RuntimeOrigin::none(),
			BitcoinUtxoSyncV2 {
				sync_to_block: block,
				funded: vec![BitcoinUtxoFunding {
					lock_id: 1,
					utxo_ref: UtxoRef { txid: H256Le([1; 32]), output_index: 0 },
					satoshis: SATOSHIS_PER_BITCOIN,
					expected_satoshis: SATOSHIS_PER_BITCOIN,
					bitcoin_height: 12,
				}],
				spent: vec![],
			},
		));
		System::assert_last_event(
			pallet_bitcoin_utxos::Event::<Test>::UtxoDetectedError {
				lock_id: 1,
				error: DispatchError::Unavailable,
			}
			.into(),
		);
		assert_eq!(LocksById::<Test>::get(1).unwrap().funded_satoshis, lock.funded_satoshis);
		assert!(LocksById::<Test>::get(1).unwrap().funding_utxos.is_empty());
		assert!(pallet_bitcoin_utxos::UtxoRefsByLockId::<Test>::get(1).is_empty());
		assert_eq!(MockTreasuryPositionProvider::bitcoin_position(2, 1), position_before_funding,);
	});
}

#[test]
fn liquid_creation_uses_paid_coverage_before_renting_the_shortfall() {
	for (reserved_satoshis, retained_argons, purchased_argons) in
		[(5_000_000, 0, 45_000), (60_000_000, 10_000, 0), (100_000_000, 50_000, 0)]
	{
		set_bitcoin_height(12);
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			BitcoinPriceInUsd::set(Some(FixedU128::from_u32(100_000)));
			set_argons(2, 1_000_000 * MICROGONS_PER_ARGON);
			assert_ok!(BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				reserved_satoshis,
				CompressedBitcoinPubkey([1; 33]),
				None
			));
			assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
			let before = LocksById::<Test>::get(1).unwrap();
			let rate = before.cosigner_guarantee.basis.microgons_at_target_per_btc;
			MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|history| {
				history.try_push((12, rate)).unwrap()
			});
			// Backing inherited from a longer-lived Lock must be counted only once on top-up.
			let maturity = argon_primitives::bitcoin::get_rounded_up_bitcoin_day_height(
				before.vault_claim_height,
			);
			let inherited_maturity = maturity + 144;
			let backing = before.cosigner_guarantee.guaranteed_microgons;
			LocksById::<Test>::mutate(1, |lock| {
				lock.as_mut()
					.unwrap()
					.cosigner_guarantee
					.fund_hold_extensions
					.try_insert(inherited_maturity, backing)
					.unwrap();
			});
			DefaultVault::mutate(|vault| {
				vault.securitization = backing + purchased_argons * MICROGONS_PER_ARGON;
				vault
					.securitization_release_schedule
					.get_mut(&maturity)
					.unwrap()
					.locked_commitments = 0;
				vault.scheduled_release(inherited_maturity).unwrap().locked_commitments = backing;
			});
			ChargeFee::set(true);
			assert_ok!(BitcoinFissions::create(
				RuntimeOrigin::signed(2),
				0,
				77,
				1,
				SATOSHIS_PER_BITCOIN / 2,
				rate,
				None
			));
			let lock = LocksById::<Test>::get(1).unwrap();
			let liquid = FissionByOwnerAndId::<Test>::get(2, 0).unwrap();
			assert_eq!(
				lock.cosigner_guarantee.guaranteed_microgons,
				retained_argons * MICROGONS_PER_ARGON
			);
			assert_eq!(
				liquid.cosigner_guarantee.guaranteed_microgons,
				50_000 * MICROGONS_PER_ARGON
			);
			assert_eq!(
				lock.security_fees - before.security_fees,
				DefaultVault::get()
					.terms
					.bitcoin_annual_percent_rate
					.saturating_mul_int(purchased_argons * MICROGONS_PER_ARGON)
			);
			assert_eq!(
				liquid.cosigner_guarantee.fund_hold_extensions.values().sum::<Balance>(),
				backing - retained_argons * MICROGONS_PER_ARGON
			);
			assert_eq!(
				DefaultVault::get().securitization_release_schedule[&inherited_maturity]
					.locked_commitments,
				backing
			);
			let position = lock.total_securitization(1);
			assert_eq!(
				position.allocated_securitization,
				before.cosigner_guarantee.guaranteed_microgons +
					purchased_argons * MICROGONS_PER_ARGON
			);
			assert_eq!(
				position.activated_securitization,
				DefaultVault::get().get_activated_securitization()
			);
			assert_eq!(
				MockTreasuryPositionProvider::bitcoin_position(2, 1).activated_securitization,
				position.activated_securitization
			);
			assert_eq!(DefaultVault::get().total_satoshis, SATOSHIS_PER_BITCOIN);
			assert_eq!(
				DefaultVault::get().securitized_satoshis,
				lock.funding_and_securitization().securitized_satoshis + liquid.satoshis
			);
		});
	}
}

#[test]
fn liquid_close_merges_at_the_better_guarantee_rate_without_changing_securitization() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(100_000)));
		set_argons(2, 1_000_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let rate = LocksById::<Test>::get(1)
			.unwrap()
			.cosigner_guarantee
			.basis
			.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|history| {
			history.try_push((12, rate)).unwrap();
			history.try_push((13, 2 * rate)).unwrap();
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			rate,
			None
		));
		assert_ok!(BitcoinFissions::ratchet(RuntimeOrigin::signed(2), 0, 2 * rate, None));
		let before = LocksById::<Test>::get(1).unwrap();
		let returned = FissionByOwnerAndId::<Test>::get(2, 0).unwrap().cosigner_guarantee;
		let paid = before.cosigner_guarantee.guaranteed_microgons + returned.guaranteed_microgons;
		let vault_before = DefaultVault::get();
		// Closing uses the paid positions even if the redemption curve has changed.
		ArgonPriceInUsd::set(Some(FixedU128::from_rational(1, 2)));
		assert_ok!(BitcoinFissions::close(RuntimeOrigin::signed(2), 0));
		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.cosigner_guarantee.guaranteed_microgons, paid);
		assert_eq!(lock.cosigner_guarantee.basis.satoshis, 75_000_000);
		assert_eq!(lock.cosigner_guarantee.basis.microgons_at_target_per_btc, 2 * rate);
		assert_eq!(lock.cosigner_guarantee.basis.tick, 13);
		assert_eq!(lock.security_fees, before.security_fees);
		assert_eq!(lock.fissioned_satoshis, 0);
		assert_eq!(lock.funded_satoshis, SATOSHIS_PER_BITCOIN);
		let vault = DefaultVault::get();
		assert_eq!(vault.securitization_locked, vault_before.securitization_locked);
		assert_eq!(vault.securitized_satoshis, 75_000_000);
		assert_eq!(
			MockTreasuryPositionProvider::bitcoin_position(2, 1).activated_securitization,
			paid
		);
	});
}

#[test]
fn closing_liquid_renews_the_combined_guarantee_until_funding_or_expiry() {
	for fund_remaining in [false, true] {
		set_bitcoin_height(12);
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			BitcoinPriceInUsd::set(Some(FixedU128::from_u32(100_000)));
			ArgonPriceInUsd::set(Some(FixedU128::from_rational(95, 100)));
			set_argons(2, 1_000_000 * MICROGONS_PER_ARGON);
			assert_ok!(BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN,
				CompressedBitcoinPubkey([1; 33]),
				None
			));
			assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN / 2));
			let original = LocksById::<Test>::get(1).unwrap();
			let old_expiry = original.securitization_hold_expiration_bitcoin_height.unwrap();
			let rate = original.cosigner_guarantee.basis.microgons_at_target_per_btc;
			MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|history| {
				history.try_push((12, rate)).unwrap()
			});
			ArgonPriceInUsd::set(Some(FixedU128::one()));
			assert_ok!(BitcoinFissions::create(
				RuntimeOrigin::signed(2),
				0,
				77,
				1,
				SATOSHIS_PER_BITCOIN / 2,
				rate,
				None
			));
			assert_eq!(
				DefaultVault::get().get_activated_securitization(),
				50_000 * MICROGONS_PER_ARGON
			);
			let fees = LocksById::<Test>::get(1).unwrap().security_fees;

			set_bitcoin_height(old_expiry);
			FailReturnSecuritization::set(true);
			BitcoinLocks::on_initialize(2);
			FailReturnSecuritization::set(false);
			assert!(PendingLockExpirations::<Test>::contains_key(1));
			assert_ok!(BitcoinFissions::close(RuntimeOrigin::signed(2), 0));
			let combined = LocksById::<Test>::get(1).unwrap();
			let expiry = combined.securitization_hold_expiration_bitcoin_height.unwrap();
			assert_eq!(expiry, old_expiry + SecuritizationHoldBlocks::get() + 1);
			assert_eq!(
				combined.cosigner_guarantee.guaranteed_microgons,
				97_500 * MICROGONS_PER_ARGON
			);
			assert_eq!(combined.security_fees, fees);
			assert!(
				!SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(old_expiry).contains(&1)
			);
			assert!(SecuritizationHoldExpirationsByBitcoinHeight::<Test>::get(expiry).contains(&1));
			BitcoinLocks::on_initialize(3);
			assert!(!PendingLockExpirations::<Test>::contains_key(1));
			assert_eq!(LocksById::<Test>::get(1).unwrap().encode(), combined.encode());

			if fund_remaining {
				set_bitcoin_height(expiry - 1);
				assert_ok!(BitcoinLocks::utxo_detected(
					1,
					UtxoRef { txid: H256Le([9; 32]), output_index: 0 },
					SATOSHIS_PER_BITCOIN / 2,
					expiry - 1
				));
			}
			set_bitcoin_height(expiry);
			BitcoinLocks::on_initialize(4);
			let lock = LocksById::<Test>::get(1).unwrap();
			let expected = if fund_remaining { 97_500 } else { 50_000 } * MICROGONS_PER_ARGON;
			assert_eq!(lock.cosigner_guarantee.guaranteed_microgons, expected);
			assert_eq!(
				lock.cosigner_guarantee.basis.satoshis,
				combined.cosigner_guarantee.basis.satoshis.min(lock.funded_satoshis)
			);
			assert!(lock.securitization_hold_expiration_bitcoin_height.is_none());
			assert_eq!(DefaultVault::get().securitization_pending_activation, 0);
			assert_eq!(DefaultVault::get().get_activated_securitization(), expected);
			assert_eq!(
				MockTreasuryPositionProvider::bitcoin_position(2, 1).activated_securitization,
				expected
			);
		});
	}
}

#[test]
fn failed_liquid_top_up_rolls_back_the_guarantee_split() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(100_000)));
		set_argons(2, 1_000_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			60_000_000,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let lock = LocksById::<Test>::get(1).unwrap();
		let rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|history| {
			history.try_push((12, rate)).unwrap()
		});
		DefaultVault::mutate(|vault| vault.securitization = vault.securitization_locked);
		let vault = DefaultVault::get();
		assert_noop!(
			BitcoinFissions::create(RuntimeOrigin::signed(2), 0, 77, 1, 70_000_000, rate, None),
			FissionError::<Test>::ResecuritizationFailed
		);
		assert_eq!(LocksById::<Test>::get(1).unwrap().encode(), lock.encode());
		assert_eq!(DefaultVault::get(), vault);
		assert!(!FissionByOwnerAndId::<Test>::contains_key(2, 0));
	});
}

#[test]
fn mixed_rate_liquid_settlement_removes_actual_bitcoin_and_covered_bitcoin() {
	for externally_spent in [false, true] {
		set_bitcoin_height(12);
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			BitcoinPriceInUsd::set(Some(FixedU128::from_u32(100_000)));
			set_argons(2, 1_000_000 * MICROGONS_PER_ARGON);
			assert_ok!(BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				15_000_000,
				CompressedBitcoinPubkey([1; 33]),
				None
			));
			assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
			let rate = 50_000 * MICROGONS_PER_ARGON;
			MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|history| {
				history.try_push((13, rate)).unwrap()
			});
			assert_ok!(BitcoinFissions::create(
				RuntimeOrigin::signed(2),
				0,
				77,
				1,
				50_000_000,
				rate,
				None
			));
			let liquid = FissionByOwnerAndId::<Test>::get(2, 0).unwrap();
			assert_eq!(liquid.satoshis, 50_000_000);
			assert_eq!(liquid.cosigner_guarantee.basis.satoshis, 25_000_000);
			assert_eq!(DefaultVault::get().securitized_satoshis, 25_000_000);
			if !externally_spent {
				let prices = LiquidRepayPrices::new(
					FixedU128::saturating_from_integer(rate),
					FixedU128::one(),
					FixedU128::one(),
				)
				.unwrap();
				// One paid satoshi is below this guarantee's capacity quantum; keep its coverage
				// on the remainder rather than returning positive microgons with zero capacity.
				let budget =
					<BitcoinLocks as BitcoinFissionLockProvider<u64, Balance>>::calculate_redemption_amount(
						1, rate,
						None,
					)
					.unwrap();
				assert_ok!(with_storage_layer(|| {
					BitcoinFissions::repay_liquid(&2, 77, budget, prices, |amount| {
						Balances::burn_from(
							&2,
							amount,
							Preservation::Expendable,
							Precision::Exact,
							Fortitude::Force,
						)
						.map(|_| ())
					})
				}));
				let remaining = FissionByOwnerAndId::<Test>::get(2, 0).unwrap();
				assert_eq!(remaining.cosigner_guarantee, liquid.cosigner_guarantee);
				assert_eq!(remaining.satoshis, 49_999_999);
				assert_eq!(DefaultVault::get().securitized_satoshis, 25_000_000);

				// Actual Bitcoin repaid can exceed the guarantee's whole original capacity.
				let budget =
					<BitcoinLocks as BitcoinFissionLockProvider<u64, Balance>>::calculate_redemption_amount(
						30_000_000, rate,
						None,
					)
					.unwrap();
				assert_ok!(with_storage_layer(|| {
					BitcoinFissions::repay_liquid(&2, 77, budget, prices, |amount| {
						Balances::burn_from(
							&2,
							amount,
							Preservation::Expendable,
							Precision::Exact,
							Fortitude::Force,
						)
						.map(|_| ())
					})
				}));
				let remaining = FissionByOwnerAndId::<Test>::get(2, 0).unwrap();
				assert_eq!(remaining.satoshis, 19_999_999);
				assert_eq!(remaining.liquidity_promised, 9_999_999_500);
				assert_eq!(remaining.cosigner_guarantee.basis.satoshis, 10_000_000);
				assert_eq!(
					remaining.cosigner_guarantee.guaranteed_microgons,
					10_000 * MICROGONS_PER_ARGON
				);
				assert_eq!(LocksById::<Test>::get(1).unwrap().fissioned_satoshis, 19_999_999);
				assert_eq!(DefaultVault::get().securitized_satoshis, 25_000_000);
			}
			if externally_spent {
				assert_ok!(spent(1));
			} else {
				set_bitcoin_height(LocksById::<Test>::get(1).unwrap().vault_claim_height);
				BitcoinLocks::on_initialize(2);
			}
			assert!(!LocksById::<Test>::contains_key(1));
			assert!(!FissionByOwnerAndId::<Test>::contains_key(2, 0));
			let vault = DefaultVault::get();
			assert_eq!(vault.total_satoshis, 0);
			assert_eq!(vault.securitized_satoshis, 0);
			assert_eq!(vault.securitization_pending_activation, 0);
			assert_eq!(vault.securitization_locked, 0);
		});
	}
}

#[test]
fn exhausted_lock_ids_reject_creation_without_changing_storage() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		set_argons(2, 1_000_000 * MICROGONS_PER_ARGON);
		crate::NextBitcoinLockId::<Test>::put(BitcoinLockId::MAX);

		assert_noop!(
			BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN,
				CompressedBitcoinPubkey([1; 33]),
				None,
			),
			Error::<Test>::OverflowError
		);
	});
}

#[test]
fn guarantee_merge_uses_the_better_paid_rate_and_preserves_hold_extensions() {
	let first = argon_primitives::vault::CosignerGuarantee {
		basis: BitcoinSecuritizationBasis {
			satoshis: SATOSHIS_PER_BITCOIN,
			microgons_at_target_per_btc: 100_000 * MICROGONS_PER_ARGON,
			tick: 1,
		},
		guaranteed_microgons: 95_000 * MICROGONS_PER_ARGON,
		fund_hold_extensions: sp_runtime::bounded_btree_map! {
			144 => 40_000 * MICROGONS_PER_ARGON,
			288 => 55_000 * MICROGONS_PER_ARGON,
		},
	};
	let second = argon_primitives::vault::CosignerGuarantee {
		basis: BitcoinSecuritizationBasis {
			satoshis: SATOSHIS_PER_BITCOIN,
			microgons_at_target_per_btc: 90_000 * MICROGONS_PER_ARGON,
			tick: 2,
		},
		guaranteed_microgons: 100_000 * MICROGONS_PER_ARGON,
		fund_hold_extensions: sp_runtime::bounded_btree_map! {
			288 => 60_000 * MICROGONS_PER_ARGON,
			432 => 40_000 * MICROGONS_PER_ARGON,
		},
	};

	// The better paid guarantee can come from the lower Bitcoin price, in either merge order.
	for (mut retained, returned) in [(first.clone(), second.clone()), (second, first)] {
		assert_ok!(BitcoinLocks::merge_guarantees(&mut retained, &returned));
		assert_eq!(retained.guaranteed_microgons, 195_000 * MICROGONS_PER_ARGON);
		assert_eq!(retained.basis.satoshis, 195_000_000);
		assert_eq!(retained.basis.microgons_at_target_per_btc, 100_000 * MICROGONS_PER_ARGON);
		assert_eq!(retained.basis.tick, 1);
		assert_eq!(
			retained.securitization_for_satoshis(SATOSHIS_PER_BITCOIN),
			100_000 * MICROGONS_PER_ARGON
		);
		assert_eq!(retained.fund_hold_extensions[&144], 40_000 * MICROGONS_PER_ARGON);
		assert_eq!(retained.fund_hold_extensions[&288], 115_000 * MICROGONS_PER_ARGON);
		assert_eq!(retained.fund_hold_extensions[&432], 40_000 * MICROGONS_PER_ARGON);
	}
}

#[test]
fn guarantee_merge_preserves_rounding_at_maximum_balance() {
	use argon_primitives::vault::CosignerGuarantee;

	let mut retained = CosignerGuarantee {
		basis: BitcoinSecuritizationBasis {
			satoshis: 50_000_000,
			microgons_at_target_per_btc: u128::MAX,
			tick: 1,
		},
		guaranteed_microgons: u128::MAX / 2,
		fund_hold_extensions: Default::default(),
	};
	let returned = CosignerGuarantee {
		basis: BitcoinSecuritizationBasis {
			microgons_at_target_per_btc: u128::MAX - 1,
			tick: 2,
			..retained.basis
		},
		..retained.clone()
	};

	assert_ok!(BitcoinLocks::merge_guarantees(&mut retained, &returned));

	assert_eq!(retained.basis.satoshis, 100_000_000);
	assert_eq!(retained.basis.microgons_at_target_per_btc, u128::MAX);
	assert_eq!(retained.basis.tick, 1);
	assert_eq!(retained.guaranteed_microgons, u128::MAX - 1);
}

#[test]
fn full_release_compensation_uses_actual_bitcoin_up_to_paid_backing() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(100_000)));
		set_argons(2, 1_000_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			5_000_000,
			DefaultVaultBitcoinPubkey::get().into(),
			None
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(60_000)));
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(2),
			1,
			make_script_pubkey(&[0; 32]),
			SATOSHIS_PER_BITCOIN - 2_000,
			2_000
		));
		let request = LockReleaseRequestsById::<Test>::get(1).unwrap();
		assert_eq!(request.securitization_at_risk, 5_000 * MICROGONS_PER_ARGON);

		let capital = DefaultVault::get().securitization;
		CurrentFrameId::set(request.cosign_due_frame);
		BitcoinLocks::on_initialize(2);
		assert_eq!(DefaultVault::get().securitization, capital - 5_000 * MICROGONS_PER_ARGON);
		assert!(!LocksById::<Test>::contains_key(1));
	});
}

#[test]
fn liquid_creation_coupon_discounts_the_shortfall_and_releases_reserved_space() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		allow_fee_coupon_target_rate();
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			0,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let rate = FEE_COUPON_TARGET_RATE;
		let fee = rate / 10;
		DefaultVault::mutate(|vault| {
			vault.delegate_account_id = Some(9);
			vault.reserved_securitization_space = vault.securitization;
		});
		ChargeFee::set(true);
		set_argons(2, 10);
		let coupon = set_guarantee_fee_coupon(2, 1, SATOSHIS_PER_BITCOIN, fee, rate, 2, 1);
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN,
			rate,
			Some(coupon.clone())
		));

		assert_eq!(Balances::free_balance(2), 10);
		assert_eq!(DefaultVault::get().get_activated_securitization(), rate);
		assert_eq!(
			DefaultVault::get().reserved_securitization_space,
			DefaultVault::get().securitization - rate
		);
		let lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(lock.security_fees, fee);
		assert_eq!(lock.coupon_paid_fees, fee);
		assert_eq!(LastFeeCouponNonceByVaultAndAccount::<Test>::get(1, 2), Some(1));
		assert_noop!(
			BitcoinLocks::set_guarantee(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN,
				Some(LockOptions { microgons_at_target_per_btc: rate, fee_coupon: Some(coupon) })
			),
			Error::<Test>::FeeCouponAlreadyUsed
		);
	});
}

#[test]
fn liquid_ratchet_coupon_preserves_discount_capacity_and_replay_protection() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let rate = FEE_COUPON_TARGET_RATE;
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(31_000)));
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|history| {
			history.try_push((12, rate / 2)).unwrap();
			history.try_push((13, rate)).unwrap();
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN,
			rate / 2,
			None
		));
		DefaultVault::mutate(|vault| {
			vault.securitization = rate;
			vault.securitization_target = rate;
			vault.delegate_account_id = Some(9);
			vault.reserved_securitization_space = rate / 2;
		});
		let fee = rate / 20;
		set_argons(2, fee / 2 + 10);
		ChargeFee::set(true);
		let coupon = set_guarantee_fee_coupon(2, 1, SATOSHIS_PER_BITCOIN, fee / 2, rate / 2, 2, 1);
		let mut invalid = coupon.clone();
		invalid.fee_discount += 1;
		assert_noop!(
			BitcoinFissions::ratchet(RuntimeOrigin::signed(2), 0, rate, Some(invalid)),
			FissionError::<Test>::InvalidFeeCoupon
		);
		assert_eq!(LastFeeCouponNonceByVaultAndAccount::<Test>::get(1, 2), None);
		assert_ok!(BitcoinFissions::ratchet(RuntimeOrigin::signed(2), 0, rate, Some(coupon)));

		assert_eq!(Balances::free_balance(2), 10);
		assert_eq!(DefaultVault::get().reserved_securitization_space, 0);
		assert_eq!(DefaultVault::get().get_activated_securitization(), rate);
		assert_eq!(LocksById::<Test>::get(1).unwrap().coupon_paid_fees, fee / 2);
		assert_eq!(LastFeeCouponNonceByVaultAndAccount::<Test>::get(1, 2), Some(1));
		let liquid = FissionByOwnerAndId::<Test>::get(2, 0).unwrap();
		assert_eq!(liquid.cosigner_guarantee.guaranteed_microgons, rate);
		assert_eq!(liquid.liquidity_promised, rate);
	});
}

#[test]
fn differently_priced_liquids_ratchet_and_close_independently() {
	for reverse in [false, true] {
		set_bitcoin_height(12);
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			BitcoinPriceInUsd::set(Some(FixedU128::from_u32(100_000)));
			set_argons(2, 1_000_000 * MICROGONS_PER_ARGON);
			assert_ok!(BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN,
				CompressedBitcoinPubkey([1; 33]),
				None
			));
			assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
			let rate = 100_000 * MICROGONS_PER_ARGON;
			MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|history| {
				for (tick, quote) in [(12, rate), (13, rate / 2), (14, 2 * rate)] {
					history.try_push((tick, quote)).unwrap();
				}
			});
			assert_ok!(BitcoinFissions::create(
				RuntimeOrigin::signed(2),
				0,
				77,
				1,
				25_000_000,
				rate,
				None
			));
			assert_ok!(BitcoinFissions::create(
				RuntimeOrigin::signed(2),
				1,
				78,
				1,
				25_000_000,
				rate / 2,
				None
			));
			let other = FissionByOwnerAndId::<Test>::get(2, 1).unwrap().encode();
			assert_ok!(BitcoinFissions::ratchet(RuntimeOrigin::signed(2), 0, 2 * rate, None));
			assert_eq!(FissionByOwnerAndId::<Test>::get(2, 1).unwrap().encode(), other);
			let backing = LocksById::<Test>::get(1)
				.unwrap()
				.total_securitization(1)
				.allocated_securitization;
			ArgonPriceInUsd::set(Some(FixedU128::from_rational(1, 2)));
			for id in if reverse { [1, 0] } else { [0, 1] } {
				assert_ok!(BitcoinFissions::close(RuntimeOrigin::signed(2), id));
				let lock = LocksById::<Test>::get(1).unwrap();
				assert_eq!(lock.total_securitization(1).allocated_securitization, backing);
				assert_eq!(
					lock.total_securitization(1).activated_securitization,
					DefaultVault::get().get_activated_securitization()
				);
				let position = lock.total_securitization(1);
				let reported_position = MockTreasuryPositionProvider::bitcoin_position(2, 1);
				assert_eq!(
					reported_position.activated_securitization,
					position.activated_securitization
				);
				assert_eq!(
					reported_position.allocated_securitization,
					position.allocated_securitization
				);
				assert_eq!(DefaultVault::get().total_satoshis, SATOSHIS_PER_BITCOIN);
			}
			assert_eq!(LocksById::<Test>::get(1).unwrap().fissioned_satoshis, 0);
			assert_eq!(DefaultVault::get().securitized_satoshis, 62_500_000);
		});
	}
}

#[test]
fn outside_spend_preserves_the_whole_locks_later_release_holds() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(100_000)));
		set_argons(2, 1_000_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let original = LocksById::<Test>::get(1).unwrap();
		let lock_maturity = argon_primitives::bitcoin::get_rounded_up_bitcoin_day_height(
			original.vault_claim_height,
		);
		let inherited_maturity = lock_maturity + 144;
		let inherited = 60_000 * MICROGONS_PER_ARGON;
		// Valid state after this Lock reuses capital committed beyond its own expiry.
		LocksById::<Test>::mutate(1, |lock| {
			lock.as_mut()
				.unwrap()
				.cosigner_guarantee
				.fund_hold_extensions
				.try_insert(inherited_maturity, inherited)
				.unwrap();
		});
		DefaultVault::mutate(|vault| {
			vault
				.securitization_release_schedule
				.get_mut(&lock_maturity)
				.unwrap()
				.locked_commitments = 40_000 * MICROGONS_PER_ARGON;
			vault.scheduled_release(inherited_maturity).unwrap().locked_commitments = inherited;
		});
		let rate = original.cosigner_guarantee.basis.microgons_at_target_per_btc;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|history| {
			history.try_push((12, rate)).unwrap()
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			rate,
			None
		));
		let before = DefaultVault::get();
		assert_ok!(spent(1));
		let after = DefaultVault::get();
		assert_eq!(before.securitization - after.securitization, 50_000 * MICROGONS_PER_ARGON);
		// The old whole-Lock burn retained later holds before the Lock's own maturity.
		assert_eq!(
			after.securitization_release_schedule[&inherited_maturity].relockable_commitments,
			50_000 * MICROGONS_PER_ARGON
		);
		assert_eq!(
			after
				.securitization_release_schedule
				.get(&lock_maturity)
				.map(|entry| entry.relockable_commitments)
				.unwrap_or_default(),
			0
		);
	});
}

#[test]
fn outside_spend_quotes_a_split_at_its_original_price_before_rounding() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let rate = 100_000 * MICROGONS_PER_ARGON + 1;
		let price = FixedU128::from_rational(rate, MICROGONS_PER_ARGON);
		BitcoinPriceInUsd::set(Some(price));
		ArgonPriceInUsd::set(Some(FixedU128::one()));
		set_argons(2, 1_000_000 * MICROGONS_PER_ARGON);

		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|h| {
			h.try_push((CurrentTick::get(), rate)).unwrap()
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN,
			rate,
			None
		));

		let prices = LiquidRepayPrices::new(
			FixedU128::saturating_from_integer(rate),
			FixedU128::one(),
			FixedU128::one(),
		)
		.unwrap();
		assert!(with_storage_layer(|| {
			BitcoinFissions::reserve_liquid_repayment(
				&2,
				77,
				1,
				30_000 * MICROGONS_PER_ARGON,
				prices,
			)
		})
		.unwrap());
		assert_eq!(FissionByOwnerAndId::<Test>::get(2, 1).unwrap().satoshis, 30_000_000);

		let before = DefaultVault::get().securitization;
		assert_ok!(spent(1));
		assert_eq!(before - DefaultVault::get().securitization, rate);
	});
}

#[test]
fn closing_the_remainder_preserves_reserved_bitcoin_and_pending_mints() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(100_000)));
		ArgonPriceInUsd::set(Some(FixedU128::one()));
		set_argons(2, 1_000_000 * MICROGONS_PER_ARGON);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
		let rate = 100_000 * MICROGONS_PER_ARGON;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|h| {
			h.try_push((CurrentTick::get(), rate)).unwrap()
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			rate,
			None
		));
		let budget = 30_000 * MICROGONS_PER_ARGON;
		let remainder_redemption = 20_000 * MICROGONS_PER_ARGON;
		set_argons(2, budget + remainder_redemption + ExistentialDeposit::get());
		let pending = pallet_mint::PendingBitcoinMintsByIndex::<Test>::iter()
			.collect::<Vec<_>>()
			.encode();
		let prices = LiquidRepayPrices::new(
			FixedU128::saturating_from_integer(rate),
			FixedU128::one(),
			FixedU128::one(),
		)
		.unwrap();
		assert!(with_storage_layer(|| {
			BitcoinFissions::reserve_liquid_repayment(&2, 77, 1, budget, prices)
		})
		.unwrap());

		assert_ok!(BitcoinFissions::close(RuntimeOrigin::signed(2), 0));
		let reserved_sats = 30_000_000;
		assert_eq!(LocksById::<Test>::get(1).unwrap().fissioned_satoshis, reserved_sats);
		assert_noop!(
			BitcoinFissions::create(RuntimeOrigin::signed(2), 2, 78, 1, 80_000_000, rate, None),
			pallet_bitcoin_fissions::Error::<Test>::InsufficientFundedSatoshis
		);

		let issuance = Balances::total_issuance();
		let burned = with_storage_layer(|| {
			<BitcoinFissions as BitcoinFissionsProvider<u64, Balance>>::settle_liquid_repayment(
				&2,
				77,
				1,
				budget,
				prices,
				|amount| {
					Balances::burn_from(
						&2,
						amount,
						Preservation::Expendable,
						Precision::Exact,
						Fortitude::Force,
					)
					.map(|_| ())
				},
			)
		})
		.unwrap();
		assert_eq!(burned, budget);
		assert_eq!(
			pallet_mint::PendingBitcoinMintsByIndex::<Test>::iter()
				.collect::<Vec<_>>()
				.encode(),
			pending
		);
		assert_eq!(LocksById::<Test>::get(1).unwrap().fissioned_satoshis, 0);
		assert_eq!(Balances::free_balance(2), ExistentialDeposit::get());
		assert_eq!(Balances::total_issuance(), issuance - budget);
	});
}

#[test]
fn liquid_recreation_reuses_the_repaid_guarantee_with_no_free_collateral() {
	set_bitcoin_height(12);
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(100_000)));
		ArgonPriceInUsd::set(Some(FixedU128::one()));
		set_argons(2, 1_000_000 * MICROGONS_PER_ARGON);
		ChargeFee::set(true);

		let covered_satoshis = 40_000_000;
		let backing = 40_000 * MICROGONS_PER_ARGON;
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			covered_satoshis,
			CompressedBitcoinPubkey([1; 33]),
			None
		));
		assert_ok!(funding_received(1, covered_satoshis));
		let lock = LocksById::<Test>::get(1).unwrap();
		let rate = lock.cosigner_guarantee.basis.microgons_at_target_per_btc;
		let maturity =
			argon_primitives::bitcoin::get_rounded_up_bitcoin_day_height(lock.vault_claim_height);
		let inherited_maturity = maturity + 144;
		MicrogonsAtTargetPerBtcHistory::<Test>::mutate(|history| {
			history.try_push((12, rate)).unwrap()
		});

		// Model paid backing inherited from a longer-lived commitment in the Vault.
		LocksById::<Test>::mutate(1, |lock| {
			lock.as_mut()
				.unwrap()
				.cosigner_guarantee
				.fund_hold_extensions
				.try_insert(inherited_maturity, backing)
				.unwrap();
		});
		DefaultVault::mutate(|vault| {
			vault.securitization = vault.securitization_locked;
			vault
				.securitization_release_schedule
				.get_mut(&maturity)
				.unwrap()
				.locked_commitments = 0;
			vault.scheduled_release(inherited_maturity).unwrap().locked_commitments = backing;
		});
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			0,
			77,
			1,
			covered_satoshis,
			rate,
			None
		));
		let first = FissionByOwnerAndId::<Test>::get(2, 0).unwrap();
		assert_eq!(first.cosigner_guarantee.fund_hold_extensions[&inherited_maturity], backing);
		assert_ok!(BitcoinLocks::utxo_detected(
			1,
			UtxoRef { txid: H256Le([9; 32]), output_index: 0 },
			SATOSHIS_PER_BITCOIN - covered_satoshis,
			12,
		));

		let issuance = Balances::total_issuance();
		assert_ok!(BitcoinFissions::close(RuntimeOrigin::signed(2), 0));
		assert_eq!(Balances::total_issuance(), issuance - backing);
		assert!(!FissionByOwnerAndId::<Test>::contains_key(2, 0));
		let repaid_lock = LocksById::<Test>::get(1).unwrap();
		assert_eq!(repaid_lock.funded_satoshis, SATOSHIS_PER_BITCOIN);
		assert_eq!(repaid_lock.fissioned_satoshis, 0);
		assert_eq!(repaid_lock.cosigner_guarantee, first.cosigner_guarantee);

		let vault = DefaultVault::get();
		assert_eq!(vault.securitization, vault.securitization_locked);
		assert_eq!(vault.securitized_satoshis, covered_satoshis);
		let position = MockTreasuryPositionProvider::bitcoin_position(2, 1);
		let balance = Balances::free_balance(2);
		let mint_index = pallet_mint::NextPendingBitcoinMintIndex::<Test>::get();
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			1,
			78,
			1,
			covered_satoshis,
			rate,
			None
		));

		let lock = LocksById::<Test>::get(1).unwrap();
		let recreated = FissionByOwnerAndId::<Test>::get(2, 1).unwrap();
		assert_eq!(lock.funded_satoshis, SATOSHIS_PER_BITCOIN);
		assert_eq!(lock.fissioned_satoshis, covered_satoshis);
		assert_eq!(lock.cosigner_guarantee.basis.satoshis, 0);
		assert_eq!(lock.cosigner_guarantee.guaranteed_microgons, 0);
		assert!(lock.cosigner_guarantee.fund_hold_extensions.is_empty());
		assert_eq!(recreated.satoshis, covered_satoshis);
		assert_eq!(recreated.cosigner_guarantee, first.cosigner_guarantee);
		assert_eq!(recreated.liquidity_promised, backing);
		assert_eq!(lock.security_fees, repaid_lock.security_fees);
		assert_eq!(Balances::free_balance(2), balance);
		assert_eq!(DefaultVault::get(), vault);
		assert_eq!(MockTreasuryPositionProvider::bitcoin_position(2, 1), position);

		let mint = pallet_mint::PendingBitcoinMintsByIndex::<Test>::get(mint_index).unwrap();
		assert_eq!((mint.account_id, mint.lock_id, mint.fission_id), (2, 1, 1));
		assert_eq!(mint.remaining_amount, backing);
		assert_eq!(Balances::total_issuance(), issuance - backing);
	});
}

#[test]
fn repayment_window_requires_the_hold_and_release_notice_before_bitcoin_claim() {
	new_test_ext().execute_with(|| {
		set_argons(2, 2_000_000);
		assert_ok!(BitcoinLocks::create_receive_address(
			RuntimeOrigin::signed(2),
			1,
			SATOSHIS_PER_BITCOIN,
			CompressedBitcoinPubkey([1; 33]),
			None,
		));
		let expiry = LocksById::<Test>::get(1).unwrap().vault_claim_height;
		let required_ticks = (30 + LockReleaseCosignDeadlineFrames::get()) * TicksPerFrame::get();
		let boundary = expiry - required_ticks / TicksPerBitcoinBlock::get();

		set_bitcoin_height(boundary - 1);
		assert!(BitcoinLocks::can_repay_before_expiry(1, 30));
		set_bitcoin_height(boundary);
		assert!(!BitcoinLocks::can_repay_before_expiry(1, 30));
		set_bitcoin_height(boundary + 1);
		assert!(!BitcoinLocks::can_repay_before_expiry(1, 30));
		assert!(!BitcoinLocks::can_repay_before_expiry(2, 30));
	});
}

#[test]
fn rollover_cancellation_and_expiry_preserve_completed_repayment() {
	new_test_ext().execute_with(|| {
		#[cfg(feature = "try-runtime")]
		<BitcoinLocks as frame_support::traits::OnGenesis>::on_genesis();
		let private_key = rollover_lock();
		let rate = 62_000 * MICROGONS_PER_ARGON;
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			1,
			1,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			rate,
			None
		));
		let initial_fission = FissionByOwnerAndId::<Test>::get(2, 1).unwrap();
		let initial_balance = Balances::free_balance(2);
		pallet_mint::MintedBitcoinMicrogons::<Test>::set(initial_fission.liquidity_promised);
		let mints: Vec<_> = pallet_mint::PendingBitcoinMintsByIndex::<Test>::iter().collect();
		let vault = DefaultVault::get();
		let height = 24 + LockDurationBlocks::get();
		let (expected_transaction_id, signatures) =
			rollover_signatures(1, height, 1000, private_key);

		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			1000,
			rate,
			1_000_000,
			signatures
		));
		let request = crate::LockRolloverRequestsById::<Test>::get(1).unwrap();
		assert_eq!(request.redemption_amount, 620_000);
		let successor = LocksById::<Test>::get(request.successor_lock_id).unwrap();
		let predecessor = LocksById::<Test>::get(1).unwrap();
		let repaid_fission = FissionByOwnerAndId::<Test>::get(2, 1).unwrap();
		assert_eq!(repaid_fission.satoshis, initial_fission.satoshis - 1000);
		assert_eq!(repaid_fission.liquidity_promised, initial_fission.liquidity_promised - 620_000);
		assert_eq!(repaid_fission.liquid_id, initial_fission.liquid_id);
		assert_eq!(Balances::free_balance(2), initial_balance - 620_000);
		assert_eq!(successor.vault_claim_height, height);
		assert_ne!(successor.utxo_script_pubkey, predecessor.utxo_script_pubkey);
		assert_eq!(successor.funded_satoshis, 0);
		assert_eq!(
			successor
				.total_securitization(request.successor_lock_id)
				.allocated_securitization,
			0
		);
		assert_eq!(DefaultVault::get(), vault);
		#[cfg(feature = "try-runtime")]
		assert_ok!(BitcoinLocks::try_state(1));

		assert_noop!(
			BitcoinLocks::cancel_rollover(RuntimeOrigin::signed(3), 1),
			Error::<Test>::NoPermissions
		);
		assert_ok!(BitcoinLocks::cancel_rollover(RuntimeOrigin::signed(2), 1));
		assert!(!crate::LockRolloverRequestsById::<Test>::contains_key(1));
		assert_noop!(
			BitcoinLocks::cosign_rollover(RuntimeOrigin::signed(1), 1, expected_transaction_id),
			Error::<Test>::LockRolloverNotFound
		);
		assert!(WatchedUtxosById::get().contains_key(&request.successor_lock_id));
		assert_eq!(LocksById::<Test>::get(1).unwrap().encode(), predecessor.encode());
		assert_eq!(FissionByOwnerAndId::<Test>::get(2, 1), Some(repaid_fission));
		assert_eq!(Balances::free_balance(2), initial_balance - 620_000);

		// A new rollover after cancellation is a separate repayment against the remaining debt.
		let (_, signatures) = rollover_signatures(1, height + 1, 1000, private_key);
		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height + 1,
			1000,
			rate,
			1_000_000,
			signatures
		));
		assert_eq!(crate::LockRolloverRequestsById::<Test>::get(1).unwrap().successor_lock_id, 3);
		let predecessor = LocksById::<Test>::get(1).unwrap();
		let repaid_fission = FissionByOwnerAndId::<Test>::get(2, 1).unwrap();
		BitcoinBlockHeightChange::set((24, request.expires_at_bitcoin_height));
		BitcoinLocks::on_initialize(2);
		assert!(!crate::LockRolloverRequestsById::<Test>::contains_key(1));
		assert!(WatchedUtxosById::get().contains_key(&3));
		assert_eq!(LocksById::<Test>::get(1).unwrap().encode(), predecessor.encode());
		assert_eq!(FissionByOwnerAndId::<Test>::get(2, 1), Some(repaid_fission));
		assert_eq!(Balances::free_balance(2), initial_balance - 1_240_000);
		assert_eq!(
			pallet_mint::MintedBitcoinMicrogons::<Test>::get(),
			initial_fission.liquidity_promised - 1_240_000
		);
		assert_eq!(DefaultVault::get(), vault);
		assert_eq!(
			pallet_mint::PendingBitcoinMintsByIndex::<Test>::iter().collect::<Vec<_>>(),
			mints
		);
		#[cfg(feature = "try-runtime")]
		assert_ok!(BitcoinLocks::try_state(2));
	});
}

#[test]
fn rollover_request_binds_owner_signatures_to_every_input_and_exact_output() {
	new_test_ext().execute_with(|| {
		let private_key = rollover_lock();
		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			UtxoRef { txid: H256Le([4; 32]), output_index: 1 },
			20_000_000,
			12
		));
		let height = 24 + LockDurationBlocks::get();
		let (_, signatures) = rollover_signatures(1, height, 1000, private_key);
		assert_noop!(
			BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(3),
				1,
				height,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				signatures.clone()
			),
			Error::<Test>::NoPermissions
		);
		assert_noop!(
			BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1001,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				signatures.clone()
			),
			Error::<Test>::InvalidRolloverSignature
		);
		assert_noop!(
			BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height + 1,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				signatures.clone()
			),
			Error::<Test>::InvalidRolloverSignature
		);
		assert_noop!(
			BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				vec![signatures[0].clone()].try_into().unwrap()
			),
			Error::<Test>::InvalidRolloverSignature
		);
		let reversed = signatures.clone().into_iter().rev().collect::<Vec<_>>().try_into().unwrap();
		assert_noop!(
			BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				reversed
			),
			Error::<Test>::InvalidRolloverSignature
		);
		let (_, wrong_owner) = rollover_signatures(
			1,
			height,
			1000,
			bitcoin::PrivateKey::generate(bitcoin::Network::Regtest),
		);
		assert_noop!(
			BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				wrong_owner
			),
			Error::<Test>::InvalidRolloverSignature
		);
		assert_eq!(crate::NextBitcoinLockId::<Test>::get(), Some(1));
		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			1000,
			62_000 * MICROGONS_PER_ARGON,
			1_000_000,
			signatures
		));
	});
}

#[test]
fn rollover_request_height_window_and_old_claim_deadline_are_enforced() {
	new_test_ext().execute_with(|| {
		let private_key = rollover_lock();
		let height = 24 + LockDurationBlocks::get();
		let (_, signatures) = rollover_signatures(1, height, 1000, private_key);
		for rejected in [height - 7, height + 7, 12 + LockDurationBlocks::get()] {
			assert_noop!(
				BitcoinLocks::request_rollover(
					RuntimeOrigin::signed(2),
					1,
					rejected,
					1000,
					62_000 * MICROGONS_PER_ARGON,
					1_000_000,
					signatures.clone()
				),
				Error::<Test>::InvalidRolloverHeight
			);
		}
		for accepted in [height - 6, height + 6] {
			let (_, signatures) = rollover_signatures(1, accepted, 1000, private_key);
			assert_ok!(BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				accepted,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				signatures
			));
			assert_ok!(BitcoinLocks::cancel_rollover(RuntimeOrigin::signed(2), 1));
		}
		set_bitcoin_height(12 + LockDurationBlocks::get() - 1);
		let height = BitcoinBlockHeightChange::get().1 + LockDurationBlocks::get();
		assert_noop!(
			BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				signatures
			),
			Error::<Test>::BitcoinReleaseInitiationDeadlinePassed
		);
	});
}

#[test]
fn rollover_request_freezes_inputs_and_blocks_conflicting_lock_actions() {
	new_test_ext().execute_with(|| {
		let private_key = rollover_lock();
		let height = 24 + LockDurationBlocks::get();
		let (_, signatures) = rollover_signatures(1, height, 1000, private_key);
		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			1000,
			62_000 * MICROGONS_PER_ARGON,
			1_000_000,
			signatures.clone()
		));
		assert_noop!(
			BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				signatures
			),
			Error::<Test>::LockRolloverPending
		);
		for lock_id in [1, 2] {
			assert_noop!(
				BitcoinLocks::set_guarantee(
					RuntimeOrigin::signed(2),
					lock_id,
					SATOSHIS_PER_BITCOIN,
					None
				),
				Error::<Test>::LockRolloverPending
			);
		}
		let rate = LocksById::<Test>::get(1)
			.unwrap()
			.cosigner_guarantee
			.basis
			.microgons_at_target_per_btc;
		assert_noop!(
			BitcoinFissions::create(RuntimeOrigin::signed(2), 1, 1, 1, 10_000_000, rate, None),
			FissionError::<Test>::LockRolloverPending
		);
		assert_noop!(
			BitcoinLocks::admin_modify_minimum_locked_sats(
				RuntimeOrigin::root(),
				MinimumLockSatoshis::get() + 1
			),
			Error::<Test>::MinimumSatoshisIncreaseBlockedByPendingRollover
		);
		let predecessor = LocksById::<Test>::get(1).unwrap();
		let deposit = UtxoRef { txid: H256Le([8; 32]), output_index: 0 };
		assert_ok!(<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
			1,
			deposit.clone(),
			10_000_000,
			24
		));
		assert_eq!(LocksById::<Test>::get(1).unwrap().encode(), predecessor.encode());
		assert_eq!(OrphanedUtxosByAccount::<Test>::get(2, &deposit).unwrap().satoshis, 10_000_000);
		assert_ok!(BitcoinLocks::cancel_rollover(RuntimeOrigin::signed(2), 1));
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			1,
			1,
			1,
			10_000_000,
			rate,
			None
		));
	});
}

#[test]
fn rollover_request_fixes_the_repayment_before_prices_and_vault_acceptance_change() {
	new_test_ext().execute_with(|| {
		#[cfg(feature = "try-runtime")]
		<BitcoinLocks as frame_support::traits::OnGenesis>::on_genesis();
		let private_key = rollover_lock();
		let rate = LocksById::<Test>::get(1)
			.unwrap()
			.cosigner_guarantee
			.basis
			.microgons_at_target_per_btc;
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			1,
			1,
			1,
			SATOSHIS_PER_BITCOIN,
			rate,
			None
		));
		set_bitcoin_height(200);
		let height = 200 + LockDurationBlocks::get();
		let (expected_transaction_id, signatures) =
			rollover_signatures(1, height, 1000, private_key);
		let initial_fission = FissionByOwnerAndId::<Test>::get(2, 1).unwrap();
		let initial_position = MockTreasuryPositionProvider::bitcoin_position(2, 1);
		pallet_mint::MintedBitcoinMicrogons::<Test>::set(initial_fission.liquidity_promised);
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(31_000)));
		BitcoinLocks::on_finalize(1);
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(62_000)));
		let requested_rate = 31_000 * MICROGONS_PER_ARGON;

		assert_noop!(
			BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				0,
				620_000,
				signatures.clone()
			),
			Error::<Test>::IneligibleMicrogonsAtTargetPerBtcRequested
		);
		assert_noop!(
			BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				requested_rate,
				309_999,
				signatures.clone()
			),
			FissionError::<Test>::RepaymentBudgetExceeded
		);
		set_argons(2, 100);
		assert_noop!(
			BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				requested_rate,
				620_000,
				signatures.clone()
			),
			FissionError::<Test>::InsufficientFunds
		);
		set_argons(2, 1_000_000);
		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			1000,
			requested_rate,
			620_000,
			signatures
		));
		assert_eq!(Balances::free_balance(2), 690_000);
		assert_eq!(
			crate::LockRolloverRequestsById::<Test>::get(1).unwrap().redemption_amount,
			310_000
		);
		let repaid_fission = FissionByOwnerAndId::<Test>::get(2, 1).unwrap();
		assert_eq!(repaid_fission.satoshis, SATOSHIS_PER_BITCOIN - 1000);
		System::assert_has_event(
			Event::BitcoinLockRolloverRequested {
				lock_id: 1,
				successor_lock_id: 2,
				redemption_amount: 310_000,
				expected_transaction_id: expected_transaction_id.clone(),
				expires_at_bitcoin_height: crate::LockRolloverRequestsById::<Test>::get(1)
					.unwrap()
					.expires_at_bitcoin_height,
			}
			.into(),
		);
		assert_noop!(
			BitcoinLocks::cosign_rollover(
				RuntimeOrigin::signed(2),
				1,
				expected_transaction_id.clone()
			),
			Error::<Test>::NoPermissions
		);

		// Neither the BTC quote nor the redemption multiplier at acceptance can change payment.
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(124_000)));
		ArgonPriceInUsd::set(Some(FixedU128::from_rational(1, 2)));
		// A conflicting withdrawal rejects acceptance without undoing the completed repayment.
		let old_maturity = argon_primitives::bitcoin::get_rounded_up_bitcoin_day_height(
			LocksById::<Test>::get(1).unwrap().vault_claim_height,
		);
		DefaultVault::mutate(|vault| {
			vault.request_securitization_exit(vault.securitization, old_maturity)
		})
		.unwrap();
		assert_noop!(
			BitcoinLocks::cosign_rollover(
				RuntimeOrigin::signed(1),
				1,
				expected_transaction_id.clone()
			),
			Error::<Test>::InsufficientVaultFunds
		);
		assert_eq!(Balances::free_balance(2), 690_000);
		assert_eq!(FissionByOwnerAndId::<Test>::get(2, 1), Some(repaid_fission));
		DefaultVault::mutate(|vault| vault.cancel_securitization_exits(vault.securitization));

		assert_ok!(BitcoinLocks::cosign_rollover(
			RuntimeOrigin::signed(1),
			1,
			expected_transaction_id.clone()
		));
		let acceptance = crate::LockRolloverAcceptancesById::<Test>::get(1).unwrap();
		assert_eq!(acceptance.request.redemption_amount, 310_000);
		assert_eq!(Balances::free_balance(2), 690_000);
		let fission = FissionByOwnerAndId::<Test>::get(2, 1).unwrap();
		assert_eq!(fission.satoshis, SATOSHIS_PER_BITCOIN - 1000);
		assert_eq!(fission.liquidity_promised, initial_fission.liquidity_promised - 620_000);
		assert_eq!(fission.liquid_id, initial_fission.liquid_id);
		let maturity = argon_primitives::bitcoin::get_rounded_up_bitcoin_day_height(height);
		assert_eq!(
			fission.cosigner_guarantee.fund_hold_extensions.get(&maturity),
			Some(&fission.cosigner_guarantee.guaranteed_microgons)
		);
		assert_eq!(
			pallet_mint::MintedBitcoinMicrogons::<Test>::get(),
			initial_fission.liquidity_promised - 310_000
		);
		assert_eq!(MockTreasuryPositionProvider::bitcoin_position(2, 1), initial_position);
		assert_eq!(LocksById::<Test>::get(1).unwrap().funded_satoshis, SATOSHIS_PER_BITCOIN);
		assert_ok!(BitcoinLocks::cosign_rollover(
			RuntimeOrigin::signed(1),
			1,
			expected_transaction_id.clone()
		));
		assert_eq!(Balances::free_balance(2), 690_000);
		assert_noop!(
			BitcoinLocks::cancel_rollover(RuntimeOrigin::signed(2), 1),
			Error::<Test>::LockRolloverAlreadyAccepted
		);
		assert_noop!(
			BitcoinLocks::request_release(
				RuntimeOrigin::signed(2),
				1,
				make_script_pubkey(&[8; 32]),
				1000,
				1000
			),
			Error::<Test>::LockRolloverAlreadyAccepted
		);

		let deadline = acceptance.request.expires_at_bitcoin_height;
		BitcoinBlockHeightChange::set((200, deadline));
		BitcoinLocks::on_initialize(2);
		assert_eq!(crate::LockRolloverAcceptancesById::<Test>::get(1), Some(acceptance));
		#[cfg(feature = "try-runtime")]
		assert_ok!(BitcoinLocks::try_state(2));

		// An unrelated output at the successor cannot excuse an outside spend.
		assert_ok!(BitcoinLocks::utxo_detected(
			2,
			UtxoRef { txid: H256Le([9; 32]), output_index: 0 },
			SATOSHIS_PER_BITCOIN - 1000,
			25
		));
		// Wait until the complete Bitcoin scan rules out a matching rollover.
		assert_ok!(spent(1));
		BitcoinLocks::on_initialize(3);
		assert!(!crate::LockRolloverAcceptancesById::<Test>::contains_key(1));
	});
}

#[test]
fn rollover_repayment_preserves_each_fission_cap_and_uses_the_request_curve() {
	new_test_ext().execute_with(|| {
		let private_key = rollover_lock();
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(31_000)));
		BitcoinLocks::on_finalize(1);
		for (id, rate) in [(1, 31_000), (2, 62_000)] {
			assert_ok!(BitcoinFissions::create(
				RuntimeOrigin::signed(2),
				id,
				id,
				1,
				10_000_000,
				rate * MICROGONS_PER_ARGON,
				None
			));
		}
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(124_000)));
		BitcoinLocks::on_finalize(2);
		ArgonPriceInUsd::set(Some(FixedU128::from_rational(95, 100)));
		set_argons(2, 6_000 * MICROGONS_PER_ARGON);
		let initial_liquidity = MockTreasuryPositionProvider::fission_liquidity(2);
		let height = 24 + LockDurationBlocks::get();
		let (_, signatures) = rollover_signatures(1, height, 15_000_000, private_key);

		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			15_000_000,
			124_000 * MICROGONS_PER_ARGON,
			5_890 * MICROGONS_PER_ARGON,
			signatures
		));
		// At R=0.95 the redemption multiplier is 0.95. Each Fission contributes a capped
		// 3,100 ARGN basis, even though the selected BTC rate is higher than both caps.
		assert_eq!(
			crate::LockRolloverRequestsById::<Test>::get(1).unwrap().redemption_amount,
			5_890 * MICROGONS_PER_ARGON
		);
		assert_eq!(Balances::free_balance(2), 110 * MICROGONS_PER_ARGON);
		assert!(!FissionByOwnerAndId::<Test>::contains_key(2, 1));
		let remaining = FissionByOwnerAndId::<Test>::get(2, 2).unwrap();
		assert_eq!(remaining.satoshis, 5_000_000);
		assert_eq!(remaining.liquidity_promised, 3_100 * MICROGONS_PER_ARGON);
		assert_eq!(
			initial_liquidity - MockTreasuryPositionProvider::fission_liquidity(2),
			6_200 * MICROGONS_PER_ARGON
		);
		assert_eq!(LocksById::<Test>::get(1).unwrap().fissioned_satoshis, 5_000_000);
	});
}

#[test]
fn rollover_fee_revisions_reuse_the_successor_and_redeem_only_the_increase() {
	new_test_ext().execute_with(|| {
		#[cfg(feature = "try-runtime")]
		<BitcoinLocks as frame_support::traits::OnGenesis>::on_genesis();
		BitcoinPriceInUsd::set(Some(FixedU128::from_u32(62_000)));
		ArgonPriceInUsd::set(Some(FixedU128::one()));
		UseRealBitcoinUtxoTracker::set(true);
		let private_key = rollover_lock();
		let rate = LocksById::<Test>::get(1)
			.unwrap()
			.cosigner_guarantee
			.basis
			.microgons_at_target_per_btc;
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			1,
			1,
			1,
			SATOSHIS_PER_BITCOIN,
			rate,
			None
		));
		set_argons(2, 5_000_000);
		let height = 24 + LockDurationBlocks::get();
		let (first_id, signatures) = rollover_signatures(1, height, 1000, private_key);
		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			1000,
			62_000 * MICROGONS_PER_ARGON,
			620_000,
			signatures
		));
		assert_ok!(BitcoinLocks::cosign_rollover(RuntimeOrigin::signed(1), 1, first_id.clone()));
		let successor = LocksById::<Test>::get(2).unwrap();

		// The same successor survives fee changes even after the initial height tolerance passes.
		set_bitcoin_height(48);
		let (replacement_id, signatures) = rollover_signatures(1, height, 2000, private_key);
		assert_noop!(
			BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				2000,
				62_000 * MICROGONS_PER_ARGON,
				100,
				signatures.clone()
			),
			FissionError::<Test>::RepaymentBudgetExceeded
		);
		assert_ok!(BitcoinLocks::cosign_rollover(RuntimeOrigin::signed(1), 1, first_id.clone()));
		assert_eq!(Balances::free_balance(2), 4_380_000);
		assert!(!crate::LockRolloverRequestsById::<Test>::contains_key(1));

		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			2000,
			62_000 * MICROGONS_PER_ARGON,
			620_000,
			signatures
		));
		assert_eq!(Balances::free_balance(2), 3_760_000);
		assert_noop!(
			BitcoinLocks::cosign_rollover(RuntimeOrigin::signed(1), 1, H256Le([0; 32])),
			Error::<Test>::RolloverTransactionMismatch
		);
		assert_ok!(BitcoinLocks::cosign_rollover(
			RuntimeOrigin::signed(1),
			1,
			replacement_id.clone()
		));
		assert_eq!(Balances::free_balance(2), 3_760_000);
		assert_eq!(
			FissionByOwnerAndId::<Test>::get(2, 1).unwrap().satoshis,
			SATOSHIS_PER_BITCOIN - 2000
		);
		assert_eq!(
			LocksById::<Test>::get(2).unwrap().utxo_script_pubkey,
			successor.utxo_script_pubkey
		);
		assert_eq!(crate::NextBitcoinLockId::<Test>::get(), Some(2));

		// Cancelling or expiring an unaccepted revision leaves the accepted fee ceiling intact.
		let (_, signatures) = rollover_signatures(1, height, 3000, private_key);
		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			3000,
			62_000 * MICROGONS_PER_ARGON,
			620_000,
			signatures
		));
		assert_ok!(BitcoinLocks::cancel_rollover(RuntimeOrigin::signed(2), 1));
		assert_eq!(Balances::free_balance(2), 3_140_000);
		assert_eq!(
			crate::LockRolloverAcceptancesById::<Test>::get(1)
				.unwrap()
				.repaid_bitcoin_network_fee,
			3000
		);
		let (_, signatures) = rollover_signatures(1, height, 3000, private_key);
		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			3000,
			rate,
			0,
			signatures
		));
		assert_eq!(crate::LockRolloverRequestsById::<Test>::get(1).unwrap().redemption_amount, 0);
		assert_eq!(Balances::free_balance(2), 3_140_000);
		assert_ok!(BitcoinLocks::cancel_rollover(RuntimeOrigin::signed(2), 1));
		let (_, signatures) = rollover_signatures(1, height, 4000, private_key);
		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			4000,
			62_000 * MICROGONS_PER_ARGON,
			1_240_000,
			signatures
		));
		let deadline = crate::LockRolloverRequestsById::<Test>::get(1)
			.unwrap()
			.expires_at_bitcoin_height;
		BitcoinBlockHeightChange::set((48, deadline));
		BitcoinLocks::on_initialize(2);
		assert!(!crate::LockRolloverRequestsById::<Test>::contains_key(1));
		assert_eq!(
			crate::LockRolloverAcceptancesById::<Test>::get(1)
				.unwrap()
				.request
				.expected_transaction_id,
			replacement_id
		);
		assert_eq!(crate::LockRolloverPredecessorBySuccessorId::<Test>::get(2), Some(1));
		assert_eq!(Balances::free_balance(2), 2_520_000);
		// A cheaper signed transaction can confirm; extra repayments remain debt reductions.
		let mut expected_fission = FissionByOwnerAndId::<Test>::get(2, 1).unwrap();
		expected_fission.lock_id = 2;
		let liquidity = MockTreasuryPositionProvider::fission_liquidity(2);
		let mint_queue = pallet_mint::PendingBitcoinMintsByIndex::<Test>::iter()
			.collect::<Vec<_>>()
			.encode();
		let original_ref =
			LocksById::<Test>::get(1).unwrap().funding_utxos.keys().next().unwrap().clone();
		assert_ok!(BitcoinUtxos::utxo_detected(1, original_ref.clone(), SATOSHIS_PER_BITCOIN, 12));
		let rollover = UtxoRef { txid: first_id, output_index: 0 };
		let mut funded = (1..=10)
			.map(|id| BitcoinUtxoFunding {
				lock_id: 2,
				utxo_ref: UtxoRef { txid: H256Le([id; 32]), output_index: 0 },
				satoshis: MinimumLockSatoshis::get(),
				bitcoin_height: 25,
				expected_satoshis: 0,
			})
			.collect::<Vec<_>>();
		funded.push(BitcoinUtxoFunding {
			lock_id: 2,
			utxo_ref: rollover.clone(),
			satoshis: SATOSHIS_PER_BITCOIN - 1000,
			bitcoin_height: 25,
			expected_satoshis: 0,
		});
		pallet_bitcoin_utxos::ConfirmedBitcoinBlockTip::<Test>::put(BitcoinBlock {
			block_height: deadline,
			block_hash: H256Le([9; 32]),
		});
		assert_ok!(BitcoinUtxos::sync(
			RuntimeOrigin::none(),
			BitcoinUtxoSyncV2 {
				funded,
				spent: vec![argon_primitives::inherents::BitcoinUtxoSpendV2 {
					lock_id: 1,
					utxo_ref: Some(original_ref.clone()),
					bitcoin_height: 25,
				}],
				sync_to_block: BitcoinBlock { block_height: deadline, block_hash: H256Le([9; 32]) },
			}
		));
		BitcoinLocks::on_initialize(3);
		assert_eq!(
			FissionByOwnerAndId::<Test>::get(2, 1).unwrap().encode(),
			expected_fission.encode()
		);
		assert!(FissionIdsByLockId::<Test>::get(1).is_empty());
		assert_eq!(FissionIdsByLockId::<Test>::get(2).into_iter().collect::<Vec<_>>(), vec![1]);
		assert_eq!(MockTreasuryPositionProvider::fission_liquidity(2), liquidity);
		assert_eq!(
			pallet_mint::PendingBitcoinMintsByIndex::<Test>::iter()
				.collect::<Vec<_>>()
				.encode(),
			mint_queue
		);
		assert_eq!(LocksById::<Test>::get(2).unwrap().funded_satoshis, SATOSHIS_PER_BITCOIN - 1000);
		assert_eq!(LocksById::<Test>::get(1).unwrap().funded_satoshis, 0);
		let refs = pallet_bitcoin_utxos::UtxoRefsByLockId::<Test>::get(2);
		assert!(refs.contains(&rollover));
		assert_eq!(refs.len(), 1);
		assert!(!pallet_bitcoin_utxos::UtxoRefsByLockId::<Test>::get(1).contains(&original_ref));
		assert_eq!(OrphanedUtxosByAccount::<Test>::iter_prefix(2).count(), 10);
		assert!(!crate::LockRolloverAcceptancesById::<Test>::contains_key(1));
		assert_eq!(Balances::free_balance(2), 2_520_000);
		// Replaying either side cannot charge again or penalize the predecessor.
		assert_ok!(BitcoinUtxos::utxo_detected(2, rollover, SATOSHIS_PER_BITCOIN - 1000, 25));
		assert_ok!(BitcoinUtxos::utxo_spent(1, Some(original_ref), 25));

		// A later backing deposit is registered independently of the orphan records.
		let top_up = UtxoRef { txid: H256Le([20; 32]), output_index: 0 };
		assert_ok!(BitcoinUtxos::utxo_detected(2, top_up.clone(), MinimumLockSatoshis::get(), 26));
		assert!(pallet_bitcoin_utxos::UtxoRefsByLockId::<Test>::get(2).contains(&top_up));
		assert_ok!(BitcoinUtxos::utxo_spent(2, Some(top_up), 27));
		assert!(!LocksById::<Test>::contains_key(2));
		assert!(!FissionByOwnerAndId::<Test>::contains_key(2, 1));

		#[cfg(feature = "try-runtime")]
		assert_ok!(BitcoinLocks::try_state(2));
	});
}

#[test]
fn rollover_only_counts_backing_against_the_utxo_limit() {
	new_test_ext().execute_with(|| {
		UseRealBitcoinUtxoTracker::set(true);
		let private_key = rollover_lock();
		let height = 24 + LockDurationBlocks::get();
		let (txid, signatures) = rollover_signatures(1, height, 1000, private_key);
		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			1000,
			62_000 * MICROGONS_PER_ARGON,
			1_000_000,
			signatures
		));
		assert_ok!(BitcoinLocks::cosign_rollover(RuntimeOrigin::signed(1), 1, txid.clone()));

		let orphan_ref = UtxoRef { txid: H256Le([10; 32]), output_index: 0 };
		let amount = MinimumLockSatoshis::get();
		for id in 1..=11 {
			assert_ok!(BitcoinUtxos::utxo_detected(
				2,
				UtxoRef { txid: H256Le([id; 32]), output_index: 0 },
				amount,
				25
			));
		}
		assert!(pallet_bitcoin_utxos::UtxoRefsByLockId::<Test>::get(2).is_empty());
		assert_eq!(OrphanedUtxosByAccount::<Test>::iter_prefix(2).count(), 11);
		assert_ok!(BitcoinLocks::request_orphaned_utxo_release(
			RuntimeOrigin::signed(2),
			orphan_ref.clone(),
			make_script_pubkey(&[8; 32]),
			1000
		));
		let orphan = OrphanedUtxosByAccount::<Test>::get(2, &orphan_ref).unwrap();

		let backing_ref = UtxoRef { txid, output_index: 0 };
		let backing = SATOSHIS_PER_BITCOIN - 1000;
		assert_ok!(BitcoinUtxos::utxo_detected(2, backing_ref.clone(), backing, 25));
		BitcoinLocks::on_initialize(2);
		assert_eq!(
			pallet_bitcoin_utxos::UtxoRefsByLockId::<Test>::get(2)
				.into_iter()
				.collect::<Vec<_>>(),
			vec![backing_ref.clone()]
		);

		// Replaying the orphan preserves its release and produces no second detection event.
		let event_count = System::event_count();
		assert_ok!(BitcoinUtxos::utxo_detected(2, orphan_ref.clone(), amount, 25));
		assert_eq!(System::event_count(), event_count);
		assert_eq!(LocksById::<Test>::get(2).unwrap().funded_satoshis, backing);
		assert_eq!(OrphanedUtxosByAccount::<Test>::get(2, &orphan_ref), Some(orphan));
		pallet_bitcoin_utxos::ConfirmedBitcoinBlockTip::<Test>::put(BitcoinBlock {
			block_height: 26,
			block_hash: H256Le([26; 32]),
		});
		pallet_bitcoin_utxos::SynchedBitcoinBlock::<Test>::put(BitcoinBlock {
			block_height: 25,
			block_hash: H256Le([25; 32]),
		});
		assert_ok!(BitcoinLocks::cosign_orphaned_utxo_release(
			RuntimeOrigin::signed(1),
			2,
			orphan_ref.clone(),
			BitcoinSignature(BoundedVec::truncate_from(vec![0; 73])),
		));
		// The orphan record is gone, but replaying its block after cosigning is still ignored.
		for height in [25, 26] {
			pallet_bitcoin_utxos::InherentIncluded::<Test>::put(false);
			assert_ok!(BitcoinUtxos::sync(
				RuntimeOrigin::none(),
				BitcoinUtxoSyncV2 {
					funded: vec![BitcoinUtxoFunding {
						lock_id: 2,
						utxo_ref: orphan_ref.clone(),
						satoshis: amount,
						bitcoin_height: 25,
						expected_satoshis: 0,
					}],
					spent: vec![],
					sync_to_block: BitcoinBlock {
						block_height: height,
						block_hash: H256Le([height as u8; 32])
					},
				}
			));
			assert_eq!(LocksById::<Test>::get(2).unwrap().funded_satoshis, backing);
		}
		assert!(pallet_bitcoin_utxos::IgnoredOrphanedUtxos::<Test>::get().is_empty());
		assert!(pallet_bitcoin_utxos::UtxoRefsByLockId::<Test>::get(2).contains(&backing_ref));
		assert_ok!(BitcoinUtxos::utxo_spent(2, Some(backing_ref), 27));
		assert!(!LocksById::<Test>::contains_key(2));
	});
}

#[test]
fn rollover_settlement_retains_confirmed_observations_across_failure_and_expiry() {
	for successor_spent in [false, true] {
		new_test_ext().execute_with(|| {
			UseRealBitcoinUtxoTracker::set(true);
			let private_key = rollover_lock();
			let original = LocksById::<Test>::get(1).unwrap();
			let original_ref = original.funding_utxos.keys().next().unwrap().clone();
			assert_ok!(BitcoinUtxos::utxo_detected(
				1,
				original_ref.clone(),
				SATOSHIS_PER_BITCOIN,
				12
			));
			let height = 24 + LockDurationBlocks::get();
			let (txid, signatures) = rollover_signatures(1, height, 1000, private_key);
			assert_ok!(BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				0,
				signatures
			));
			assert_ok!(BitcoinLocks::cosign_rollover(RuntimeOrigin::signed(1), 1, txid.clone()));
			pallet_bitcoin_utxos::SynchedBitcoinBlock::<Test>::put(BitcoinBlock {
				block_height: 24,
				block_hash: H256Le([4; 32]),
			});
			// Oracle height can advance while the complete Bitcoin scan is still behind.
			BitcoinBlockHeightChange::set((24, original.vault_claim_height + 1));
			BitcoinLocks::on_initialize(2);
			assert!(LocksById::<Test>::contains_key(1));

			FailReturnSecuritization::set(true);
			let rollover = UtxoRef { txid, output_index: 0 };
			assert_ok!(BitcoinUtxos::utxo_detected(
				2,
				rollover.clone(),
				SATOSHIS_PER_BITCOIN - 1000,
				25
			));
			assert_ok!(BitcoinUtxos::utxo_spent(1, Some(original_ref), 25));
			assert_eq!(LocksById::<Test>::get(1).unwrap().funded_satoshis, SATOSHIS_PER_BITCOIN);
			assert_eq!(LocksById::<Test>::get(2).unwrap().funded_satoshis, 0);
			assert!(crate::PendingLockRolloverSettlements::<Test>::contains_key(1));
			pallet_bitcoin_utxos::SynchedBitcoinBlock::<Test>::put(BitcoinBlock {
				block_height: original.vault_claim_height + 1,
				block_hash: H256Le([5; 32]),
			});
			if successor_spent {
				assert_ok!(BitcoinUtxos::utxo_spent(2, Some(rollover), 26));
			}
			BitcoinLocks::on_initialize(3);
			assert!(crate::PendingLockRolloverSettlements::<Test>::contains_key(1));
			assert!(LocksById::<Test>::contains_key(1));

			assert_eq!(DefaultVault::get().total_satoshis, SATOSHIS_PER_BITCOIN);
			FailReturnSecuritization::set(false);
			BitcoinLocks::on_initialize(4);
			assert!(!crate::PendingLockRolloverSettlements::<Test>::contains_key(1));
			assert!(!crate::LockRolloverAcceptancesById::<Test>::contains_key(1));
			if successor_spent {
				assert!(!LocksById::<Test>::contains_key(2));
			} else {
				assert_eq!(
					LocksById::<Test>::get(2).unwrap().funded_satoshis,
					SATOSHIS_PER_BITCOIN - 1000
				);
			}
		});
	}
}

#[test]
fn rollover_acceptance_rejects_an_expired_request_before_cleanup() {
	new_test_ext().execute_with(|| {
		let private_key = rollover_lock();
		let height = 24 + LockDurationBlocks::get();
		let (expected_transaction_id, signatures) =
			rollover_signatures(1, height, 1000, private_key);
		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			1000,
			62_000 * MICROGONS_PER_ARGON,
			0,
			signatures
		));
		let deadline = crate::LockRolloverRequestsById::<Test>::get(1)
			.unwrap()
			.expires_at_bitcoin_height;
		BitcoinBlockHeightChange::set((24, deadline));
		assert_noop!(
			BitcoinLocks::cosign_rollover(
				RuntimeOrigin::signed(1),
				1,
				expected_transaction_id.clone()
			),
			Error::<Test>::LockRolloverExpired
		);
	});
}

#[test]
fn rollover_request_cancellation_and_expiry_preserve_independent_successor_funding() {
	for cancel in [true, false] {
		new_test_ext().execute_with(|| {
			let private_key = rollover_lock();
			let height = 24 + LockDurationBlocks::get();
			let (_, signatures) = rollover_signatures(1, height, 1000, private_key);
			assert_ok!(BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				signatures
			));
			assert_ok!(funding_received(2, 20_000_000));
			let successor = LocksById::<Test>::get(2).unwrap();
			assert_noop!(
				BitcoinFissions::create(
					RuntimeOrigin::signed(2),
					1,
					1,
					2,
					10_000_000,
					62_000 * MICROGONS_PER_ARGON,
					None
				),
				FissionError::<Test>::LockNotFunded
			);
			if cancel {
				assert_ok!(BitcoinLocks::cancel_rollover(RuntimeOrigin::signed(2), 1));
			} else {
				let deadline = crate::LockRolloverRequestsById::<Test>::get(1)
					.unwrap()
					.expires_at_bitcoin_height;
				BitcoinBlockHeightChange::set((24, deadline));
				BitcoinLocks::on_initialize(2);
			}
			assert_eq!(LocksById::<Test>::get(2).unwrap().encode(), successor.encode());
			assert!(WatchedUtxosById::get().contains_key(&2));
			assert!(!crate::LockRolloverPredecessorBySuccessorId::<Test>::contains_key(2));
			assert!(LockIdsByOwnerAccount::<Test>::contains_key(2, 2));
			let (utxo_ref, orphan) = OrphanedUtxosByAccount::<Test>::iter_prefix(2).next().unwrap();
			assert_eq!(orphan.satoshis, 20_000_000);
			assert_ok!(BitcoinLocks::request_orphaned_utxo_release(
				RuntimeOrigin::signed(2),
				utxo_ref,
				make_script_pubkey(&[8; 32]),
				1000
			));
		});
	}
}

#[test]
fn rollover_request_is_cleaned_up_when_predecessor_is_spent() {
	new_test_ext().execute_with(|| {
		UseRealBitcoinUtxoTracker::set(true);
		let private_key = rollover_lock();
		let predecessor = LocksById::<Test>::get(1).unwrap();
		let original_input = predecessor.funding_utxos.keys().next().unwrap().clone();
		assert_ok!(BitcoinUtxos::utxo_detected(
			1,
			original_input.clone(),
			predecessor.funded_satoshis,
			12
		));
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			1,
			1,
			1,
			SATOSHIS_PER_BITCOIN / 2,
			predecessor.cosigner_guarantee.basis.microgons_at_target_per_btc,
			None
		));
		let liability = FissionByOwnerAndId::<Test>::get(2, 1).unwrap().liquidity_promised;
		let vault_before = DefaultVault::get().securitization;
		let height = 24 + LockDurationBlocks::get();
		let (_, signatures) = rollover_signatures(1, height, 1000, private_key);
		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			1000,
			62_000 * MICROGONS_PER_ARGON,
			1_000_000,
			signatures
		));

		assert_ok!(BitcoinUtxos::utxo_spent(1, Some(original_input), 24));
		assert_eq!(vault_before - DefaultVault::get().securitization, liability - 620_000);
		assert!(!FissionByOwnerAndId::<Test>::contains_key(2, 1));
		assert!(!LocksById::<Test>::contains_key(1));
		assert!(!crate::LockRolloverRequestsById::<Test>::contains_key(1));
		assert!(WatchedUtxosById::get().contains_key(&2));
	});
}

#[test]
fn rollover_request_rolls_back_when_successor_expiration_bucket_is_full() {
	new_test_ext().execute_with(|| {
		let private_key = rollover_lock();
		assert_ok!(BitcoinFissions::create(
			RuntimeOrigin::signed(2),
			1,
			1,
			1,
			SATOSHIS_PER_BITCOIN,
			62_000 * MICROGONS_PER_ARGON,
			None
		));
		let height = 24 + LockDurationBlocks::get();
		let (_, signatures) = rollover_signatures(1, height, 1000, private_key);
		LockExpirationsByBitcoinHeight::<Test>::insert(
			height,
			BoundedBTreeSet::<BitcoinLockId, ConstU32<100>>::try_from(
				(1000..1100).collect::<std::collections::BTreeSet<_>>(),
			)
			.unwrap(),
		);
		assert_noop!(
			BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				signatures
			),
			Error::<Test>::ExpirationAtBlockOverflow
		);
		assert_eq!(crate::NextBitcoinLockId::<Test>::get(), Some(1));
		assert!(crate::LockRolloverExpirationsByBitcoinHeight::<Test>::iter().next().is_none());
		assert!(!LocksById::<Test>::contains_key(2));
		assert!(!WatchedUtxosById::get().contains_key(&2));
	});
}

#[test]
fn rollover_request_cleanup_keeps_unconfirmed_deposits_recoverable_through_the_real_tracker() {
	for cancel in [true, false] {
		new_test_ext().execute_with(|| {
			UseRealBitcoinUtxoTracker::set(true);
			let private_key = rollover_lock();
			let height = 24 + LockDurationBlocks::get();
			let (_, signatures) = rollover_signatures(1, height, 1000, private_key);
			assert_ok!(BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				signatures
			));
			if cancel {
				assert_ok!(BitcoinLocks::cancel_rollover(RuntimeOrigin::signed(2), 1));
			} else {
				let deadline = crate::LockRolloverRequestsById::<Test>::get(1)
					.unwrap()
					.expires_at_bitcoin_height;
				BitcoinBlockHeightChange::set((24, deadline));
				BitcoinLocks::on_initialize(2);
			}
			assert!(!crate::LockRolloverRequestsById::<Test>::contains_key(1));
			assert!(BitcoinUtxos::active_utxo_addresses()
				.iter()
				.any(|(_, address)| address.lock_id == 2));
			let deposit = UtxoRef { txid: H256Le([9; 32]), output_index: 0 };
			assert_ok!(BitcoinUtxos::utxo_detected(2, deposit.clone(), 20_000_000, 25));
			let successor = LocksById::<Test>::get(2).unwrap();
			assert_eq!(successor.funding_utxos.get(&deposit), Some(&20_000_000));
			assert_eq!(successor.funded_satoshis, 20_000_000);
			assert_eq!(successor.cosigner_guarantee.guaranteed_microgons, 0);
			assert_ok!(BitcoinLocks::request_release(
				RuntimeOrigin::signed(2),
				2,
				make_script_pubkey(&[8; 32]),
				19_999_000,
				1000
			));
		});
	}
}

#[test]
fn rollover_request_expiry_processes_heights_skipped_by_the_oracle() {
	new_test_ext().execute_with(|| {
		let private_key = rollover_lock();
		let height = 24 + LockDurationBlocks::get();
		let (_, signatures) = rollover_signatures(1, height, 1000, private_key);
		assert_ok!(BitcoinLocks::request_rollover(
			RuntimeOrigin::signed(2),
			1,
			height,
			1000,
			62_000 * MICROGONS_PER_ARGON,
			1_000_000,
			signatures
		));
		let deadline = crate::LockRolloverRequestsById::<Test>::get(1)
			.unwrap()
			.expires_at_bitcoin_height;
		pallet_bitcoin_utxos::OracleOperatorAccount::<Test>::put(1);
		assert_ok!(BitcoinUtxos::set_confirmed_block(
			RuntimeOrigin::signed(1),
			deadline - 1,
			H256Le([1; 32])
		));
		pallet_bitcoin_utxos::SynchedBitcoinBlock::<Test>::put(BitcoinBlock::new(
			deadline - 1,
			H256Le([1; 32]),
		));
		BitcoinUtxos::on_initialize(2);
		BitcoinBlockHeightChange::set(<BitcoinUtxos as Get<(u64, u64)>>::get());
		BitcoinLocks::on_initialize(2);
		assert!(crate::LockRolloverRequestsById::<Test>::contains_key(1));

		assert_ok!(BitcoinUtxos::set_confirmed_block(
			RuntimeOrigin::signed(1),
			deadline + 1,
			H256Le([2; 32])
		));

		BitcoinUtxos::on_initialize(3);
		let produced_heights = <BitcoinUtxos as Get<(u64, u64)>>::get();
		assert_eq!(produced_heights, (deadline + 1, deadline + 1));
		BitcoinBlockHeightChange::set(produced_heights);
		BitcoinLocks::on_initialize(3);
		assert!(crate::LockRolloverRequestsById::<Test>::contains_key(1));
		pallet_bitcoin_utxos::SynchedBitcoinBlock::<Test>::put(BitcoinBlock::new(
			deadline + 1,
			H256Le([2; 32]),
		));
		BitcoinLocks::on_initialize(4);
		assert!(!crate::LockRolloverRequestsById::<Test>::contains_key(1));
		assert!(!crate::LockRolloverPredecessorBySuccessorId::<Test>::contains_key(2));
		assert!(!crate::LockRolloverExpirationsByBitcoinHeight::<Test>::contains_key(deadline));
		assert_ok!(BitcoinLocks::request_release(
			RuntimeOrigin::signed(2),
			1,
			make_script_pubkey(&[8; 32]),
			SATOSHIS_PER_BITCOIN - 1000,
			1000
		));
	});
}

#[test]
fn release_request_cancels_unsigned_rollover() {
	for (lock_id, successor_satoshis) in [(1, 0), (2, 0), (2, 20_000_000)] {
		new_test_ext().execute_with(|| {
			let private_key = rollover_lock();
			let height = 24 + LockDurationBlocks::get();
			let (_, signatures) = rollover_signatures(1, height, 1000, private_key);
			assert_ok!(BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				signatures
			));
			if successor_satoshis > 0 {
				assert_ok!(funding_received(2, successor_satoshis));
			}
			let satoshis = LocksById::<Test>::get(lock_id).unwrap().funded_satoshis;
			if satoshis > 0 {
				assert_noop!(
					BitcoinLocks::request_release(
						RuntimeOrigin::signed(2),
						lock_id,
						make_script_pubkey(&[8; 32]),
						1000,
						satoshis
					),
					Error::<Test>::BitcoinFeeTooHigh
				);
			}

			assert_ok!(BitcoinLocks::request_release(
				RuntimeOrigin::signed(2),
				lock_id,
				make_script_pubkey(&[8; 32]),
				satoshis.saturating_sub(1000),
				1000
			));
			assert!(!crate::LockRolloverRequestsById::<Test>::contains_key(1));
			assert!(!crate::LockRolloverPredecessorBySuccessorId::<Test>::contains_key(2));
			System::assert_has_event(
				Event::<Test>::BitcoinLockRolloverCancelled { lock_id: 1, successor_lock_id: 2 }
					.into(),
			);
			if satoshis > 0 {
				assert!(LockReleaseRequestsById::<Test>::contains_key(lock_id));
			} else {
				assert!(!LocksById::<Test>::contains_key(lock_id));
			}
		});
	}
}

#[test]
fn lock_action_cutoffs_use_financial_frames_on_normal_and_accelerated_networks() {
	// The mock allows five cosign frames: 720 Bitcoin blocks normally, five on dev.
	for (ticks_per_frame, cosign_blocks, repayment_blocks) in [(1440, 720, 5040), (10, 5, 35)] {
		new_test_ext().execute_with(|| {
			TicksPerFrame::set(ticks_per_frame);
			let private_key = rollover_lock();
			let expiry = LocksById::<Test>::get(1).unwrap().vault_claim_height;

			// A 30-frame hold must leave the full cosign window before the claim height.
			set_bitcoin_height(expiry - repayment_blocks - 1);
			assert!(BitcoinLocks::can_repay_before_expiry(1, 30));
			set_bitcoin_height(expiry - repayment_blocks);
			assert!(!BitcoinLocks::can_repay_before_expiry(1, 30));

			// Neither action may start exactly at the cosign cutoff.
			set_bitcoin_height(expiry - cosign_blocks);
			let height = BitcoinBlockHeightChange::get().1 + LockDurationBlocks::get();
			let (_, signatures) = rollover_signatures(1, height, 1000, private_key);
			assert_noop!(
				BitcoinLocks::request_rollover(
					RuntimeOrigin::signed(2),
					1,
					height,
					1000,
					62_000 * MICROGONS_PER_ARGON,
					1_000_000,
					signatures
				),
				Error::<Test>::BitcoinReleaseInitiationDeadlinePassed
			);
			let release_script = make_script_pubkey(&[0; 32]);
			assert_noop!(
				BitcoinLocks::request_release(
					RuntimeOrigin::signed(2),
					1,
					release_script.clone(),
					SATOSHIS_PER_BITCOIN - 1000,
					1000
				),
				Error::<Test>::BitcoinReleaseInitiationDeadlinePassed
			);

			// One Bitcoin block earlier, both requests must still be possible.
			set_bitcoin_height(expiry - cosign_blocks - 1);
			let height = BitcoinBlockHeightChange::get().1 + LockDurationBlocks::get();
			let (expected_transaction_id, signatures) =
				rollover_signatures(1, height, 1000, private_key);
			assert_ok!(BitcoinLocks::request_rollover(
				RuntimeOrigin::signed(2),
				1,
				height,
				1000,
				62_000 * MICROGONS_PER_ARGON,
				1_000_000,
				signatures
			));
			assert_eq!(
				crate::LockRolloverRequestsById::<Test>::get(1).unwrap().expected_transaction_id,
				expected_transaction_id
			);
			assert_ok!(BitcoinLocks::cancel_rollover(RuntimeOrigin::signed(2), 1));
			assert_ok!(BitcoinLocks::request_release(
				RuntimeOrigin::signed(2),
				1,
				release_script,
				SATOSHIS_PER_BITCOIN - 1000,
				1000
			));
			assert_eq!(
				LockReleaseRequestsById::<Test>::get(1).unwrap().cosign_due_frame,
				CurrentFrameId::get() + LockReleaseCosignDeadlineFrames::get()
			);
		});
	}
}

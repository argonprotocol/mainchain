use super::*;
use frame_support::traits::Hooks;
use pallet_prelude::{
	argon_primitives::{
		bitcoin::BitcoinLockId, BitcoinFissionMinting, MiningFrameTransitionProvider,
	},
	benchmarking::{
		set_benchmark_account_commitment_eligibility, set_benchmark_block_reward_accounts_count,
		set_benchmark_mining_clock, set_benchmark_price_provider_state, BenchmarkMiningClock,
		BenchmarkPriceProviderState,
	},
};
use polkadot_sdk::{frame_benchmarking::v2::*, sp_runtime::FixedU128};

#[cfg(test)]
use crate::mock::{set_cpi, IsNewFrameStart, MinerRewardsAccounts};

const MAX_PENDING_MINT_PAYOUT_WINDOW_BENCH: u32 = 1_000;

#[benchmarks(
	where
		T::AccountId: codec::Decode,
)]
mod benchmarks {
	use super::*;

	#[benchmark]
	fn on_finalize() {
		set_benchmark_mining_clock(BenchmarkMiningClock {
			current_frame_id: 12,
			current_tick: 20,
			did_start_new_frame: true,
		});
		set_benchmark_block_reward_accounts_count(T::MaxPossibleMiners::get());
		set_benchmark_price_provider_state(BenchmarkPriceProviderState {
			argon_price_in_usd: Some(FixedU128::from_u32(2)),
			argon_target_price_in_usd: Some(FixedU128::one()),
			circulation: 1_000_000_000,
			..Default::default()
		});
		for cohort in 1..=T::MaxMintHistoryToMaintain::get() {
			MiningMintPerCohort::<T>::mutate(|history| {
				history.try_insert(u64::from(cohort), 1u128.into()).unwrap();
			});
		}
		#[cfg(test)]
		{
			IsNewFrameStart::set(Some(12));
			set_cpi(-0.5);
			MinerRewardsAccounts::set(vec![(1, 1)]);
		}
		#[block]
		{
			Pallet::<T>::on_finalize(1u32.into());
		}
		assert!(!BlockMintAction::<T>::get().1.argon_minted.is_zero());
	}

	#[benchmark]
	fn on_initialize_minting(
		u: Linear<0, MAX_PENDING_MINT_PAYOUT_WINDOW_BENCH>,
	) -> Result<(), BenchmarkError> {
		set_benchmark_account_commitment_eligibility(true);
		let utxo_count = u;
		let pending_mints_per_lock = T::MaxPendingMintsPerUtxo::get();
		let later_mints_per_lock = pending_mints_per_lock.saturating_sub(1);
		let window_end = MintIndex::from(T::MaxPendingMintPayoutWindowSize::get());
		let payout_cursor_index = window_end - MintIndex::from(utxo_count);
		let queued_amount = T::Balance::from(1u128);
		let max_amount_per_frame = Pallet::<T>::get_bitcoin_mint_payout_cap(queued_amount);
		let initial_balance = T::Currency::minimum_balance().saturating_add(queued_amount);
		let funding_account = account("mint-window", 0, 0);
		T::Currency::mint_into(&funding_account, initial_balance)?;

		// A previously paid partial mint keeps the cohort's start pinned. Resume its tail so
		// exactly u entries are visited even when later entitlements fill each Lock's index.
		if payout_cursor_index > 0 {
			let lock_id = BitcoinLockId::from(utxo_count) + 1;
			PendingBitcoinMintsByIndex::<T>::insert(
				0,
				PendingBitcoinMint::<T> {
					fission_id: 0,
					lock_id,
					account_id: funding_account,
					remaining_amount: 2u128.into(),
					max_amount_per_frame,
				},
			);
			PendingMintIndicesByLockId::<T>::insert(
				lock_id,
				BoundedVec::<MintIndex, T::MaxPendingMintsPerUtxo>::try_from(vec![0]).unwrap(),
			);
		}

		for i in 0..utxo_count {
			let lock_id = BitcoinLockId::from(i) + 1;
			let account_id = account("mint-queue", i, 0);
			T::Currency::mint_into(&account_id, initial_balance)?;
			let later_mint_start =
				window_end + MintIndex::from(i) * MintIndex::from(later_mints_per_lock);
			let mut pending_indices = BoundedVec::<MintIndex, T::MaxPendingMintsPerUtxo>::default();
			for mint_number in 0..pending_mints_per_lock {
				let pending_index = if mint_number == 0 {
					payout_cursor_index + MintIndex::from(i)
				} else {
					later_mint_start + MintIndex::from(mint_number - 1)
				};
				PendingBitcoinMintsByIndex::<T>::insert(
					pending_index,
					PendingBitcoinMint::<T> {
						fission_id: mint_number.into(),
						lock_id,
						account_id: account_id.clone(),
						remaining_amount: queued_amount,
						max_amount_per_frame,
					},
				);
				pending_indices.try_push(pending_index).unwrap();
			}
			PendingMintIndicesByLockId::<T>::insert(lock_id, pending_indices);
		}
		let next_mint_index =
			window_end + MintIndex::from(utxo_count) * MintIndex::from(later_mints_per_lock);
		NextPendingBitcoinMintIndex::<T>::put(next_mint_index);
		MintedBitcoinMicrogons::<T>::put(T::Balance::from(0u128));

		set_benchmark_mining_clock(BenchmarkMiningClock {
			current_frame_id: 2,
			current_tick: 20,
			did_start_new_frame: true,
		});
		set_benchmark_price_provider_state(BenchmarkPriceProviderState {
			btc_price_in_usd: Some(FixedU128::from_rational(6_200_000u128, 100u128)),
			argon_price_in_usd: Some(FixedU128::from_rational(9u128, 10u128)),
			argonot_price_in_usd: Some(FixedU128::one()),
			argon_target_price_in_usd: Some(FixedU128::one()),
			circulation: 200_000,
		});
		#[cfg(test)]
		set_cpi(0.1);
		frame_system::Pallet::<T>::set_block_number(1u32.into());
		PendingMintQueueState::<T>::put(MintQueueCursor {
			payout_start_index: 0,
			payout_cursor_index,
			payout_cursor_frame_id: Some(T::MiningFrameProvider::get_current_frame_id()),
		});
		BitcoinMintPayoutProgress::<T>::put(MintPayoutProgress {
			attempts_in_frame: T::MaxPendingMintPayoutWindowSize::get().saturating_sub(utxo_count),
			scan_end_index: next_mint_index,
		});

		#[block]
		{
			Pallet::<T>::on_initialize(1u32.into());
		}

		let queue_cursor = PendingMintQueueState::<T>::get();
		assert_eq!(NextPendingBitcoinMintIndex::<T>::get(), next_mint_index);
		assert_eq!(queue_cursor.payout_cursor_index, window_end);
		if payout_cursor_index > 0 {
			assert_eq!(queue_cursor.payout_start_index, 0);
		} else {
			assert_eq!(queue_cursor.payout_start_index, window_end);
		}
		for i in 0..utxo_count {
			assert!(PendingBitcoinMintsByIndex::<T>::get(payout_cursor_index + MintIndex::from(i))
				.is_none());
			let pending_indices = PendingMintIndicesByLockId::<T>::get(BitcoinLockId::from(i) + 1);
			assert_eq!(pending_indices.len(), later_mints_per_lock as usize);
			assert!(pending_indices.iter().all(|index| *index >= window_end));
		}
		assert_eq!(MintedBitcoinMicrogons::<T>::get(), T::Balance::from(utxo_count as u128));

		Ok(())
	}

	#[benchmark]
	fn on_initialize_scanning(u: Linear<0, MAX_PENDING_MINT_PAYOUT_WINDOW_BENCH>) {
		set_benchmark_account_commitment_eligibility(false);
		let amount = T::Balance::from(100u128);
		let funding_account: T::AccountId = account("mint-scans-funding", 0, 0);
		T::Currency::mint_into(
			&funding_account,
			T::Currency::minimum_balance().saturating_add(amount),
		)
		.unwrap();
		for index in 0..u {
			PendingMintIndicesByLockId::<T>::insert(
				u64::from(index),
				BoundedVec::<MintIndex, T::MaxPendingMintsPerUtxo>::try_from(vec![
					MintIndex::from(index),
				])
				.unwrap(),
			);
			PendingBitcoinMintsByIndex::<T>::insert(
				MintIndex::from(index),
				PendingBitcoinMint::<T> {
					account_id: account("ineligible-mint", index, 0),
					fission_id: u64::from(index),
					lock_id: u64::from(index),
					remaining_amount: amount,
					max_amount_per_frame: Pallet::<T>::get_bitcoin_mint_payout_cap(amount),
				},
			);
		}
		NextPendingBitcoinMintIndex::<T>::put(MintIndex::from(u));
		set_benchmark_mining_clock(BenchmarkMiningClock {
			current_frame_id: 2,
			current_tick: 20,
			did_start_new_frame: false,
		});
		set_benchmark_price_provider_state(BenchmarkPriceProviderState {
			argon_price_in_usd: Some(FixedU128::from_rational(9u128, 10u128)),
			argon_target_price_in_usd: Some(FixedU128::one()),
			..Default::default()
		});
		#[cfg(test)]
		set_cpi(0.1);

		#[block]
		{
			Pallet::<T>::on_initialize(1u32.into());
		}
		assert_eq!(PendingMintQueueState::<T>::get().payout_cursor_index, MintIndex::from(u));
		assert!(MintedBitcoinMicrogons::<T>::get().is_zero());
	}

	#[benchmark]
	fn provider_mint_requested() -> Result<(), BenchmarkError> {
		let lock_id = 1u64;
		let account_id: T::AccountId = account("mint-provider-lock", 0, 0);
		let amount = T::Balance::from(100u128);
		let existing_pending = T::MaxPendingMintsPerUtxo::get().saturating_sub(1);

		for i in 0..existing_pending {
			PendingBitcoinMintsByIndex::<T>::insert(
				i as MintIndex,
				PendingBitcoinMint::<T> {
					fission_id: 0,
					lock_id,
					account_id: account_id.clone(),
					remaining_amount: amount,
					max_amount_per_frame: Pallet::<T>::get_bitcoin_mint_payout_cap(amount),
				},
			);
			PendingMintIndicesByLockId::<T>::try_mutate(lock_id, |pending_indices| {
				pending_indices
					.try_push(i as MintIndex)
					.map_err(|_| BenchmarkError::Stop("pending mint lookup capacity exceeded"))
			})?;
		}
		NextPendingBitcoinMintIndex::<T>::put(existing_pending as MintIndex);

		#[block]
		{
			<Pallet<T> as BitcoinFissionMinting<T::AccountId, T::Balance>>::request_mint(
				&account_id,
				0,
				lock_id,
				amount,
			)?;
		}

		let pending_indices = PendingMintIndicesByLockId::<T>::get(lock_id);
		assert_eq!(pending_indices.len(), existing_pending.saturating_add(1) as usize);
		assert!(PendingBitcoinMintsByIndex::<T>::contains_key(existing_pending as MintIndex));

		Ok(())
	}

	#[benchmark]
	fn provider_mint_repaid() -> Result<(), BenchmarkError> {
		let amount = T::Balance::from(100u128);
		MintedBitcoinMicrogons::<T>::put(amount);

		#[block]
		{
			<Pallet<T> as BitcoinFissionMinting<T::AccountId, T::Balance>>::record_mint_repayment(
				amount,
			);
		}

		assert_eq!(MintedBitcoinMicrogons::<T>::get(), T::Balance::zero());

		Ok(())
	}

	impl_benchmark_test_suite!(Pallet, crate::mock::new_test_ext(), crate::mock::Test);
}

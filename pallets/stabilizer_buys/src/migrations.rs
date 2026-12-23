use super::*;
use argon_primitives::BitcoinFissionsProviderWeightInfo;
use frame_support::{
	migrations::VersionedMigration, storage::with_storage_layer, traits::UncheckedOnRuntimeUpgrade,
};

/// Reserve Bitcoin against existing purchase quotes without changing payout state.
pub type ReservePendingLiquidRepayments<T> =
	VersionedMigration<2, 3, ReservePending<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

pub struct ReservePending<T>(PhantomData<T>);

impl<T: Config> UncheckedOnRuntimeUpgrade for ReservePending<T> {
	fn on_runtime_upgrade() -> Weight {
		let pending = Self::pending_purchases();
		let mut weight = T::DbWeight::get().reads(pending.len() as u64 + 1);
		for (account, nonce, repay) in pending {
			weight.saturating_accrue(T::DbWeight::get().reads(1));
			// A Liquid must have either reservations for every pending buy or none.
			if PendingLiquidRepayCountByAccountAndLiquid::<T>::get(&account, repay.liquid_id) != 1 {
				continue;
			}
			let Some(prices) = Pallet::<T>::repayment_prices(&repay) else {
				continue;
			};

			weight.saturating_accrue(<T::FissionsProvider as BitcoinFissionsProvider<
				T::AccountId,
				Balance,
			>>::Weights::reserve_liquid_repayment());
			// Keep this purchase on legacy settlement if the split fails after a write.
			if let Err(error) = with_storage_layer(|| {
				T::FissionsProvider::reserve_existing_liquid_repayment(
					&account,
					repay.liquid_id,
					nonce,
					repay.microgons,
					prices,
				)
			}) {
				log::warn!(target: "runtime::stabilizer-buys", "Could not reserve a pending paydown: {error:?}");
			}
		}
		weight
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, sp_runtime::TryRuntimeError> {
		let reason = HoldReason::PurchasePrincipal.into();
		let state: Vec<_> = Self::pending_purchases()
			.into_iter()
			.map(|(account, nonce, repay)| {
				let held = T::Currency::balance_on_hold(&reason, &account);
				let next_payout = NextSettlementFrameByAccount::<T>::get(&account);
				let payout_queued = next_payout.is_some_and(|frame| {
					PayoutQueue::<T>::contains_key(AscendingRankKey::new(frame, account.clone()))
				});
				let pending_count =
					PendingLiquidRepayCountByAccountAndLiquid::<T>::get(&account, repay.liquid_id);
				let pending_windows =
					PendingPriceWindowCountByTick::<T>::get(repay.purchase_tick.to_ordered());
				(
					account,
					nonce,
					repay,
					held,
					next_payout,
					payout_queued,
					pending_count,
					pending_windows,
				)
			})
			.collect();
		Ok(state.encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), sp_runtime::TryRuntimeError> {
		ensure!(
			state == Self::pre_upgrade()?,
			"Paydown reservation changed the existing purchase, principal hold or payout state"
		);
		Ok(())
	}
}

impl<T: Config> ReservePending<T> {
	fn pending_purchases() -> Vec<(T::AccountId, u64, LiquidRepay)> {
		// Bound upgrade work by the existing per-block account payout limit. Unvisited
		// purchases retain legacy settlement.
		LiquidRepaysByAccountAndGatewayNonce::<T>::iter()
			.take(T::MaxPayoutsPerBlock::get() as usize)
			.map(|(account, nonce, repay)| (account, u64::from_ordered(&nonce), repay))
			.collect()
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::mock::{
		new_test_ext, purchase, record_purchase, MigratedRepaymentNonces, StabilizerBuys, Test,
	};
	use frame_support::traits::{GetStorageVersion, OnRuntimeUpgrade};

	#[test]
	fn pending_paydown_migration_only_runs_once_and_respects_the_scan_limit() {
		new_test_ext().execute_with(|| {
			type Migration = ReservePendingLiquidRepayments<Test>;
			StorageVersion::new(2).put::<StabilizerBuys>();
			let mut buy = purchase();
			// The first two nonces fit the scan. Only the second has its Liquid to itself.
			for (nonce, liquid_id) in [(1, 42), (2, 43), (3, 42), (4, 44)] {
				buy.gateway_activity_nonce = nonce;
				buy.repay_liquid_id = Some(liquid_id);
				assert_ok!(record_purchase(&1, &buy));
			}

			#[cfg(feature = "try-runtime")]
			let snapshot = Migration::pre_upgrade().unwrap();
			Migration::on_runtime_upgrade();
			#[cfg(feature = "try-runtime")]
			assert_ok!(Migration::post_upgrade(snapshot));

			assert_eq!(StabilizerBuys::on_chain_storage_version(), StorageVersion::new(3));
			assert_eq!(MigratedRepaymentNonces::get(), vec![2]);
			Migration::on_runtime_upgrade();
			assert_eq!(MigratedRepaymentNonces::get(), vec![2]);
		});
	}
}

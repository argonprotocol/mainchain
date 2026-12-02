#[cfg(feature = "try-runtime")]
use crate::pallet::STORAGE_VERSION;
use crate::{
	weights::{MiningAccountsWeights, MiningFrameWeights, MiningPriceWeights},
	Config, EarningPositions, Pallet, Position, PositionsByAccount,
};
use alloc::collections::BTreeMap;
use argon_primitives::{
	treasury::{PositionQuantities, UpstreamPosition},
	BlockRewardAccountsProvider, BlockRewardAccountsProviderWeightInfo,
	MiningFrameTransitionProvider, MiningFrameTransitionProviderWeightInfo, PriceProvider,
	PriceProviderWeightInfo,
};
#[cfg(any(test, feature = "try-runtime"))]
use frame_support::storage::unhashed;
use frame_support::{migrations::VersionedMigration, traits::UncheckedOnRuntimeUpgrade};
use pallet_prelude::*;
#[cfg(feature = "try-runtime")]
use sp_runtime::TryRuntimeError;

/// Positions in runtime 162, before mining block rewards gained a frame boundary.
#[derive(Encode, Decode, Default)]
pub(crate) struct PositionV3<Balance: Codec + MaxEncodedLen> {
	#[codec(compact)]
	pub bond_principal: Balance,
	pub quantities: PositionQuantities<Balance>,
	pub upstream: Option<UpstreamPosition<Balance>>,
	pub collect_accrued: crate::CollectAmounts<Balance>,
	pub collected: crate::CollectAmounts<Balance>,
	pub earning_positions: EarningPositions,
	#[codec(compact)]
	pub mining_seats: u32,
	#[codec(compact)]
	pub mining_mint_checkpoint: Balance,
}

pub type PendingMiningRewardsMigration<T> = VersionedMigration<
	3,
	4,
	InitializePendingMiningRewards<T>,
	Pallet<T>,
	<T as frame_system::Config>::DbWeight,
>;

/// Preserve rewards and establish their opening ARGNOT valuation from an available price.
/// V3 has no earning-frame attribution. New rewards use their own completed-frame averages.
pub struct InitializePendingMiningRewards<T>(PhantomData<T>);

impl<T: Config> UncheckedOnRuntimeUpgrade for InitializePendingMiningRewards<T> {
	fn on_runtime_upgrade() -> Weight {
		let price = opening_price::<T>();
		let bids = active_bid_costs::<T>();
		let mut accounts = 0u64;
		PositionsByAccount::<T>::translate::<PositionV3<T::Balance>, _>(|account, previous| {
			accounts.saturating_accrue(1);
			let value = opening_value::<T>(&previous, price);
			Some(Position {
				bond_principal: previous.bond_principal,
				quantities: previous.quantities,
				upstream: previous.upstream,
				collect_accrued: previous.collect_accrued,
				collected: previous.collected,
				earning_positions: previous.earning_positions,
				mining_seats: previous.mining_seats,
				mining_mint_checkpoint: previous.mining_mint_checkpoint,
				pending_mining_rewards: None,
				mining_cost_basis_microgons: bids.get(&account).copied().unwrap_or_default(),
				mining_micronot_value_in_microgons: value,
			})
		});
		T::DbWeight::get()
			.reads_writes(accounts, accounts)
			.saturating_add(MiningAccountsWeights::<T>::get_active_mining_bids())
			.saturating_add(MiningFrameWeights::<T>::get_current_frame_id())
			.saturating_add(MiningPriceWeights::<T>::get_average_microgons_per_argonot())
			// Bound both the direct quote fallback and the retained floor fallback.
			.saturating_add(
				MiningPriceWeights::<T>::get_lowest_microgons_per_argonot().saturating_mul(2),
			)
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, TryRuntimeError> {
		let price = opening_price::<T>();
		let bids = active_bid_costs::<T>();
		for account in bids.keys() {
			ensure!(
				PositionsByAccount::<T>::contains_key(account),
				"An active mining account has no V3 position"
			);
		}
		let mut positions = Vec::new();
		for account in PositionsByAccount::<T>::iter_keys() {
			let previous = unhashed::get::<PositionV3<T::Balance>>(
				&PositionsByAccount::<T>::hashed_key_for(&account),
			)
			.ok_or("Cannot decode a released V3 position")?;
			let value = opening_value::<T>(&previous, price)
				.ok_or("Historical ARGNOT earnings have no usable opening valuation")?;
			let cost = bids.get(&account).copied().unwrap_or_default();
			positions.push((account, previous.encode(), cost, value));
		}
		Ok(positions.encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), TryRuntimeError> {
		let positions =
			Vec::<(T::AccountId, Vec<u8>, T::Balance, T::Balance)>::decode(&mut &state[..])
				.map_err(|_| "Cannot decode mining upgrade snapshot")?;
		ensure!(
			StorageVersion::get::<Pallet<T>>() == STORAGE_VERSION,
			"Mining migration version wrapper did not complete"
		);
		ensure!(
			PositionsByAccount::<T>::iter_keys().count() == positions.len(),
			"Mining migration changed the account set"
		);
		for (account, previous, cost, value) in positions {
			let position = PositionsByAccount::<T>::get(&account)
				.ok_or("Migrated mining position is missing")?;
			ensure!(
				position.encode().starts_with(&previous),
				"Mining migration changed preserved V3 data"
			);
			ensure!(
				(
					position.pending_mining_rewards,
					position.mining_cost_basis_microgons,
					position.mining_micronot_value_in_microgons
				) == (None, cost, Some(value)),
				"Mining migration initialized incorrect fields"
			);
		}
		Ok(())
	}
}

fn opening_price<T: Config>() -> Option<T::Balance> {
	let completed_frame =
		T::MiningFrameTransitionProvider::get_current_frame_id().saturating_sub(1);
	T::PriceProvider::get_average_microgons_per_argonot(completed_frame)
		.or_else(T::PriceProvider::get_microgons_per_argonot)
		.or_else(|| T::PriceProvider::get_lowest_microgons_per_argonot(u64::MAX))
}

fn opening_value<T: Config>(
	previous: &PositionV3<T::Balance>,
	price: Option<T::Balance>,
) -> Option<T::Balance> {
	let micronots = previous
		.collect_accrued
		.mining_micronots
		.checked_add(&previous.collected.mining_micronots)?;
	if micronots.is_zero() {
		return Some(T::Balance::zero())
	}
	Pallet::<T>::micronot_value(micronots, price?)
}

fn active_bid_costs<T: Config>() -> BTreeMap<T::AccountId, T::Balance> {
	let mut bids = BTreeMap::<T::AccountId, T::Balance>::new();
	for (account, bid) in T::BlockRewardAccountsProvider::get_active_mining_bids() {
		let total = bids.entry(account).or_default();
		total.saturating_accrue(bid.into());
	}
	bids
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{mock::*, *};
	use frame_support::{assert_ok, traits::OnRuntimeUpgrade};

	#[test]
	fn v3_upgrade_preserves_accrued_rewards_and_gates_only_new_mining_rewards() {
		new_test_ext().execute_with(|| {
			FrameArgonotPrices::mutate(|prices| {
				prices.insert(0, 2_000_000);
			});
			CurrentArgonotPrice::set(Some(99_000_000));
			ActiveMiningBids::set(vec![(9, 111), (9, 222)]);
			assert_ok!(TreasuryPositions::fund(CollectSource::MiningEarnings, 30));
			assert_ok!(TreasuryPositions::fund(CollectSource::MiningArgonots, 30));
			assert_ok!(<Ownership as Mutate<u64>>::transfer(
				&TreasuryPositions::account_id(),
				&9,
				20,
				Preservation::Preserve
			));
			CollectTotals::<Test>::mutate(|totals| totals.collected.mining_micronots = 20);
			assert_ok!(TreasuryPositions::fund(CollectSource::MiningMints, 14));
			MiningMintIndex::<Test>::put(MiningMintIndexState {
				microgons_per_seat: 7,
				last_processed_frame: Some(0),
			});
			let previous = PositionV3 {
				bond_principal: 300u128,
				collect_accrued: CollectAmounts {
					mining_earnings: 30,
					mining_micronots: 10,
					mining_mints: 14,
					..Default::default()
				},
				mining_seats: 2,
				collected: CollectAmounts { mining_micronots: 20, ..Default::default() },
				mining_mint_checkpoint: 7,
				..Default::default()
			};
			unhashed::put(&PositionsByAccount::<Test>::hashed_key_for(9), &previous);
			System::inc_providers(&9);
			let providers = System::providers(&9);
			let issuance = (Balances::total_issuance(), Ownership::total_issuance());
			let funding = CollectTotals::<Test>::get();
			StorageVersion::new(3).put::<TreasuryPositions>();

			#[cfg(feature = "try-runtime")]
			assert_ok!(PendingMiningRewardsMigration::<Test>::try_on_runtime_upgrade(true));
			#[cfg(not(feature = "try-runtime"))]
			PendingMiningRewardsMigration::<Test>::on_runtime_upgrade();
			assert_eq!(StorageVersion::get::<TreasuryPositions>(), StorageVersion::new(4));
			assert_eq!(Balances::total_issuance(), issuance.0);
			assert_eq!(Ownership::total_issuance(), issuance.1);
			assert_eq!(CollectTotals::<Test>::get(), funding);
			assert_eq!(System::providers(&9), providers);
			assert_eq!(TreasuryPositions::mining_cost_basis(&9), 333);
			assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), Some(60));
			FrameArgonotPrices::mutate(|prices| {
				prices.insert(0, 50_000_000);
			});

			assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 7));
			PendingMiningRewardsMigration::<Test>::on_runtime_upgrade();
			assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
			assert_eq!(Balances::balance(&9), 44);
			assert_eq!(Ownership::balance(&9), 30);
			let position = PositionsByAccount::<Test>::get(9).unwrap();
			assert_eq!(position.bond_principal, 300);
			assert_eq!(position.mining_seats, 2);
			assert_eq!(position.mining_mint_checkpoint, 7);
			assert_eq!(position.mining_cost_basis_microgons, 333);
			assert_eq!(position.mining_micronot_value_in_microgons, Some(60));
			assert_eq!(position.pending_mining_rewards.unwrap().microgons, 7);

			CurrentFrame::set(2);
			assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
			assert_eq!(Balances::balance(&9), 51);
			#[cfg(feature = "try-runtime")]
			assert_ok!(TreasuryPositions::try_state(1));
		});
	}

	#[test]
	fn migration_uses_current_quote_when_frame_history_is_unavailable() {
		new_test_ext().execute_with(|| {
			FrameArgonotPrices::set(BTreeMap::new());
			CurrentArgonotPrice::set(Some(3_000_000));
			assert_ok!(TreasuryPositions::fund(CollectSource::MiningArgonots, 10));
			let previous = PositionV3::<u128> {
				collect_accrued: CollectAmounts { mining_micronots: 10, ..Default::default() },
				..Default::default()
			};
			unhashed::put(&PositionsByAccount::<Test>::hashed_key_for(9), &previous);
			System::inc_providers(&9);
			StorageVersion::new(3).put::<TreasuryPositions>();
			#[cfg(feature = "try-runtime")]
			assert_ok!(PendingMiningRewardsMigration::<Test>::try_on_runtime_upgrade(true));
			#[cfg(not(feature = "try-runtime"))]
			PendingMiningRewardsMigration::<Test>::on_runtime_upgrade();
			CurrentArgonotPrice::set(Some(99_000_000));
			assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), Some(30));
			assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
			assert_eq!(Ownership::balance(&9), 10);
			assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), Some(30));
		});
	}
}

#[cfg(feature = "try-runtime")]
use crate::pallet::STORAGE_VERSION;
use crate::{
	weights::{MiningAccountsWeights, MiningFrameWeights, MiningPriceWeights},
	CollectAmounts, CollectTotals, Config, EarningPositions, Pallet, Position, PositionsByAccount,
};
use alloc::collections::BTreeMap;
use argon_primitives::{
	treasury::{PositionQuantities, UpstreamPosition},
	BlockRewardAccountsProvider, BlockRewardAccountsProviderWeightInfo,
	MiningFrameTransitionProvider, MiningFrameTransitionProviderWeightInfo, PriceProvider,
	PriceProviderWeightInfo,
};
use frame_support::{
	migrations::VersionedMigration, storage::unhashed, traits::UncheckedOnRuntimeUpgrade,
};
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

/// Runtime 162 custody counters, before commitment reductions were returned to reserves.
#[derive(Encode, Decode)]
struct CollectTotalsV3<Balance: Codec + MaxEncodedLen> {
	funded: CollectAmounts<Balance>,
	collected: CollectAmounts<Balance>,
	expired_vault_earnings: Balance,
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
				pending_mining_rewards: Default::default(),
				mining_cost_basis_microgons: bids.get(&account).copied().unwrap_or_default(),
				mining_micronot_value_in_microgons: value,
				uncollected_mining_profit: Default::default(),
				withheld: Default::default(),
			})
		});
		if let Some(previous) =
			unhashed::get::<CollectTotalsV3<T::Balance>>(&CollectTotals::<T>::hashed_key())
		{
			CollectTotals::<T>::put(argon_primitives::treasury::CollectTotals {
				funded: previous.funded,
				collected: previous.collected,
				expired_vault_earnings: previous.expired_vault_earnings,
				withheld: Default::default(),
			});
		}
		T::DbWeight::get()
			.reads_writes(accounts.saturating_add(1), accounts.saturating_add(1))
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
		let totals =
			unhashed::get::<CollectTotalsV3<T::Balance>>(&CollectTotals::<T>::hashed_key());
		ensure!(
			!unhashed::exists(&CollectTotals::<T>::hashed_key()) || totals.is_some(),
			"Cannot decode runtime 162 Collect totals"
		);
		Ok((positions, totals.map(|totals| totals.encode())).encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), TryRuntimeError> {
		let (positions, previous_totals) = <(
			Vec<(T::AccountId, Vec<u8>, T::Balance, T::Balance)>,
			Option<Vec<u8>>,
		)>::decode(&mut &state[..])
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
				) == ([None, None], cost, Some(value)),
				"Mining migration initialized incorrect fields"
			);
			ensure!(
				position.uncollected_mining_profit == Default::default(),
				"Previously accrued mining rewards must remain payable in full"
			);
			ensure!(position.withheld.is_zero(), "Migration must not withhold historical earnings");
		}
		if let Some(previous) = previous_totals {
			let totals = CollectTotals::<T>::get();
			ensure!(
				totals.encode().starts_with(&previous),
				"Migration changed preserved Collect counters"
			);
			ensure!(
				totals.withheld.is_zero(),
				"Migration initialized withheld earnings incorrectly"
			);
		} else {
			ensure!(
				!unhashed::exists(&CollectTotals::<T>::hashed_key()),
				"Migration created unexpected Collect totals"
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
			CurrentFrame::set(0);
			for (quantity, amount) in [
				(PositionQuantity::Bonds, 3u128),
				(PositionQuantity::Stakes, 4),
				(PositionQuantity::FissionLiquidity, 50),
			] {
				assert_ok!(TreasuryPositions::account_quantity_updated(
					&9, quantity, 0u128, amount
				));
			}
			let earning_quantities = TreasuryPositions::network_totals().account_quantities;
			CurrentFrame::set(1);
			assert_ok!(TreasuryPositions::account_quantity_updated(
				&9,
				PositionQuantity::Bonds,
				3u128,
				6u128
			));
			index_frame(
				1,
				earning_quantities,
				CollectAmounts {
					bond_earnings: 30,
					stake_earnings: 40,
					bitcoin_earnings: 50,
					..Default::default()
				},
			);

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
			assert_ok!(TreasuryPositions::fund(CollectSource::Vaults, 7));
			assert_ok!(TreasuryPositions::accrue(&9, CollectSource::Vaults, 7));
			assert_ok!(TreasuryPositions::expire_vault_earnings(&9, 7));
			MiningMintIndex::<Test>::put(MiningMintIndexState {
				microgons_per_seat: 7,
				last_processed_frame: Some(0),
			});
			let position = PositionsByAccount::<Test>::get(9).unwrap();
			let previous = PositionV3 {
				bond_principal: 300u128,
				quantities: position.quantities,
				upstream: Some(UpstreamPosition {
					vault_id: 7,
					bitcoin_securitization: 15,
					bitcoin_allocated_securitization: 20,
					bond_principal: 150,
				}),
				earning_positions: position.earning_positions,
				collect_accrued: CollectAmounts {
					mining_earnings: 30,
					mining_micronots: 10,
					mining_mints: 14,
					..Default::default()
				},
				mining_seats: 2,
				collected: CollectAmounts { mining_micronots: 20, ..Default::default() },
				mining_mint_checkpoint: 7,
			};
			unhashed::put(&PositionsByAccount::<Test>::hashed_key_for(9), &previous);
			System::inc_providers(&9);
			let providers = System::providers(&9);
			let network = NetworkTotals::<Test>::get();
			let issuance = (Balances::total_issuance(), Ownership::total_issuance());
			let funding = CollectTotals::<Test>::get();
			unhashed::put(
				&CollectTotals::<Test>::hashed_key(),
				&CollectTotalsV3 {
					funded: funding.funded,
					collected: funding.collected,
					expired_vault_earnings: funding.expired_vault_earnings,
				},
			);
			StorageVersion::new(3).put::<TreasuryPositions>();

			#[cfg(feature = "try-runtime")]
			assert_ok!(PendingMiningRewardsMigration::<Test>::try_on_runtime_upgrade(true));
			#[cfg(not(feature = "try-runtime"))]
			PendingMiningRewardsMigration::<Test>::on_runtime_upgrade();
			assert_eq!(StorageVersion::get::<TreasuryPositions>(), StorageVersion::new(4));
			assert_eq!(Balances::total_issuance(), issuance.0);
			assert_eq!(Ownership::total_issuance(), issuance.1);
			assert_eq!(CollectTotals::<Test>::get(), funding);
			assert!(PositionsByAccount::<Test>::get(9)
				.unwrap()
				.encode()
				.starts_with(&previous.encode()));
			assert_eq!(NetworkTotals::<Test>::get(), network);
			assert_eq!(System::providers(&9), providers);
			assert_eq!(TreasuryPositions::mining_cost_basis(&9), 333);
			RewardShares::set(BTreeMap::from([(9, Permill::from_percent(10))]));
			assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), Some(60));
			FrameArgonotPrices::mutate(|prices| {
				prices.insert(0, 50_000_000);
			});

			assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 7));
			PendingMiningRewardsMigration::<Test>::on_runtime_upgrade();
			assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
			// Historical mining pays all 44; indexed earnings pay 10% of 120.
			assert_eq!(Balances::balance(&9), 56);
			assert_eq!(Ownership::balance(&9), 30);
			let position = PositionsByAccount::<Test>::get(9).unwrap();
			assert_eq!(position.bond_principal, 300);
			assert_eq!(position.upstream, previous.upstream);
			assert_eq!(position.earning_positions.bonds.quantity, 6);
			assert_eq!(position.earning_positions.stakes.quantity, 4);
			assert_eq!(position.earning_positions.bitcoin_liquidity.quantity, 50);
			assert!(!EarningPositionChanges::<Test>::contains_key(9, 2));
			assert!(!EarningsIndexesAtFrameStart::<Test>::contains_key(2));
			assert_eq!(position.mining_seats, 2);
			assert_eq!(position.mining_mint_checkpoint, 7);
			assert_eq!(position.mining_cost_basis_microgons, 333);
			assert_eq!(position.mining_micronot_value_in_microgons, Some(60));
			assert_eq!(position.pending_mining_rewards[1].as_ref().unwrap().microgons, 7);

			CurrentFrame::set(2);
			assert_ok!(TreasuryPositions::allocate_mining_mint(1, 0, 2));
			assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
			assert_eq!(Balances::balance(&9), 63);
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

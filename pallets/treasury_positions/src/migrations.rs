#[cfg(feature = "try-runtime")]
use crate::pallet::STORAGE_VERSION;
use crate::{Config, EarningPositions, Pallet, Position, PositionsByAccount};
use argon_primitives::treasury::{PositionQuantities, UpstreamPosition};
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

/// Preserve accrued rewards: V3 did not retain their earning frames, so only new rewards can wait
/// for frame closure. No balances, funding counters or provider references change.
pub struct InitializePendingMiningRewards<T>(PhantomData<T>);

impl<T: Config> UncheckedOnRuntimeUpgrade for InitializePendingMiningRewards<T> {
	fn on_runtime_upgrade() -> Weight {
		let mut accounts = 0u64;
		PositionsByAccount::<T>::translate::<PositionV3<T::Balance>, _>(|_, previous| {
			accounts.saturating_accrue(1);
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
			})
		});
		T::DbWeight::get().reads_writes(accounts, accounts)
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, TryRuntimeError> {
		let mut positions = Vec::<(T::AccountId, Vec<u8>)>::new();
		for account in PositionsByAccount::<T>::iter_keys() {
			let previous = unhashed::get::<PositionV3<T::Balance>>(
				&PositionsByAccount::<T>::hashed_key_for(&account),
			)
			.ok_or("Cannot decode a released V3 position")?;
			positions.push((account, previous.encode()));
		}
		Ok(positions.encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), TryRuntimeError> {
		let positions = Vec::<(T::AccountId, Vec<u8>)>::decode(&mut &state[..])
			.map_err(|_| "Cannot decode pending mining upgrade snapshot")?;
		ensure!(
			StorageVersion::get::<Pallet<T>>() == STORAGE_VERSION,
			"Pending mining version wrapper did not complete"
		);
		ensure!(
			PositionsByAccount::<T>::iter_keys().count() == positions.len(),
			"Pending mining migration changed the account set"
		);
		for (account, mut previous) in positions {
			let position = PositionsByAccount::<T>::get(account)
				.ok_or("Migrated mining position is missing")?;
			// The only layout addition is an empty Option at the end of the V3 encoding.
			previous.push(0);
			ensure!(
				position.encode() == previous,
				"Pending mining migration changed a V3 position"
			);
		}
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{mock::*, *};
	use frame_support::{assert_ok, traits::OnRuntimeUpgrade};

	#[test]
	fn v3_upgrade_preserves_accrued_rewards_and_gates_only_new_mining_rewards() {
		new_test_ext().execute_with(|| {
			assert_ok!(TreasuryPositions::fund(CollectSource::MiningEarnings, 30));
			assert_ok!(TreasuryPositions::fund(CollectSource::MiningArgonots, 10));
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

			assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 7));
			PendingMiningRewardsMigration::<Test>::on_runtime_upgrade();
			assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
			assert_eq!(Balances::balance(&9), 44);
			assert_eq!(Ownership::balance(&9), 10);
			let position = PositionsByAccount::<Test>::get(9).unwrap();
			assert_eq!(position.bond_principal, 300);
			assert_eq!(position.mining_seats, 2);
			assert_eq!(position.mining_mint_checkpoint, 7);
			assert_eq!(position.pending_mining_rewards.unwrap().microgons, 7);

			CurrentFrame::set(2);
			assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
			assert_eq!(Balances::balance(&9), 51);
			#[cfg(feature = "try-runtime")]
			assert_ok!(TreasuryPositions::try_state(1));
		});
	}
}

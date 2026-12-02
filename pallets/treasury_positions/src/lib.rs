#![cfg_attr(not(feature = "std"), no_std)]
//! Maintained account and network quantities used by Treasury frame calculations and bond backing.
//! Source pallets own individual vaults, locks, lots, Fissions and custody. This pallet maintains
//! their aggregates and account earnings. Treasury owns frame terms and reward funding.

extern crate alloc;

pub use argon_primitives::treasury::CollectAmounts;
use argon_primitives::{
	treasury::{
		BitcoinLockPosition, BitcoinLockPositionProvider, CollectSource, EarningsIndexValues,
		EarningsSettlementProvider, IndexedEarningsPosition, NetworkPositionQuantities,
		PositionQuantities, PositionQuantity, TreasuryPositionProvider, UpstreamPosition,
		VaultEarningsProvider,
	},
	BlockRewardAccountsProvider, BurnEventHandler, MiningFrameTransitionProvider,
	MiningFrameTransitionProviderWeightInfo, OperationalAccountProvider,
	OperationalAccountProviderWeightInfo, PriceProvider, PriceProviderWeightInfo,
	TreasuryPoolProvider, VaultId, MICROGONS_PER_ARGON,
};
use frame_support::{
	traits::{
		fungible::{Balanced, Credit, Inspect, Mutate},
		tokens::{Balance as TokenBalance, Preservation},
		Imbalance,
	},
	PalletId,
};
pub use pallet::*;
use pallet_prelude::*;
use polkadot_sdk::sp_runtime::{traits::AccountIdConversion, ArithmeticError};
pub use weights::{ProviderWeightAdapter, WeightInfo};
#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;
pub mod migrations;
#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;
#[cfg(feature = "try-runtime")]
mod try_state;
pub mod weights;

#[frame_support::pallet]
pub mod pallet {
	use super::*;
	pub(super) const STORAGE_VERSION: StorageVersion = StorageVersion::new(4);

	#[pallet::pallet]
	#[pallet::storage_version(STORAGE_VERSION)]
	pub struct Pallet<T>(_);

	#[pallet::config]
	pub trait Config: polkadot_sdk::frame_system::Config {
		/// Argon balance units for bond principal and Bitcoin collateral (microgons in the
		/// runtime).
		type Balance: AtLeast32BitUnsigned
			+ Member
			+ codec::FullCodec
			+ Copy
			+ Default
			+ MaybeSerializeDeserialize
			+ core::fmt::Debug
			+ From<u128>
			+ Into<u128>
			+ codec::HasCompact
			+ DecodeWithMemTracking
			+ TypeInfo
			+ MaxEncodedLen;
		/// Resolves the actual vault account and its single upstream vault from Operational
		/// Accounts.
		type OperationalAccountProvider: OperationalAccountProvider<Self::AccountId>;
		/// Canonical active mining seats used to initialize account quantities during cutover.
		type BlockRewardAccountsProvider: BlockRewardAccountsProvider<Self::AccountId>;
		/// Reads canonical owner-indexed Bitcoin locks when initializing a registration snapshot.
		type BitcoinPositionProvider: BitcoinLockPositionProvider<Self::AccountId, Self::Balance>;
		/// Reads canonical upstream bond principal when initializing a registration snapshot.
		type TreasuryPoolProvider: TreasuryPoolProvider<Self::AccountId, Balance = Self::Balance>;
		/// Source for registered stabilizer pool positions and their claim cursors.
		type EarningsSettlementProvider: EarningsSettlementProvider<Self::AccountId>;
		/// Vault-owned collection checks and source revenue bookkeeping.
		type VaultEarningsProvider: VaultEarningsProvider<Self::AccountId, Self::Balance>;
		/// Account that holds issued backing for committed collections.
		#[pallet::constant]
		type PalletId: Get<PalletId>;
		/// Maximum ready quantity changes settled by one Collect.
		#[pallet::constant]
		type MaxEarningChangesPerCall: Get<u32>;
		/// Financial day used for next-frame quantity activation.
		type MiningFrameTransitionProvider: MiningFrameTransitionProvider;
		/// Completed-frame ARGNOT prices in microgons per whole ARGNOT.
		type PriceProvider: PriceProvider<Self::Balance>;
		/// Delivers the account's combined ARGON collection.
		type Currency: Inspect<Self::AccountId, Balance = Self::Balance> + Mutate<Self::AccountId>;
		/// Tracks the issuance attribution of expired, uncollected vault earnings.
		type BurnEventHandler: BurnEventHandler<Self::Balance>;
		/// Holds and delivers ARGNOT mining rewards in micronots.
		type OwnershipCurrency: Inspect<Self::AccountId, Balance = Self::Balance>
			+ Mutate<Self::AccountId>;
		/// Costs of reading and maintaining account aggregates.
		type WeightInfo: WeightInfo;
	}

	/// Account-wide positions and earnings, with an optional subset in the upstream vault.
	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		Debug,
		Default,
		PartialEq,
		Eq,
		TypeInfo,
		MaxEncodedLen,
	)]
	pub struct Position<Balance>
	where
		Balance: Codec + MaxEncodedLen,
	{
		/// Live principal for certification/backing, including displaced flexible bonds.
		#[codec(compact)]
		pub bond_principal: Balance,
		/// Live admitted bond/stake quantities and active Fission promises.
		pub quantities: PositionQuantities<Balance>,
		/// Participation in the single vault that onboarded this account. Absent when no upstream
		/// vault is resolvable, including accounts whose upstream has yet to create a vault.
		pub upstream: Option<UpstreamPosition<Balance>>,
		/// Collectable amounts by source and currency. Unsettled indexes and pending mining
		/// rewards are additional.
		pub collect_accrued: CollectAmounts<Balance>,
		/// Lifetime amounts delivered through collection, by source. Counters saturate without
		/// blocking payment.
		pub collected: CollectAmounts<Balance>,
		/// Indexed earning quantities and the oldest/newest unsettled quantity changes.
		pub earning_positions: EarningPositions,
		/// Seats earning expansion mints for this rewards account; settled before replacement.
		#[codec(compact)]
		pub mining_seats: u32,
		/// Cumulative ARGON microgons per seat already assigned to this account.
		#[codec(compact)]
		pub mining_mint_checkpoint: Balance,
		/// Funded block rewards and fees for one earning frame. Collectable only after that frame
		/// closes; moved to accrued earnings on the next mining reward or collection.
		pub pending_mining_rewards: Option<PendingMiningRewards<Balance>>,
		/// Aggregate accepted ARGON bid cost of this rewards account's active mining seats, in
		/// microgons. Activation adds the full bid; retirement removes it. Principal and return
		/// thresholds remain owned by Account Commitments.
		#[codec(compact)]
		pub mining_cost_basis_microgons: Balance,
		/// Lifetime ARGON value of settled ARGNOT mining rewards, in microgons. Each earning
		/// frame's quantity is valued once at its frozen average; collection leaves this
		/// unchanged. None preserves an unavailable valuation when a required price is absent or
		/// totals overflow.
		pub mining_micronot_value_in_microgons: Option<Balance>,
	}

	#[derive(
		Encode, Decode, DecodeWithMemTracking, Clone, Debug, PartialEq, Eq, TypeInfo, MaxEncodedLen,
	)]
	pub struct PendingMiningRewards<Balance> {
		/// Mining frame in which these block rewards and fees were earned.
		pub frame_id: FrameId,
		/// Funded ARGON block rewards, transaction fees and tips, in microgons.
		pub microgons: Balance,
		/// Funded ARGNOT block rewards, in micronots.
		pub micronots: Balance,
	}

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		Debug,
		Default,
		PartialEq,
		Eq,
		TypeInfo,
		MaxEncodedLen,
	)]
	pub struct MiningMintIndexState<Balance> {
		/// Funded cumulative ARGON microgons per eligible mining seat.
		pub microgons_per_seat: Balance,
		/// Completed earning frame whose allocation and seat changes committed together.
		pub last_processed_frame: Option<FrameId>,
	}

	/// Expansion mint progress is independent of Treasury's financial indexes.
	#[pallet::storage]
	pub type MiningMintIndex<T: Config> =
		StorageValue<_, MiningMintIndexState<T::Balance>, ValueQuery>;

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		Debug,
		Default,
		PartialEq,
		Eq,
		TypeInfo,
		MaxEncodedLen,
	)]
	pub struct EarningPositions {
		/// Eligible whole ARGON bonds and their saved earnings progress.
		pub bonds: IndexedEarningsPosition,
		/// Eligible whole ARGONOT stakes and their saved earnings progress.
		pub stakes: IndexedEarningsPosition,
		/// Eligible promised Bitcoin liquidity in microgons and its saved earnings progress.
		pub bitcoin_liquidity: IndexedEarningsPosition,
		/// Oldest unsettled quantity replacement; absent when active quantities are current.
		pub next_change_frame: Option<FrameId>,
		/// Newest replacement, allowing same-frame changes to overwrite one entry.
		pub last_change_frame: Option<FrameId>,
	}

	#[derive(
		Encode, Decode, DecodeWithMemTracking, Clone, Debug, PartialEq, Eq, TypeInfo, MaxEncodedLen,
	)]
	pub struct EarningPositionChange<Balance: Codec + MaxEncodedLen> {
		/// Earning quantities effective at this storage key's frame start.
		pub quantities: PositionQuantities<Balance>,
		/// The same account's next replacement; strictly later than this entry.
		pub next_frame: Option<FrameId>,
	}

	/// Only unsettled next-frame quantity changes survive; same-frame changes coalesce.
	#[pallet::storage]
	pub type EarningPositionChanges<T: Config> = StorageDoubleMap<
		_,
		Blake2_128Concat,
		T::AccountId,
		Twox64Concat,
		FrameId,
		EarningPositionChange<T::Balance>,
		OptionQuery,
	>;

	#[derive(
		Encode, Decode, DecodeWithMemTracking, Clone, Debug, PartialEq, Eq, TypeInfo, MaxEncodedLen,
	)]
	pub struct EarningsIndexState {
		/// Funded cumulative source earnings at FixedU128 precision.
		pub values: EarningsIndexValues,
		/// First earning frame included at the upgrade cutover.
		pub start_frame: FrameId,
		/// Latest frame whose allocation is funded and included in values.
		pub last_processed_frame: Option<FrameId>,
	}

	impl Default for EarningsIndexState {
		fn default() -> Self {
			Self { values: Default::default(), start_frame: 1, last_processed_frame: None }
		}
	}

	/// Current funded index progress; frame transitions update this single record.
	#[pallet::storage]
	pub type EarningsIndexes<T: Config> = StorageValue<_, EarningsIndexState, ValueQuery>;

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		Debug,
		Default,
		PartialEq,
		Eq,
		TypeInfo,
		MaxEncodedLen,
	)]
	pub struct FrameEarningsIndexes {
		/// Cumulative indexes immediately before this frame; None until the prior frame funds.
		pub values: Option<EarningsIndexValues>,
		/// Account changes referencing this boundary; delete it when the count reaches zero.
		pub pending_account_count: u32,
	}

	/// Only boundaries still referenced by unsettled account quantity changes are retained.
	#[pallet::storage]
	pub type EarningsIndexesAtFrameStart<T: Config> =
		StorageMap<_, Twox64Concat, FrameId, FrameEarningsIndexes, OptionQuery>;

	/// Source quantities and earnings keyed by the position owner. Upstream quantities belong to
	/// the linked vault account; primary and mining accounts have separate positions.
	#[pallet::storage]
	pub type PositionsByAccount<T: Config> =
		StorageMap<_, Blake2_128Concat, T::AccountId, Position<T::Balance>, OptionQuery>;

	/// Account contribution totals and Vault Bitcoin coverage, maintained as sources change.
	/// Treasury freezes these network quantities at each frame boundary.
	#[pallet::storage]
	pub type NetworkTotals<T: Config> =
		StorageValue<_, NetworkPositionQuantities<T::Balance>, ValueQuery>;

	/// Issued funding and delivered collections since backed Collect was activated. The custody
	/// minimum and historical wallet payments are excluded from these counters.
	#[pallet::storage]
	pub type CollectTotals<T: Config> =
		StorageValue<_, argon_primitives::treasury::CollectTotals<T::Balance>, ValueQuery>;

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		Debug,
		Default,
		PartialEq,
		Eq,
		TypeInfo,
		MaxEncodedLen,
	)]
	pub struct MiningArgonotFrame<Balance> {
		/// Accounts whose pending ARGNOT rewards still reference this frame. The last settlement
		/// removes the frame record, including its price.
		pub pending_accounts: u32,
		/// Immutable frame average in microgons per whole ARGNOT, captured after frame closure.
		pub microgons_per_argonot: Option<Balance>,
	}

	/// Prices retained only while pending ARGNOT earnings reference their earning frame.
	#[pallet::storage]
	pub type MiningArgonotPriceByFrame<T: Config> =
		StorageMap<_, Twox64Concat, FrameId, MiningArgonotFrame<T::Balance>, OptionQuery>;

	#[pallet::error]
	pub enum Error<T> {
		/// An account quantity transition still refers to a missing retained boundary.
		MissingEarningsBoundary,
		/// Indexed frames must commit once and in their allocation order.
		EarningsFrameOutOfOrder,
		/// A nonzero indexed allocation requires eligible quantity.
		UnfundedEarnings,
		/// The source tried to expire more vault revenue than its account bucket contains.
		InsufficientVaultEarnings,
		/// The caller and beneficiary do not share a registered operational account.
		NotLinkedAccount,
	}

	#[pallet::hooks]
	impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
		fn on_initialize(_: BlockNumberFor<T>) -> Weight {
			let transition_weight = <T::MiningFrameTransitionProvider as MiningFrameTransitionProvider>::Weights::is_new_frame_started();
			let Some(frame) = T::MiningFrameTransitionProvider::is_new_frame_started() else {
				return transition_weight;
			};
			let completed_frame = frame.saturating_sub(1);
			// Price Index runs before Treasury Positions and finalizes the completed frame first.
			MiningArgonotPriceByFrame::<T>::mutate_exists(completed_frame, |record| {
				if let Some(record) = record {
					if record.microgons_per_argonot.is_none() {
						record.microgons_per_argonot =
							T::PriceProvider::get_average_microgons_per_argonot(completed_frame);
					}
				}
			});
			transition_weight.saturating_add(T::WeightInfo::on_initialize()).saturating_add(
				<T::PriceProvider as PriceProvider<T::Balance>>::Weights::get_average_microgons_per_argonot()
			)
		}
		#[cfg(feature = "try-runtime")]
		fn try_state(_: BlockNumberFor<T>) -> Result<(), sp_runtime::TryRuntimeError> {
			crate::try_state::check::<T>()
		}
	}

	#[pallet::event]
	#[pallet::generate_deposit(pub(super) fn deposit_event)]
	pub enum Event<T: Config> {
		/// ARGON and ARGNOT collected from a position, recorded by source.
		Collected {
			/// Account whose position supplied the earnings.
			account: T::AccountId,
			/// Account receiving both currencies; the signer of the collection call.
			recipient: T::AccountId,
			/// Paid amounts by earnings source, in microgons or mining micronots.
			amounts: CollectAmounts<T::Balance>,
		},
		/// Source earnings backed in custody, before assignment to individual owners.
		CollectFunded { amounts: CollectAmounts<T::Balance> },
		/// Already backed earnings assigned to the beneficiary.
		CollectAccrued { account: T::AccountId, source: CollectSource, amount: T::Balance },
		/// Funded allocations added to the cumulative bond/stake indexes, once per frame.
		FrameEarningsIndexed { frame_id: FrameId, amounts: CollectAmounts<T::Balance> },
	}

	#[pallet::call]
	impl<T: Config> Pallet<T> {
		/// Settle the signer's available source earnings and collect them in one payment.
		#[pallet::call_index(0)]
		#[pallet::weight(weights::collect::<T>())]
		pub fn collect(origin: OriginFor<T>) -> DispatchResult {
			let account = ensure_signed(origin)?;
			Self::collect_account_earnings(&account, &account)
		}

		/// Collect a linked account's available earnings into the signer's account.
		#[pallet::call_index(1)]
		#[pallet::weight(weights::collect::<T>().saturating_add(
			<T::OperationalAccountProvider as OperationalAccountProvider<T::AccountId>>::Weights::operational_account().saturating_mul(2)
		))]
		pub fn collect_for(origin: OriginFor<T>, account: T::AccountId) -> DispatchResult {
			let caller = ensure_signed(origin)?;
			if caller != account {
				let owner = T::OperationalAccountProvider::operational_account(&caller)
					.ok_or(Error::<T>::NotLinkedAccount)?;
				ensure!(
					T::OperationalAccountProvider::operational_account(&account) == Some(owner),
					Error::<T>::NotLinkedAccount
				);
			}
			Self::collect_account_earnings(&account, &caller)
		}
	}

	impl<T: Config> Pallet<T> {
		fn collect_account_earnings(
			account: &T::AccountId,
			recipient: &T::AccountId,
		) -> DispatchResult {
			T::EarningsSettlementProvider::settle_account(account)?;
			Self::settle_account_indexes(account)?;

			let Some(mut position) = PositionsByAccount::<T>::get(account) else { return Ok(()) };
			let settled_frame = if position.pending_mining_rewards.is_some() {
				let current_frame = T::MiningFrameTransitionProvider::get_current_frame_id();
				Self::settle_pending_mining_rewards(&mut position, current_frame)
			} else {
				None
			};
			Self::settle_mining_mints(&mut position)?;
			let mut amounts = position.collect_accrued;
			if !T::VaultEarningsProvider::collect_earnings(account, amounts.vault_earnings)? {
				amounts.vault_earnings = T::Balance::zero();
			}

			let argons = amounts.total_argons();
			if !argons.is_zero() {
				T::Currency::transfer(
					&Self::account_id(),
					recipient,
					argons,
					Preservation::Preserve,
				)?;
			}
			if !amounts.mining_micronots.is_zero() {
				T::OwnershipCurrency::transfer(
					&Self::account_id(),
					recipient,
					amounts.mining_micronots,
					Preservation::Preserve,
				)?;
			}
			CollectTotals::<T>::mutate(|totals| totals.collected.saturating_accrue(&amounts));
			position.collected.saturating_accrue(&amounts);
			position.collect_accrued.saturating_reduce(&amounts);
			PositionsByAccount::<T>::insert(account, position);
			if let Some(frame) = settled_frame {
				Self::release_mining_argonot_frame(frame);
			}

			if !amounts.is_zero() {
				Self::deposit_event(Event::Collected {
					account: account.clone(),
					recipient: recipient.clone(),
					amounts,
				});
			}
			Ok(())
		}
	}

	impl<T: Config> TreasuryPositionProvider<T::AccountId, T::Balance> for Pallet<T> {
		type Weights = ProviderWeightAdapter<T>;

		fn deposit_mining_earnings<C>(
			account: &T::AccountId,
			credit: Credit<T::AccountId, C>,
		) -> DispatchResult
		where
			T::Balance: TokenBalance,
			C: Balanced<T::AccountId, Balance = T::Balance>,
		{
			Self::prepare_collect()?;
			let amount = credit.peek();
			C::resolve(&Self::account_id(), credit).map_err(|_| TokenError::CannotCreate)?;
			Self::record_funding(CollectAmounts::from_source(
				CollectSource::MiningEarnings,
				amount,
			));
			Self::accrue(account, CollectSource::MiningEarnings, amount)
		}

		fn allocate_mining_mint(
			frame: FrameId,
			per_seat: T::Balance,
			seats: u32,
		) -> Result<bool, DispatchError> {
			let mut state = MiningMintIndex::<T>::get();
			if state.last_processed_frame == Some(frame) {
				return Ok(false)
			}
			ensure!(
				state.last_processed_frame.is_none_or(|previous| frame > previous),
				Error::<T>::EarningsFrameOutOfOrder
			);
			let result = (|| {
				let amount = per_seat
					.checked_mul(&u128::from(seats).into())
					.ok_or(ArithmeticError::Overflow)?;
				let index = state
					.microgons_per_seat
					.checked_add(&per_seat)
					.ok_or(ArithmeticError::Overflow)?;
				Self::fund(CollectSource::MiningMints, amount)?;
				state.microgons_per_seat = index;
				Ok(true)
			})();
			// A failed frame is skipped; retrying after seats rotate would reward the wrong miners.
			state.last_processed_frame = Some(frame);
			MiningMintIndex::<T>::put(state);

			// Settle the completed frame before replacing its seats and accepted bid costs.
			let (retired, activated) = T::BlockRewardAccountsProvider::get_mining_seat_changes();
			for (account, bid) in retired {
				if let Err(error) =
					Self::mining_seats_changed(&account, 1, 0, bid.into(), T::Balance::zero())
				{
					log::error!("Failed to retire mining seat for {account:?}: {error:?}");
				}
			}
			for (account, bid) in activated {
				if let Err(error) =
					Self::mining_seats_changed(&account, 0, 1, T::Balance::zero(), bid.into())
				{
					log::error!("Failed to activate mining seat for {account:?}: {error:?}");
				}
			}
			result
		}

		fn mining_seats_changed(
			account: &T::AccountId,
			removed: u32,
			added: u32,
			removed_cost: T::Balance,
			added_cost: T::Balance,
		) -> DispatchResult {
			PositionsByAccount::<T>::try_mutate(account, |record| -> DispatchResult {
				if record.is_none() {
					ensure!(removed == 0, ArithmeticError::Underflow);
					ensure!(removed_cost.is_zero(), ArithmeticError::Underflow);
				}
				let position = match record {
					Some(position) => {
						Self::settle_mining_mints(position)?;
						position
					},
					None => record.insert(Self::new_position(account)),
				};
				let mining_seats = position
					.mining_seats
					.checked_sub(removed)
					.ok_or(ArithmeticError::Underflow)?
					.checked_add(added)
					.ok_or(ArithmeticError::Overflow)?;
				let cost_basis = position
					.mining_cost_basis_microgons
					.checked_sub(&removed_cost)
					.ok_or(ArithmeticError::Underflow)?
					.checked_add(&added_cost)
					.ok_or(ArithmeticError::Overflow)?;
				position.mining_seats = mining_seats;
				position.mining_cost_basis_microgons = cost_basis;
				Ok(())
			})
		}

		fn mining_cost_basis(account: &T::AccountId) -> T::Balance {
			PositionsByAccount::<T>::get(account)
				.map(|position| position.mining_cost_basis_microgons)
				.unwrap_or_default()
		}

		fn mining_micronot_value_in_microgons(account: &T::AccountId) -> Option<T::Balance> {
			let Some(mut position) = PositionsByAccount::<T>::get(account) else {
				return Some(T::Balance::zero())
			};
			if position.pending_mining_rewards.is_some() {
				let _ = Self::settle_pending_mining_rewards(
					&mut position,
					T::MiningFrameTransitionProvider::get_current_frame_id(),
				);
			}
			position.mining_micronot_value_in_microgons
		}

		fn mint_mining_reward(
			account: &T::AccountId,
			source: CollectSource,
			amount: T::Balance,
		) -> DispatchResult {
			Self::fund(source, amount)?;
			Self::accrue(account, source, amount)
		}

		fn record_funding(amounts: CollectAmounts<T::Balance>) {
			CollectTotals::<T>::mutate(|totals| totals.funded.saturating_accrue(&amounts));
			Self::deposit_event(Event::CollectFunded { amounts });
		}

		fn expire_vault_earnings(account: &T::AccountId, amount: T::Balance) -> DispatchResult {
			if amount.is_zero() {
				return Ok(())
			}
			PositionsByAccount::<T>::try_mutate(account, |record| -> DispatchResult {
				let position = record.as_mut().ok_or(Error::<T>::InsufficientVaultEarnings)?;
				ensure!(
					position.collect_accrued.vault_earnings >= amount,
					Error::<T>::InsufficientVaultEarnings
				);
				let burned = T::Currency::burn_from(
					&Self::account_id(),
					amount,
					Preservation::Preserve,
					Precision::Exact,
					Fortitude::Force,
				)?;
				T::BurnEventHandler::on_argon_burn(&burned);
				position
					.collect_accrued
					.saturating_reduce(&CollectAmounts::from_source(CollectSource::Vaults, amount));
				CollectTotals::<T>::mutate(|totals| {
					totals.expired_vault_earnings.saturating_accrue(amount)
				});
				Ok(())
			})
		}

		fn ensure_account(account: &T::AccountId) {
			if !PositionsByAccount::<T>::contains_key(account) {
				PositionsByAccount::<T>::insert(account, Self::new_position(account));
			}
		}

		fn collect_account() -> Option<T::AccountId> {
			Some(Self::account_id())
		}

		fn prepare_collect() -> DispatchResult {
			Self::seed_custody()
		}

		fn fund(source: CollectSource, amount: T::Balance) -> DispatchResult {
			if amount.is_zero() {
				return Ok(())
			}

			Self::prepare_collect()?;
			if source == CollectSource::MiningArgonots {
				T::OwnershipCurrency::mint_into(&Self::account_id(), amount)?;
			} else {
				T::Currency::mint_into(&Self::account_id(), amount)?;
			}
			Self::record_funding(CollectAmounts::from_source(source, amount));
			Ok(())
		}

		fn accrue(
			account: &T::AccountId,
			source: CollectSource,
			amount: T::Balance,
		) -> DispatchResult {
			if amount.is_zero() {
				return Ok(())
			}

			PositionsByAccount::<T>::mutate(account, |record| {
				let position = record.get_or_insert_with(|| Self::new_position(account));
				match source {
					CollectSource::MiningEarnings | CollectSource::MiningArgonots => {
						let frame_id = T::MiningFrameTransitionProvider::get_current_frame_id();
						if let Some(frame) = Self::settle_pending_mining_rewards(position, frame_id)
						{
							Self::release_mining_argonot_frame(frame);
						}
						let pending = position.pending_mining_rewards.get_or_insert_with(|| {
							PendingMiningRewards {
								frame_id,
								microgons: T::Balance::zero(),
								micronots: T::Balance::zero(),
							}
						});
						if source == CollectSource::MiningEarnings {
							pending.microgons.saturating_accrue(amount);
						} else {
							if pending.micronots.is_zero() {
								MiningArgonotPriceByFrame::<T>::mutate(frame_id, |record| {
									let record =
										record.get_or_insert_with(MiningArgonotFrame::default);
									record.pending_accounts.saturating_accrue(1);
								});
							}
							pending.micronots.saturating_accrue(amount);
						}
					},
					_ => position
						.collect_accrued
						.saturating_accrue(&CollectAmounts::from_source(source, amount)),
				}
			});

			Self::deposit_event(Event::CollectAccrued { account: account.clone(), source, amount });
			Ok(())
		}

		fn allocate_frame_earnings(
			frame: FrameId,
			quantities: &PositionQuantities<T::Balance>,
			amounts: CollectAmounts<T::Balance>,
		) -> DispatchResult {
			let mut state = EarningsIndexes::<T>::get();
			ensure!(frame >= state.start_frame, Error::<T>::EarningsFrameOutOfOrder);
			ensure!(
				state.last_processed_frame.is_none_or(|previous| frame > previous),
				Error::<T>::EarningsFrameOutOfOrder
			);

			for (index, quantity, amount) in [
				(&mut state.values.bonds, quantities.bonds, amounts.bond_earnings),
				(&mut state.values.stakes, quantities.stakes, amounts.stake_earnings),
				(
					&mut state.values.bitcoin_liquidity,
					quantities.fission_liquidity.into(),
					amounts.bitcoin_earnings,
				),
			] {
				if amount.is_zero() {
					continue
				}

				ensure!(quantity > 0, Error::<T>::UnfundedEarnings);
				let increment = FixedU128::saturating_from_rational(amount.into(), quantity);
				*index = index.saturating_add(increment);
			}

			if !amounts.total_argons().is_zero() {
				Self::record_funding(amounts);
			}
			state.last_processed_frame = Some(frame);
			EarningsIndexesAtFrameStart::<T>::mutate_exists(frame.saturating_add(1), |boundary| {
				if let Some(boundary) = boundary {
					boundary.values = Some(state.values);
				}
			});
			EarningsIndexes::<T>::put(&state);

			Self::deposit_event(Event::FrameEarningsIndexed { frame_id: frame, amounts });
			Ok(())
		}

		fn indexed_frame() -> Option<FrameId> {
			EarningsIndexes::<T>::get().last_processed_frame
		}

		fn earnings_start_frame() -> FrameId {
			EarningsIndexes::<T>::get().start_frame
		}

		/// Seed the upstream subset after registration records the relationship. Locks and bonds
		/// can predate registration, so query their canonical owner indexes once. Preserve the
		/// account-wide bond principal already maintained by live source updates.
		fn operational_account_registered(account: &T::AccountId) -> DispatchResult {
			let upstream = if let Some((_, vault_id)) =
				T::OperationalAccountProvider::upstream_vault(account)
			{
				let bitcoin = T::BitcoinPositionProvider::account_position(account, vault_id)?;
				Some(UpstreamPosition {
					vault_id,
					bitcoin_securitization: bitcoin.activated_securitization,
					bitcoin_allocated_securitization: bitcoin.allocated_securitization,
					bond_principal: T::TreasuryPoolProvider::active_vault_bond_amount(
						vault_id, account,
					),
				})
			} else {
				None
			};
			Self::set_upstream_position(account, upstream);
			Ok(())
		}

		/// Live principal across all vaults, including displaced flexible bonds and excluding
		/// releases.
		fn bond_principal(account: &T::AccountId) -> T::Balance {
			PositionsByAccount::<T>::get(account)
				.map(|p| p.bond_principal)
				.unwrap_or_default()
		}

		fn account_quantities(account: &T::AccountId) -> PositionQuantities<T::Balance> {
			PositionsByAccount::<T>::get(account).map(|p| p.quantities).unwrap_or_default()
		}

		fn network_totals() -> NetworkPositionQuantities<T::Balance> {
			NetworkTotals::<T>::get()
		}

		/// Replace a source's contribution before or after account registration. Account and
		/// network quantities commit together; Treasury retains the current frame's frozen terms.
		fn account_quantity_updated<Amount: Into<u128>>(
			account: &T::AccountId,
			quantity: PositionQuantity,
			previous: Amount,
			current: Amount,
		) -> DispatchResult {
			let previous = previous.into();
			let current = current.into();
			if previous == current {
				return Ok(());
			}

			PositionsByAccount::<T>::try_mutate(account, |record| -> DispatchResult {
				let account_position = record.get_or_insert_with(|| Self::new_position(account));
				// One boundary handles the usual next-frame refresh. Collect drains older history.
				Self::settle_indexes(account, account_position, 1)?;

				let replace = |quantities: &mut PositionQuantities<T::Balance>| -> DispatchResult {
					let total = match quantity {
						PositionQuantity::Bonds => quantities.bonds,
						PositionQuantity::Stakes => quantities.stakes,
						PositionQuantity::FissionLiquidity => quantities.fission_liquidity.into(),
					};
					let updated = total
						.checked_sub(previous)
						.ok_or(ArithmeticError::Underflow)?
						.checked_add(current)
						.ok_or(ArithmeticError::Overflow)?;
					match quantity {
						PositionQuantity::Bonds => quantities.bonds = updated,
						PositionQuantity::Stakes => quantities.stakes = updated,
						PositionQuantity::FissionLiquidity =>
							quantities.fission_liquidity = updated.into(),
					}
					Ok(())
				};

				replace(&mut account_position.quantities)?;
				Self::schedule_earning_change(account, account_position)?;

				NetworkTotals::<T>::try_mutate(|totals| replace(&mut totals.account_quantities))
			})
		}

		fn network_securitized_satoshis_updated(previous: u128, current: u128) -> DispatchResult {
			if previous == current {
				return Ok(());
			}
			NetworkTotals::<T>::try_mutate(|totals| -> DispatchResult {
				totals.vault_securitized_satoshis = totals
					.vault_securitized_satoshis
					.checked_sub(previous)
					.ok_or(ArithmeticError::Underflow)?
					.checked_add(current)
					.ok_or(ArithmeticError::Overflow)?;
				Ok(())
			})
		}

		/// Read the maintained upstream subset without scanning canonical locks or bond lots.
		fn upstream_position(account: &T::AccountId) -> Option<UpstreamPosition<T::Balance>> {
			PositionsByAccount::<T>::get(account).and_then(|p| p.upstream)
		}

		/// Install a complete upstream snapshot at registration or upgrade, preserving total
		/// principal.
		fn set_upstream_position(
			account: &T::AccountId,
			upstream: Option<UpstreamPosition<T::Balance>>,
		) {
			PositionsByAccount::<T>::mutate(account, |p| {
				p.get_or_insert_with(|| Self::new_position(account)).upstream = upstream
			});
		}

		/// Replace an affected Bitcoin securitization contribution in this owner's upstream.
		/// Checked arithmetic prevents drift; a failed replacement leaves the aggregate unchanged.
		fn bitcoin_position_updated(
			account: &T::AccountId,
			vault: VaultId,
			previous: BitcoinLockPosition<T::Balance>,
			position: BitcoinLockPosition<T::Balance>,
		) -> DispatchResult {
			PositionsByAccount::<T>::try_mutate_exists(account, |record| -> DispatchResult {
				Self::bind_upstream_if_created(account, vault, record);
				let Some(upstream) = record
					.as_mut()
					.and_then(|p| p.upstream.as_mut())
					.filter(|p| p.vault_id == vault)
				else {
					return Ok(());
				};
				upstream.bitcoin_securitization = upstream
					.bitcoin_securitization
					.checked_sub(&previous.activated_securitization)
					.ok_or(ArithmeticError::Underflow)?
					.checked_add(&position.activated_securitization)
					.ok_or(ArithmeticError::Overflow)?;
				upstream.bitcoin_allocated_securitization = upstream
					.bitcoin_allocated_securitization
					.checked_sub(&previous.allocated_securitization)
					.ok_or(ArithmeticError::Underflow)?
					.checked_add(&position.allocated_securitization)
					.ok_or(ArithmeticError::Overflow)?;
				Ok(())
			})
		}

		/// Replace one active vault lot's principal in the account total and, when applicable, its
		/// upstream subset. Releasing lots contribute zero; flexible displacement retains
		/// principal.
		fn bond_position_updated(
			account: &T::AccountId,
			vault: VaultId,
			previous: T::Balance,
			principal: T::Balance,
		) -> DispatchResult {
			PositionsByAccount::<T>::try_mutate(account, |record| -> DispatchResult {
				Self::bind_upstream_if_created(account, vault, record);
				let p = record.get_or_insert_with(|| Self::new_position(account));
				p.bond_principal = p
					.bond_principal
					.checked_sub(&previous)
					.ok_or(ArithmeticError::Underflow)?
					.checked_add(&principal)
					.ok_or(ArithmeticError::Overflow)?;
				if let Some(upstream) = p.upstream.as_mut().filter(|p| p.vault_id == vault) {
					upstream.bond_principal = upstream
						.bond_principal
						.checked_sub(&previous)
						.ok_or(ArithmeticError::Underflow)?
						.checked_add(&principal)
						.ok_or(ArithmeticError::Overflow)?;
				}
				Ok(())
			})
		}
	}

	impl<T: Config> Pallet<T> {
		pub fn account_id() -> T::AccountId {
			T::PalletId::get().into_account_truncating()
		}

		pub(crate) fn settle_account_indexes(account: &T::AccountId) -> DispatchResult {
			PositionsByAccount::<T>::try_mutate_exists(account, |record| {
				if let Some(position) = record {
					Self::settle_indexes(account, position, T::MaxEarningChangesPerCall::get())?;
				}
				Ok(())
			})
		}

		/// Settle only this account on Collect or a source change; frame hooks never call this.
		fn settle_indexes(
			account: &T::AccountId,
			position: &mut Position<T::Balance>,
			max_changes: u32,
		) -> DispatchResult {
			let state = EarningsIndexes::<T>::get();

			for _ in 0..max_changes {
				let Some(frame) = position.earning_positions.next_change_frame else { break };
				if state
					.last_processed_frame
					.is_none_or(|processed| processed < frame.saturating_sub(1))
				{
					break
				}

				let boundary = EarningsIndexesAtFrameStart::<T>::get(frame)
					.and_then(|value| value.values)
					.ok_or(Error::<T>::MissingEarningsBoundary)?;
				Self::settle_to(position, boundary);

				let change = EarningPositionChanges::<T>::take(account, frame)
					.ok_or(Error::<T>::MissingEarningsBoundary)?;
				position.earning_positions.bonds.quantity = change.quantities.bonds;
				position.earning_positions.stakes.quantity = change.quantities.stakes;
				position.earning_positions.bitcoin_liquidity.quantity =
					change.quantities.fission_liquidity.into();
				position.earning_positions.next_change_frame = change.next_frame;
				if change.next_frame.is_none() {
					position.earning_positions.last_change_frame = None;
				}
				Self::release_earnings_boundary(frame)?;
			}

			let has_ready_change =
				position.earning_positions.next_change_frame.is_some_and(|frame| {
					state
						.last_processed_frame
						.is_some_and(|processed| processed >= frame.saturating_sub(1))
				});
			if !has_ready_change {
				Self::settle_to(position, state.values);
			}
			Ok(())
		}

		fn settle_to(position: &mut Position<T::Balance>, values: EarningsIndexValues) {
			let bonds = position.earning_positions.bonds.settle(values.bonds);
			let stakes = position.earning_positions.stakes.settle(values.stakes);
			let bitcoin =
				position.earning_positions.bitcoin_liquidity.settle(values.bitcoin_liquidity);
			position.collect_accrued.saturating_accrue(&CollectAmounts {
				bond_earnings: bonds.into(),
				stake_earnings: stakes.into(),
				bitcoin_earnings: bitcoin.into(),
				..Default::default()
			});
		}

		/// Record this account's next-frame quantity when its source position changes.
		fn schedule_earning_change(
			account: &T::AccountId,
			position: &mut Position<T::Balance>,
		) -> DispatchResult {
			let current = T::MiningFrameTransitionProvider::get_current_frame_id();
			if current < EarningsIndexes::<T>::get().start_frame {
				position.earning_positions.bonds.quantity = position.quantities.bonds;
				position.earning_positions.stakes.quantity = position.quantities.stakes;
				position.earning_positions.bitcoin_liquidity.quantity =
					position.quantities.fission_liquidity.into();
				return Ok(())
			}

			let frame = current.saturating_add(1);
			let tail = position.earning_positions.last_change_frame;
			if tail == Some(frame) {
				EarningPositionChanges::<T>::try_mutate(
					account,
					frame,
					|record| -> DispatchResult {
						let change = record.as_mut().ok_or(Error::<T>::MissingEarningsBoundary)?;
						change.quantities = position.quantities;
						Ok(())
					},
				)?;
				return Ok(())
			}

			if let Some(previous) = tail {
				ensure!(previous < frame, Error::<T>::EarningsFrameOutOfOrder);
				EarningPositionChanges::<T>::try_mutate(
					account,
					previous,
					|record| -> DispatchResult {
						let change = record.as_mut().ok_or(Error::<T>::MissingEarningsBoundary)?;
						change.next_frame = Some(frame);
						Ok(())
					},
				)?;
			} else {
				position.earning_positions.next_change_frame = Some(frame);
			}

			EarningsIndexesAtFrameStart::<T>::mutate(frame, |record| {
				let boundary = record.get_or_insert_with(FrameEarningsIndexes::default);
				boundary.pending_account_count = boundary.pending_account_count.saturating_add(1);
			});

			EarningPositionChanges::<T>::insert(
				account,
				frame,
				EarningPositionChange { quantities: position.quantities, next_frame: None },
			);
			position.earning_positions.last_change_frame = Some(frame);
			Ok(())
		}

		fn release_earnings_boundary(frame: FrameId) -> DispatchResult {
			EarningsIndexesAtFrameStart::<T>::try_mutate_exists(frame, |record| -> DispatchResult {
				let boundary = record.as_mut().ok_or(Error::<T>::MissingEarningsBoundary)?;
				boundary.pending_account_count = boundary.pending_account_count.saturating_sub(1);
				if boundary.pending_account_count == 0 {
					*record = None;
				}
				Ok(())
			})
		}

		/// Endow the currency minimum once as system setup, outside earnings and reserve budgets.
		pub(crate) fn seed_custody() -> DispatchResult {
			let account = Self::account_id();
			let missing =
				T::Currency::minimum_balance().saturating_sub(T::Currency::balance(&account));
			if !missing.is_zero() {
				T::Currency::mint_into(&account, missing)?;
			}
			let missing = T::OwnershipCurrency::minimum_balance()
				.saturating_sub(T::OwnershipCurrency::balance(&account));
			if !missing.is_zero() {
				T::OwnershipCurrency::mint_into(&account, missing)?;
			}
			Ok(())
		}

		/// Projects settlement without storage writes; release the returned price reference only
		/// after saving the position. Provider getters discard it and remain read-only.
		fn settle_pending_mining_rewards(
			position: &mut Position<T::Balance>,
			current_frame: FrameId,
		) -> Option<FrameId> {
			let pending = position.pending_mining_rewards.as_ref()?;
			if pending.frame_id >= current_frame {
				return None
			}
			let mut value = position.mining_micronot_value_in_microgons;
			let mut settled_frame = None;
			if !pending.micronots.is_zero() {
				settled_frame = Some(pending.frame_id);
				let price = MiningArgonotPriceByFrame::<T>::get(pending.frame_id)
					.and_then(|record| record.microgons_per_argonot)
					.or_else(|| {
						T::PriceProvider::get_average_microgons_per_argonot(pending.frame_id)
					});
				value = value.and_then(|total| {
					let amount = Self::micronot_value(pending.micronots, price?)?;
					total.checked_add(&amount)
				});
			}

			position.collect_accrued.mining_earnings.saturating_accrue(pending.microgons);
			position.collect_accrued.mining_micronots.saturating_accrue(pending.micronots);
			position.mining_micronot_value_in_microgons = value;
			position.pending_mining_rewards = None;
			settled_frame
		}

		fn release_mining_argonot_frame(frame: FrameId) {
			MiningArgonotPriceByFrame::<T>::mutate_exists(frame, |record| {
				if let Some(frame) = record {
					frame.pending_accounts.saturating_reduce(1);
					if frame.pending_accounts == 0 {
						*record = None;
					}
				}
			});
		}

		pub(crate) fn micronot_value(
			micronots: T::Balance,
			microgons_per_argonot: T::Balance,
		) -> Option<T::Balance> {
			let price = FixedU128::checked_from_rational::<u128, u128>(
				microgons_per_argonot.into(),
				MICROGONS_PER_ARGON,
			)?;
			price.checked_mul_int::<u128>(micronots.into()).map(Into::into)
		}

		fn settle_mining_mints(position: &mut Position<T::Balance>) -> DispatchResult {
			let index = MiningMintIndex::<T>::get().microgons_per_seat;
			let amount = index
				.checked_sub(&position.mining_mint_checkpoint)
				.ok_or(ArithmeticError::Underflow)?
				.checked_mul(&u128::from(position.mining_seats).into())
				.ok_or(ArithmeticError::Overflow)?;
			position.collect_accrued.mining_mints = position
				.collect_accrued
				.mining_mints
				.checked_add(&amount)
				.ok_or(ArithmeticError::Overflow)?;
			position.mining_mint_checkpoint = index;
			Ok(())
		}

		fn new_position(account: &T::AccountId) -> Position<T::Balance> {
			frame_system::Pallet::<T>::inc_providers(account);
			let mut position = Position {
				mining_mint_checkpoint: MiningMintIndex::<T>::get().microgons_per_seat,
				mining_micronot_value_in_microgons: Some(T::Balance::zero()),
				..Default::default()
			};
			let values = EarningsIndexes::<T>::get().values;
			position.earning_positions.bonds.checkpoint.index = values.bonds;
			position.earning_positions.stakes.checkpoint.index = values.stakes;
			position.earning_positions.bitcoin_liquidity.checkpoint.index =
				values.bitcoin_liquidity;
			position
		}

		/// An invite can predate its upstream's vault. Bind when that vault first gets a position.
		/// Vault IDs are never reused, so there are no earlier contributions in this newly created
		/// vault to scan. Only the actual linked vault account may own the upstream subset.
		fn bind_upstream_if_created(
			account: &T::AccountId,
			vault: VaultId,
			record: &mut Option<Position<T::Balance>>,
		) {
			if record.as_ref().is_some_and(|p| p.upstream.is_some()) {
				return;
			}
			if let Some((owner, upstream_vault)) =
				T::OperationalAccountProvider::upstream_vault(account) &&
				owner == *account &&
				upstream_vault == vault
			{
				record.get_or_insert_with(|| Self::new_position(account)).upstream =
					Some(UpstreamPosition { vault_id: vault, ..Default::default() });
			}
		}
	}
}

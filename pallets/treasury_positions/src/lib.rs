#![cfg_attr(not(feature = "std"), no_std)]
//! Maintained account and network quantities used by Treasury frame calculations and bond backing.
//! Source pallets own individual vaults, locks, lots, Fissions and custody. This pallet maintains
//! their aggregates and account earnings. Treasury owns frame terms and reward funding.

extern crate alloc;

use alloc::collections::BTreeMap;

pub use argon_primitives::treasury::CollectAmounts;
use argon_primitives::{
	treasury::{
		BitcoinLockPosition, BitcoinLockPositionProvider, CollectPayout, CollectSource,
		EarningsIndexValues, EarningsSettlementProvider, IndexedEarningsPosition,
		NetworkPositionQuantities, PositionQuantities, PositionQuantity, TreasuryPositionProvider,
		TreasuryRewardProvider, UpstreamPosition, VaultEarningsProvider,
	},
	AccountCommitmentBalances, AccountCommitmentsError, AccountCommitmentsProvider,
	BlockRewardAccountsProvider, BurnEventHandler, MiningFrameTransitionProvider,
	MiningFrameTransitionProviderWeightInfo, OperationalAccountProvider,
	OperationalAccountProviderWeightInfo, PriceProvider, TreasuryPoolProvider, VaultId,
	MICROGONS_PER_ARGON,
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
use polkadot_sdk::{
	sp_arithmetic::{helpers_128bit::multiply_by_rational_with_rounding, Rounding},
	sp_runtime::{traits::AccountIdConversion, ArithmeticError},
};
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
		/// Current commitment share, resolved for the owner of the earnings.
		type AccountCommitments: AccountCommitmentsProvider<Self::AccountId, Self::RuntimeCall>;
		/// Burns withheld ARGON and assigns its unissued value to Treasury reserves.
		type RewardReserves: TreasuryRewardProvider<Balance = Self::Balance>;
		/// Vault-owned collection checks and source revenue bookkeeping.
		type VaultEarningsProvider: VaultEarningsProvider<Self::AccountId, Self::Balance>;
		/// Account that holds issued backing for committed collections.
		#[pallet::constant]
		type PalletId: Get<PalletId>;
		/// Maximum ready quantity changes settled by one Collect.
		#[pallet::constant]
		type MaxEarningChangesPerCall: Get<u32>;
		/// Number of earning frames covered by an accepted mining bid.
		type FramesPerMiningTerm: Get<u32>;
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
		/// Block rewards and fees awaiting settlement, indexed by earning frame modulo two.
		/// The block that rotates seats belongs to the closing frame.
		pub pending_mining_rewards: [Option<PendingMiningRewards<Balance>>; 2],
		/// Aggregate accepted ARGON bid cost of this rewards account's active mining seats, in
		/// microgons. Activation adds the full bid; retirement removes it. Principal and return
		/// thresholds remain owned by Account Commitments.
		#[codec(compact)]
		pub mining_cost_basis_microgons: Balance,
		/// Lifetime ARGON value of settled ARGNOT mining rewards, in microgons. Each earning
		/// frame uses its frozen average, falling back to the current quote at settlement. None
		/// records that a frame could not be valued or that the lifetime total overflowed.
		pub mining_micronot_value_in_microgons: Option<Balance>,
		/// Closed-frame mining profit awaiting Collect, in each source's native units.
		/// Any excess in the accrued mining buckets is an unpaid bid recovery, retried on
		/// settlement.
		pub uncollected_mining_profit: MiningProfit<Balance>,
		/// Lifetime rewards withheld from this position. Mining burns are recorded in their
		/// native units, including the ARGONOT burn counter in `mining_micronots`.
		pub withheld: CollectAmounts<Balance>,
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
	pub struct MiningProfit<Balance>
	where
		Balance: Codec + MaxEncodedLen,
	{
		/// ARGON block rewards and fees above the daily bid cost.
		#[codec(compact)]
		pub block_reward_microgons: Balance,
		/// ARGONOT block rewards above the daily bid cost.
		#[codec(compact)]
		pub block_reward_micronots: Balance,
		/// ARGON expansion mints above the daily bid cost.
		#[codec(compact)]
		pub expansion_mint_microgons: Balance,
	}

	#[derive(
		Encode, Decode, DecodeWithMemTracking, Clone, Debug, PartialEq, Eq, TypeInfo, MaxEncodedLen,
	)]
	pub struct FrameMiningMint<Balance>
	where
		Balance: Codec + MaxEncodedLen,
	{
		/// Completed mining frame in which the seats earned this mint.
		#[codec(compact)]
		pub frame_id: FrameId,
		/// ARGON minted for one eligible seat in this frame.
		#[codec(compact)]
		pub microgons_per_seat: Balance,
	}

	/// Per-frame increments of the mining mint index, oldest first. One mining term covers
	/// every active seat through retirement so its bid cost can be applied frame by frame.
	#[pallet::storage]
	pub type MiningMintPerSeatByFrame<T: Config> = StorageValue<
		_,
		BoundedVec<FrameMiningMint<T::Balance>, T::FramesPerMiningTerm>,
		ValueQuery,
	>;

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
		/// Quote in microgons per ARGONOT, frozen when the earning frame closes.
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
		/// More ready indexed changes remain than one call can settle. Collect again before
		/// approving an early withdrawal so its valuation cannot omit earned funds.
		EarningsSettlementIncomplete,
		/// Indexed frames must commit once and in their allocation order.
		EarningsFrameOutOfOrder,
		/// A nonzero indexed allocation requires eligible quantity.
		UnfundedEarnings,
		/// The source tried to expire more vault revenue than its account bucket contains.
		InsufficientVaultEarnings,
		/// The caller and beneficiary do not share a registered operational account.
		NotLinkedAccount,
		/// Expansion mints must be allocated across eligible seats through the mining mint index.
		MiningMintRequiresSeatAllocation,
	}

	#[pallet::hooks]
	impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
		fn integrity_test() {
			assert!(T::FramesPerMiningTerm::get() > 0, "mining bids must cover at least one frame");
		}

		fn on_initialize(_: BlockNumberFor<T>) -> Weight {
			let transition_weight = <T::MiningFrameTransitionProvider as MiningFrameTransitionProvider>::Weights::is_new_frame_started();
			let Some(frame) = T::MiningFrameTransitionProvider::is_new_frame_started() else {
				return transition_weight;
			};
			let completed_frame = frame.saturating_sub(1);
			// Price Index runs before Treasury Positions and finalizes the completed frame first.
			MiningArgonotPriceByFrame::<T>::mutate_exists(completed_frame, |record| {
				let Some(record) = record else { return };

				if record.microgons_per_argonot.is_none() {
					record.microgons_per_argonot = Self::mining_argonot_price(completed_frame);
				}
			});
			transition_weight
				.saturating_add(T::WeightInfo::on_initialize())
				.saturating_add(weights::mining_argonot_price::<T>())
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
		/// Rewards withheld at collection, in the native units of each source.
		RewardsWithheld { account: T::AccountId, amounts: CollectAmounts<T::Balance> },
		/// Source earnings backed in custody, before assignment to individual owners.
		CollectFunded { amounts: CollectAmounts<T::Balance> },
		/// Already backed earnings assigned to the beneficiary.
		CollectAccrued { account: T::AccountId, source: CollectSource, amount: T::Balance },
		/// Funded allocations added to the cumulative bond/stake indexes, once per frame.
		FrameEarningsIndexed { frame_id: FrameId, amounts: CollectAmounts<T::Balance> },
		/// Recovered mining bid cost paid directly to the rewards account at frame settlement.
		MiningInvestmentRecovered { account: T::AccountId, amounts: CollectAmounts<T::Balance> },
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
		pub(crate) fn collect_account_earnings(
			account: &T::AccountId,
			recipient: &T::AccountId,
		) -> DispatchResult {
			T::EarningsSettlementProvider::settle_account(account)?;
			Self::settle_account_indexes(account)?;

			let Some(mut position) = PositionsByAccount::<T>::get(account) else { return Ok(()) };
			let settled_frames = Self::settle_mining_rewards(&mut position)?;
			Self::pay_back_mining_basis(account, &mut position);
			let mut payout = Self::collection_payout(account, &position);
			let mut gross = payout.payable;
			gross.saturating_accrue(&payout.withheld);
			if !T::VaultEarningsProvider::collect_earnings(
				account,
				gross.vault_earnings,
				payout.payable.vault_earnings,
			)? {
				// Leave blocked vault revenue in custody for a later Collect.
				gross.vault_earnings = T::Balance::zero();
				payout.payable.vault_earnings = T::Balance::zero();
				payout.withheld.vault_earnings = T::Balance::zero();
			}

			let amounts = payout.payable;
			let mining_burn = payout
				.withheld
				.mining_earnings
				.checked_add(&payout.withheld.mining_mints)
				.ok_or(ArithmeticError::Overflow)?;
			// These rewards came from mining. Burning custody reduces issuance directly.
			if !mining_burn.is_zero() {
				T::Currency::burn_from(
					&Self::account_id(),
					mining_burn,
					Preservation::Preserve,
					Precision::Exact,
					Fortitude::Force,
				)?;
			}
			if !payout.withheld.mining_micronots.is_zero() {
				T::OwnershipCurrency::burn_from(
					&Self::account_id(),
					payout.withheld.mining_micronots,
					Preservation::Preserve,
					Precision::Exact,
					Fortitude::Force,
				)?;
			}

			let mut reserve_rewards = payout.withheld;
			reserve_rewards.mining_earnings = T::Balance::zero();
			reserve_rewards.mining_mints = T::Balance::zero();
			reserve_rewards.mining_micronots = T::Balance::zero();
			if !reserve_rewards.is_zero() {
				T::RewardReserves::return_withheld_rewards(&reserve_rewards)?;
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
			CollectTotals::<T>::mutate(|totals| {
				totals.collected.saturating_accrue(&amounts);
				totals.withheld.saturating_accrue(&payout.withheld);
			});
			position.collected.saturating_accrue(&amounts);
			position.withheld.saturating_accrue(&payout.withheld);
			position.collect_accrued.saturating_reduce(&gross);
			position.uncollected_mining_profit = MiningProfit::default();
			PositionsByAccount::<T>::insert(account, position);
			for frame in settled_frames.into_iter().flatten() {
				Self::release_mining_argonot_frame(frame);
			}

			if !payout.withheld.is_zero() {
				Self::deposit_event(Event::RewardsWithheld {
					account: account.clone(),
					amounts: payout.withheld,
				});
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

	impl<T: Config> AccountCommitmentsProvider<T::AccountId, T::RuntimeCall> for Pallet<T> {
		type Weights = ProviderWeightAdapter<T>;

		fn non_wallet_balances(
			accounts: &[T::AccountId],
		) -> Result<AccountCommitmentBalances, DispatchError> {
			let mut balances = AccountCommitmentBalances::default();
			for account in accounts {
				balances.microgons.ensure_add_assign(Self::mining_cost_basis(account).into())?;
			}
			Ok(balances)
		}

		fn ensure_principal_exit_allowed(
			accounts: &[T::AccountId],
		) -> Result<(), AccountCommitmentsError> {
			for account in accounts {
				ensure!(
					Self::uncollected_earnings(account)?.is_zero(),
					AccountCommitmentsError::UncollectedEarnings
				);
			}
			Ok(())
		}
	}

	impl<T: Config> TreasuryPositionProvider<T::AccountId, T::Balance> for Pallet<T> {
		type Weights = ProviderWeightAdapter<T>;

		fn uncollected_earnings(
			account: &T::AccountId,
		) -> Result<CollectAmounts<T::Balance>, DispatchError> {
			let position = Self::earnings_snapshot(account)?;
			let mut amounts = position.collect_accrued;
			let (mints, _) = Self::calculate_mining_mints(&position)?;
			amounts.mining_mints.ensure_add_assign(mints)?;

			for pending in position.pending_mining_rewards.into_iter().flatten() {
				amounts.mining_earnings.ensure_add_assign(pending.microgons)?;
				amounts.mining_micronots.ensure_add_assign(pending.micronots)?;
			}
			Ok(amounts)
		}

		fn collection_preview(
			account: &T::AccountId,
		) -> Result<CollectPayout<T::Balance>, DispatchError> {
			let mut position = Self::earnings_snapshot(account)?;
			Self::settle_mining_rewards(&mut position)?;
			Ok(Self::collection_payout(account, &position))
		}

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
			let mut accounts = BTreeMap::<T::AccountId, (u32, u32, T::Balance, T::Balance)>::new();
			for (account, _) in T::BlockRewardAccountsProvider::get_mint_rewards_accounts() {
				accounts.entry(account).or_default();
			}
			let (retired, activated) = T::BlockRewardAccountsProvider::get_mining_seat_changes();
			for (account, bid) in retired {
				let (removed, _, cost, _) = accounts.entry(account).or_default();
				*removed += 1;
				cost.ensure_add_assign(bid.into())?;
			}
			for (account, bid) in activated {
				let (_, added, _, cost) = accounts.entry(account).or_default();
				*added += 1;
				cost.ensure_add_assign(bid.into())?;
			}

			let result = (|| {
				let amount = per_seat
					.checked_mul(&u128::from(seats).into())
					.ok_or(ArithmeticError::Overflow)?;
				let index = state
					.microgons_per_seat
					.checked_add(&per_seat)
					.ok_or(ArithmeticError::Overflow)?;
				Self::fund(CollectSource::MiningMints, amount)?;
				MiningMintPerSeatByFrame::<T>::mutate(|history| {
					let mint = FrameMiningMint { frame_id: frame, microgons_per_seat: per_seat };
					let _ = history.force_insert_keep_right(history.len(), mint);
				});
				state.microgons_per_seat = index;
				Ok(true)
			})();
			// A failed frame is skipped; retrying after seats rotate would reward the wrong miners.
			state.last_processed_frame = Some(frame);
			MiningMintIndex::<T>::put(state);

			// Each rewards account is settled once with its closing-frame seats and bid cost,
			// then receives the combined retirement/activation change.
			for (account, (removed, added, removed_cost, added_cost)) in accounts {
				if let Err(error) =
					Self::mining_seats_changed(&account, removed, added, removed_cost, added_cost)
				{
					log::error!("Failed to settle mining frame for {account:?}: {error:?}");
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
				let position = record.get_or_insert_with(|| Self::new_position(account));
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
				let settled_frames = Self::settle_mining_rewards(position)?;
				Self::pay_back_mining_basis(account, position);
				for frame in settled_frames.into_iter().flatten() {
					Self::release_mining_argonot_frame(frame);
				}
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
			Self::settle_mining_rewards(&mut position).ok()?;
			position.mining_micronot_value_in_microgons
		}

		fn mint_mining_reward(
			account: &T::AccountId,
			source: CollectSource,
			amount: T::Balance,
		) -> DispatchResult {
			ensure!(
				source != CollectSource::MiningMints,
				Error::<T>::MiningMintRequiresSeatAllocation
			);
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

			ensure!(
				source != CollectSource::MiningMints,
				Error::<T>::MiningMintRequiresSeatAllocation
			);
			PositionsByAccount::<T>::try_mutate(account, |record| -> DispatchResult {
				let position = record.get_or_insert_with(|| Self::new_position(account));
				match source {
					CollectSource::MiningEarnings | CollectSource::MiningArgonots => {
						// Fees arrive before MiningSlot rotates the seats and the block subsidy
						// arrives afterwards. Both belong to the frame that produced the block.
						let starting_frame =
							T::MiningFrameTransitionProvider::is_new_frame_started();
						let frame_id = match starting_frame {
							Some(frame) => frame.saturating_sub(1),
							None => T::MiningFrameTransitionProvider::get_current_frame_id(),
						};
						let slot = (frame_id % 2) as usize;
						if position.pending_mining_rewards[slot].as_ref().map(|r| r.frame_id) !=
							Some(frame_id)
						{
							for frame in
								Self::settle_mining_rewards(position)?.into_iter().flatten()
							{
								Self::release_mining_argonot_frame(frame);
							}
						}
						let pending =
							position.pending_mining_rewards[slot].get_or_insert_with(|| {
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
									let record = record.get_or_insert_with(|| MiningArgonotFrame {
										// The closing block can earn the frame's first ARGONOT
										// after on_initialize has already sampled pending frames.
										microgons_per_argonot: starting_frame
											.and_then(|_| Self::mining_argonot_price(frame_id)),
										pending_accounts: 0,
									});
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
				Ok(())
			})?;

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
			let settled_frames = Self::calculate_indexed_earnings(account, position, max_changes)?;
			for frame in settled_frames {
				EarningPositionChanges::<T>::remove(account, frame);
				Self::release_earnings_boundary(frame)?;
			}
			Ok(())
		}

		/// Apply retained index boundaries to a local snapshot. Mutating callers consume the
		/// returned frames only after calculation succeeds; reads leave every boundary intact.
		fn calculate_indexed_earnings(
			account: &T::AccountId,
			position: &mut Position<T::Balance>,
			max_changes: u32,
		) -> Result<Vec<FrameId>, DispatchError> {
			let state = EarningsIndexes::<T>::get();
			let mut settled_frames = Vec::new();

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

				let change = EarningPositionChanges::<T>::get(account, frame)
					.ok_or(Error::<T>::MissingEarningsBoundary)?;
				position.earning_positions.bonds.quantity = change.quantities.bonds;
				position.earning_positions.stakes.quantity = change.quantities.stakes;
				position.earning_positions.bitcoin_liquidity.quantity =
					change.quantities.fission_liquidity.into();
				position.earning_positions.next_change_frame = change.next_frame;
				if change.next_frame.is_none() {
					position.earning_positions.last_change_frame = None;
				}
				settled_frames.push(frame);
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
			Ok(settled_frames)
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

		/// Pay mining bid-cost basis back to the rewards account. A failed payment stays backed in
		/// the position and is retried at its next settlement, without blocking seat rotation.
		fn pay_back_mining_basis(account: &T::AccountId, position: &mut Position<T::Balance>) {
			let profit = &position.uncollected_mining_profit;
			let accrued = &position.collect_accrued;
			let mut recovered = CollectAmounts {
				mining_earnings: accrued
					.mining_earnings
					.saturating_sub(profit.block_reward_microgons),
				mining_mints: accrued.mining_mints.saturating_sub(profit.expansion_mint_microgons),
				mining_micronots: accrued
					.mining_micronots
					.saturating_sub(profit.block_reward_micronots),
				..Default::default()
			};
			let microgons = recovered.total_argons();

			if !microgons.is_zero() &&
				let Err(error) = T::Currency::transfer(
					&Self::account_id(),
					account,
					microgons,
					Preservation::Preserve,
				) {
				log::warn!("Mining ARGON recovery for {account:?} remains unpaid: {error:?}");
				recovered.mining_earnings = T::Balance::zero();
				recovered.mining_mints = T::Balance::zero();
			}

			if !recovered.mining_micronots.is_zero() &&
				let Err(error) = T::OwnershipCurrency::transfer(
					&Self::account_id(),
					account,
					recovered.mining_micronots,
					Preservation::Preserve,
				) {
				log::warn!("Mining ARGONOT recovery for {account:?} remains unpaid: {error:?}");
				recovered.mining_micronots = T::Balance::zero();
			}

			if recovered.is_zero() {
				return
			}

			position.collect_accrued.saturating_reduce(&recovered);
			CollectTotals::<T>::mutate(|totals| {
				// Only the earnings retained in custody remain funded for Collect.
				totals.funded.saturating_reduce(&recovered);
			});
			Self::deposit_event(Event::MiningInvestmentRecovered {
				account: account.clone(),
				amounts: recovered,
			});
		}

		/// Settle each completed frame's block rewards and expansion mint together. Only a caller
		/// saving this position releases the returned price references; previews change no storage.
		fn settle_mining_rewards(
			position: &mut Position<T::Balance>,
		) -> Result<[Option<FrameId>; 2], DispatchError> {
			let (mints, mint) = Self::calculate_mining_mints(position)?;
			let accrued_mints = position.collect_accrued.mining_mints.ensure_add(mints)?;
			let mut price_refs = [None; 2];

			if !mints.is_zero() {
				let seats = u128::from(position.mining_seats).into();
				let mut frame_end_index = mint.microgons_per_seat;
				for frame in MiningMintPerSeatByFrame::<T>::get().iter().rev() {
					if frame_end_index <= position.mining_mint_checkpoint {
						break
					}

					let slot = (frame.frame_id % 2) as usize;
					let rewards = position.pending_mining_rewards[slot]
						.take_if(|rewards| rewards.frame_id == frame.frame_id)
						.unwrap_or(PendingMiningRewards {
							frame_id: frame.frame_id,
							microgons: T::Balance::zero(),
							micronots: T::Balance::zero(),
						});
					if !rewards.micronots.is_zero() {
						price_refs[slot] = Some(rewards.frame_id);
					}
					let frame_mint = frame.microgons_per_seat.saturating_mul(seats);
					Self::settle_mining_frame(position, rewards, frame_mint);
					frame_end_index.saturating_reduce(frame.microgons_per_seat);
				}
			}

			// A failed or zero mint still closes its frame. Older frames have passed their sole
			// mint opportunity, so their remaining direct rewards can also settle.
			let current = T::MiningFrameTransitionProvider::get_current_frame_id();
			let closed = mint.last_processed_frame.max(current.checked_sub(2));
			if let (Some(closed), Some(previous)) = (closed, current.checked_sub(1)) {
				let closed_through = closed.min(previous);
				for (slot, price_ref) in price_refs.iter_mut().enumerate() {
					let Some(rewards) = position.pending_mining_rewards[slot]
						.take_if(|rewards| rewards.frame_id <= closed_through)
					else {
						continue
					};
					if !rewards.micronots.is_zero() {
						*price_ref = Some(rewards.frame_id);
					}
					Self::settle_mining_frame(position, rewards, T::Balance::zero());
				}
			}

			position.collect_accrued.mining_mints = accrued_mints;
			position.mining_mint_checkpoint = mint.microgons_per_seat;
			Ok(price_refs)
		}

		/// Recover this frame's bid cost from ARGON rewards and mints before ARGNOT rewards.
		/// Split profit within each currency proportionally, rounding native token units in
		/// favor of cost recovery.
		fn settle_mining_frame(
			position: &mut Position<T::Balance>,
			rewards: PendingMiningRewards<T::Balance>,
			mints: T::Balance,
		) {
			let argonot_value = if rewards.micronots.is_zero() {
				Some(T::Balance::zero())
			} else {
				let price = MiningArgonotPriceByFrame::<T>::get(rewards.frame_id)
					.and_then(|record| record.microgons_per_argonot)
					.filter(|price| !price.is_zero())
					.or_else(|| Self::mining_argonot_price(rewards.frame_id));
				let value = price.and_then(|price| Self::micronot_value(rewards.micronots, price));
				position.mining_micronot_value_in_microgons = position
					.mining_micronot_value_in_microgons
					.and_then(|total| total.checked_add(&value?));
				value
			};

			let argon_value: u128 = rewards.microgons.saturating_add(mints).into();
			let cost: u128 = Self::mining_frame_cost(position).into();
			let argon_profit_share = if cost == 0 {
				FixedU128::one()
			} else if argon_value == 0 {
				FixedU128::zero()
			} else {
				FixedU128::from_rational(argon_value.saturating_sub(cost), argon_value)
			};
			let profit = |amount: T::Balance, share: FixedU128| -> T::Balance {
				let units: u128 = amount.into();
				share.saturating_mul_int(units).into()
			};

			position
				.uncollected_mining_profit
				.block_reward_microgons
				.saturating_accrue(profit(rewards.microgons, argon_profit_share));
			position
				.uncollected_mining_profit
				.expansion_mint_microgons
				.saturating_accrue(profit(mints, argon_profit_share));

			let unpaid_cost = cost.saturating_sub(argon_value);
			let argonot_profit_share = if unpaid_cost == 0 {
				FixedU128::one()
			} else if let Some(value) = argonot_value.filter(|value| !value.is_zero()) {
				let value: u128 = value.into();
				FixedU128::from_rational(value.saturating_sub(unpaid_cost), value)
			} else {
				// Without a quote, retain the existing recovery-first treatment of ARGNOT.
				FixedU128::zero()
			};
			position
				.uncollected_mining_profit
				.block_reward_micronots
				.saturating_accrue(profit(rewards.micronots, argonot_profit_share));
			position.collect_accrued.mining_earnings.saturating_accrue(rewards.microgons);
			position.collect_accrued.mining_micronots.saturating_accrue(rewards.micronots);
		}

		fn mining_argonot_price(frame: FrameId) -> Option<T::Balance> {
			T::PriceProvider::get_average_microgons_per_argonot(frame)
				.filter(|price| !price.is_zero())
				.or_else(|| {
					T::PriceProvider::get_microgons_per_argonot().filter(|price| !price.is_zero())
				})
		}

		fn mining_frame_cost(position: &Position<T::Balance>) -> T::Balance {
			let bid_in_microgons: u128 = position.mining_cost_basis_microgons.into();
			(bid_in_microgons / u128::from(T::FramesPerMiningTerm::get().max(1))).into()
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
			multiply_by_rational_with_rounding(
				micronots.into(),
				microgons_per_argonot.into(),
				MICROGONS_PER_ARGON,
				Rounding::Down,
			)
			.map(Into::into)
		}

		/// Read the unassigned mining mint amount and its index without advancing the checkpoint.
		fn calculate_mining_mints(
			position: &Position<T::Balance>,
		) -> Result<(T::Balance, MiningMintIndexState<T::Balance>), DispatchError> {
			let mint = MiningMintIndex::<T>::get();
			let amount = mint
				.microgons_per_seat
				.checked_sub(&position.mining_mint_checkpoint)
				.ok_or(ArithmeticError::Underflow)?
				.checked_mul(&u128::from(position.mining_seats).into())
				.ok_or(ArithmeticError::Overflow)?;
			Ok((amount, mint))
		}

		/// Calculate the same gross earnings for read-only value and collection previews.
		fn earnings_snapshot(
			account: &T::AccountId,
		) -> Result<Position<T::Balance>, DispatchError> {
			let mut position = PositionsByAccount::<T>::get(account).unwrap_or_default();
			Self::calculate_indexed_earnings(
				account,
				&mut position,
				T::MaxEarningChangesPerCall::get(),
			)?;

			if let Some(next) = position.earning_positions.next_change_frame &&
				let Some(processed) = EarningsIndexes::<T>::get().last_processed_frame
			{
				ensure!(
					next > processed.saturating_add(1),
					Error::<T>::EarningsSettlementIncomplete
				);
			}

			let mut amounts = position.collect_accrued;

			let pool_earnings = T::EarningsSettlementProvider::uncollected_earnings(account)?;
			amounts.stabilizer_pool_earnings = amounts
				.stabilizer_pool_earnings
				.checked_add(&pool_earnings.into())
				.ok_or(ArithmeticError::Overflow)?;

			position.collect_accrued = amounts;
			Ok(position)
		}

		/// Apply the current commitment share only to earnings. Unpaid bid recovery is never
		/// collected or withheld; frame settlement pays it directly to the mining account.
		fn collection_payout(
			account: &T::AccountId,
			position: &Position<T::Balance>,
		) -> CollectPayout<T::Balance> {
			let mut gross = position.collect_accrued;
			let profit = &position.uncollected_mining_profit;
			gross.mining_earnings = profit.block_reward_microgons;
			gross.mining_micronots = profit.block_reward_micronots;
			gross.mining_mints = profit.expansion_mint_microgons;

			let share = T::AccountCommitments::reward_share(account);
			let mut payable = gross;
			for amount in [
				&mut payable.bond_earnings,
				&mut payable.stake_earnings,
				&mut payable.bitcoin_earnings,
				&mut payable.stabilizer_pool_earnings,
				&mut payable.stabilizer_buy_earnings,
				&mut payable.liquid_repayment_earnings,
				&mut payable.vault_earnings,
				&mut payable.mining_earnings,
				&mut payable.mining_micronots,
				&mut payable.mining_mints,
			] {
				*amount = share.mul_floor((*amount).into()).into();
			}

			let mut withheld = gross;
			withheld.saturating_reduce(&payable);
			CollectPayout { payable, withheld }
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

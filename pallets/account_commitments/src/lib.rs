#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub use argon_primitives::AssetKind;
use argon_primitives::{
	AccountCommitmentsError, AccountCommitmentsProvider, AccountSecurityProvider,
	AccountSecurityProviderWeightInfo, BlockSealAuthorityId, BurnEventHandler,
	GatewayTransferObserver, LocalchainTransferObserver, OnNewSlot, OperationalAccountProvider,
	OperationalAccountProviderWeightInfo, OperationalRegistrationHook,
	OperationalRegistrationHookWeightInfo, PriceProvider, TransferToLocalchainId,
	MICROGONS_PER_ARGON,
};
use core::cmp::Reverse;
pub use pallet::*;
use pallet_prelude::*;
use polkadot_sdk::{
	frame_support::traits::IsSubType,
	pallet_balances::{Call as BalancesCall, Config as BalancesConfig, Pallet as BalancesPallet},
	sp_arithmetic::{
		helpers_128bit::multiply_by_rational_with_rounding,
		traits::{EnsureAdd, EnsureAddAssign, EnsureSub, EnsureSubAssign},
		Rounding,
	},
	sp_runtime::{traits::StaticLookup, ArithmeticError},
};

pub mod migrations;
pub mod tx_extension;
mod withdrawals;
pub use withdrawals::{PendingWithdrawal, WithdrawalTransferId};
pub mod weights;

pub use weights::WeightInfo;
use weights::{OperatorWeights, WalletWeights};

#[derive(
	Clone,
	Copy,
	Default,
	Debug,
	PartialEq,
	Eq,
	Encode,
	Decode,
	DecodeWithMemTracking,
	MaxEncodedLen,
	TypeInfo,
)]
pub enum ProgramStatus {
	/// Commitments do not restrict transfers or reduce rewards before Root activates the program.
	#[default]
	Inactive,
	/// Account notice and reward-share rules apply until the fixed circulation threshold is
	/// reached.
	Active,
	/// The fixed circulation threshold was reached; this state never becomes active again.
	Ended,
}

#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

#[frame_support::pallet]
pub mod pallet {
	use super::*;

	const STORAGE_VERSION: StorageVersion = StorageVersion::new(2);

	#[pallet::pallet]
	#[pallet::storage_version(STORAGE_VERSION)]
	pub struct Pallet<T>(_);

	#[pallet::config]
	pub trait Config: polkadot_sdk::frame_system::Config {
		/// Native ARGON issuance, in microgons.
		type Argon: MutateHold<Self::AccountId, Balance = Balance, Reason = Self::RuntimeHoldReason>
			+ Mutate<Self::AccountId>
			+ WalletWithdrawalAmount<Self::AccountId, Self::RuntimeCall>;

		/// Native ARGONOT loose balances and withdrawal holds, in micronots.
		type Argonot: MutateHold<Self::AccountId, Balance = Balance, Reason = Self::RuntimeHoldReason>
			+ Mutate<Self::AccountId>
			+ WalletWithdrawalAmount<Self::AccountId, Self::RuntimeCall>;
		type RuntimeHoldReason: From<HoldReason>;

		/// Mining frame used to count down a pending change.
		type CurrentFrame: Get<FrameId>;

		/// Completed-frame ARGONOT averages, in microgons per whole ARGONOT.
		type PriceProvider: PriceProvider<Balance>;

		/// Resolves the default wallet for linked accounts. Standalone wallets own their terms.
		type AccountSecurity: AccountSecurityProvider<Self::AccountId>;

		/// Identifies registered operator wallets whose financial group must retain a one-year
		/// commitment.
		type OperationalAccounts: OperationalAccountProvider<Self::AccountId>;

		/// Fund owners report valuation adjustments and principal-exit blockers.
		type AccountCommitments: AccountCommitmentsProvider<Self::AccountId, Self::RuntimeCall>;

		/// Notify issuance accounting after the approved ARGON burn succeeds.
		type BurnEventHandler: BurnEventHandler<Balance>;

		/// Maximum historical account contributions processed in one Root call.
		#[pallet::constant]
		type MaxInvestmentImports: Get<u32>;

		/// Maximum queued and in-flight withdrawal notice entries owned by one wallet.
		#[pallet::constant]
		type MaxWithdrawalNotices: Get<u32>;

		/// Longest rolling notice, in mining frames.
		#[pallet::constant]
		type MaxNoticeFrames: Get<FrameId>;

		/// Frame-opening ARGON issuance, in microgons, that permanently ends commitments.
		#[pallet::constant]
		type ProgramExitCirculation: Get<Balance>;

		type WeightInfo: WeightInfo;
	}

	/// Rolling commitment and investment principal of the group.
	#[pallet::storage]
	pub type CommitmentsByDefaultAccount<T: Config> = StorageMap<
		_,
		Blake2_128Concat,
		T::AccountId,
		AccountCommitment<BlockNumberFor<T>>,
		ValueQuery,
	>;

	/// Default earliest covered block for accounts without an individual history marker.
	/// Initialized at the first live block, or zero at genesis. Root clears it after the backfill.
	#[pallet::storage]
	pub type InvestmentHistoryBackfilledToBlock<T: Config> = StorageValue<_, BlockNumberFor<T>>;

	/// Root enables the program once; reaching 1T ARGON at a frame boundary ends it permanently.
	/// Investment accounting continues in every state.
	#[pallet::storage]
	pub type ProgramState<T: Config> = StorageValue<_, ProgramStatus, ValueQuery>;

	#[pallet::genesis_config]
	#[derive(frame_support::DefaultNoBound)]
	pub struct GenesisConfig<T: Config> {
		#[serde(skip)]
		pub _phantom: PhantomData<T>,
	}

	#[pallet::genesis_build]
	impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
		fn build(&self) {
			InvestmentHistoryBackfilledToBlock::<T>::put(BlockNumberFor::<T>::zero());
		}
	}

	/// Withdrawable tokens and their reserved principal value, by wallet, asset and maturity frame.
	#[pallet::storage]
	pub type WithdrawableFundsByAccountAndMaturityFrame<T: Config> = StorageDoubleMap<
		_,
		Blake2_128Concat,
		T::AccountId,
		Twox64Concat,
		(AssetKind, FrameId),
		WithdrawableFunds,
		OptionQuery,
	>;

	/// Notice entries still queued or reserved by an asynchronous withdrawal.
	#[pallet::storage]
	pub type WithdrawalNoticeSlotsByAccount<T: Config> =
		StorageMap<_, Blake2_128Concat, T::AccountId, u32, ValueQuery>;

	/// Withdrawable funds and investment value reserved by an unresolved transfer.
	#[pallet::storage]
	pub type PendingWithdrawalsByTransferId<T: Config> =
		StorageMap<_, Blake2_128Concat, WithdrawalTransferId, PendingWithdrawal<T>>;

	/// Temporary attribution supplied to the transfer's request callback during the same dispatch.
	/// Cleared before the dispatch commits; failures roll it back with the transfer.
	#[pallet::storage]
	pub type TempWithdrawalInProgress<T: Config> = StorageValue<_, PendingWithdrawal<T>>;

	#[pallet::composite_enum]
	pub enum HoldReason {
		/// ARGON or ARGONOT set aside in the withdrawable balance, including funds serving notice.
		WithdrawableFunds,
	}

	#[pallet::extra_constants]
	impl<T: Config> Pallet<T> {
		/// Ordinary reward share for a wallet without an effective commitment.
		pub fn base_reward_share() -> Permill {
			Permill::from_percent(50)
		}

		/// Daily rolling notice required for full treasury returns, independent of Bitcoin payouts.
		pub fn treasury_full_reward_notice_frames() -> FrameId {
			90
		}
	}

	#[pallet::event]
	#[pallet::generate_deposit(pub(super) fn deposit_event)]
	pub enum Event<T: Config> {
		/// The default account selected a new rolling commitment or gave notice.
		CommitmentChanged { default_account: T::AccountId, commitment: Option<Commitment> },
		/// The wallet set aside tokens in its withdrawable balance.
		WithdrawableFundsReserved {
			account: T::AccountId,
			asset: AssetKind,
			amount: Balance,
			/// First mining frame when the wallet can send these funds under its current terms.
			matures_at_frame: FrameId,
		},
		/// The wallet moved tokens out of its withdrawable balance and back under its current
		/// terms.
		WithdrawableFundsCommitted {
			account: T::AccountId,
			asset: AssetKind,
			amount: Balance,
			/// Principal returned to the group's commitment, in microgons.
			investment_in_microgons: Balance,
		},
		/// The requested native or asynchronous payment was dispatched; settlement records its
		/// outflow.
		Withdrawn { account: T::AccountId, asset: AssetKind, amount: Balance },
		/// The wallet explicitly burned earnings and reserved an immediately eligible withdrawal.
		PrincipalExitApproved {
			/// Wallet whose loose funds paid the burn and now own the approved withdrawal.
			account: T::AccountId,
			/// Native currency of the approved withdrawal.
			asset: AssetKind,
			/// Reserved withdrawal tokens in the currency's native micro-units.
			amount: Balance,
			/// Group investment before approval, in ARGON microgons; the ratio's denominator.
			investment_in_microgons: Balance,
			/// Non-exempt group value before approval, excluding prior approved withdrawals.
			/// Includes wallet holdings, active seat bid costs and the unpaid activation grant, in
			/// microgons.
			account_value_in_microgons: Balance,
			/// Explicitly approved ARGON burn, in microgons.
			burn_argons: Balance,
			/// Explicitly approved ARGONOT burn, in micronots.
			burn_argonots: Balance,
		},
		/// Result for one historical contribution. Already backfilled accounts succeed without a
		/// second credit.
		InvestmentHistoryImportResult { account: T::AccountId, result: DispatchResult },
		/// Root finished the one-time backfill. New accounts now default to complete history.
		InvestmentHistoryBackfillCompleted,
		/// Root enabled enrollment and notice-based reward shares until the program ends.
		Activated,
		/// Frame-opening circulation reached 1T ARGON; commitments cannot become binding again.
		ProgramEnded,
	}

	#[pallet::error]
	pub enum Error<T> {
		/// Only the group's default wallet can bind the linked accounts.
		NotDefaultAccount,
		/// Rolling notice must be positive and within the runtime's maximum.
		InvalidNotice,
		/// The program reached its fixed circulation threshold and cannot enroll commitments
		/// again.
		ProgramEnded,
		/// A joining wallet is a registered operator or still has an active standalone commitment.
		/// Registered operators also cannot depart a financial group before the program ends.
		AccountAlreadyCommitted,
		/// A withdrawal notice requires a currently binding account commitment.
		NoActiveCommitment,
		/// A notice or transfer must move a positive amount.
		ZeroAmount,
		/// The wallet has insufficient withdrawable funds of this asset for the requested
		/// operation.
		InsufficientNotice,
		/// Only a supported native payment, localchain deposit or bridge transfer can consume
		/// withdrawal entitlement.
		UnsupportedWithdrawal,
		/// Queued notices and pending withdrawals have reached the wallet's configured limit.
		TooManyWithdrawalNotices,
		/// No positive completed-frame average can value an ARGONOT movement.
		MissingArgonotPrice,
		/// The group's historical opening investment has not been verified and imported yet.
		InvestmentHistoryIncomplete,
		/// An early withdrawal exceeds the group's remaining investment or has no investment
		/// value.
		InsufficientInvestment,
		/// The explicitly approved burn is smaller than this withdrawal's share of net earnings.
		InsufficientForfeiture,
		/// A group wallet funded a mining bid in an auction that has not settled.
		OutstandingMiningBid,
		/// A fee wallet has more than free ED dust, held funds, notices or unresolved activity.
		WalletNotEmpty,
		/// A group wallet has earnings to collect, including rewards awaiting frame close.
		UncollectedEarnings,
		/// The imported range differs from the account's earliest covered block.
		InvalidInvestmentHistoryRange,
		/// Commitment enrollment is unavailable until Root activates the program.
		NotActivated,
		/// The program is already active or permanently ended, so Root cannot activate it.
		AlreadyActivated,
		/// Registered operators must retain the maximum rolling notice and cannot opt out.
		OperatorCommitmentRequired,
	}

	#[pallet::hooks]
	impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
		fn on_initialize(block_number: BlockNumberFor<T>) -> Weight {
			if InvestmentHistoryBackfilledToBlock::<T>::exists() {
				return T::DbWeight::get().reads(1)
			}

			InvestmentHistoryBackfilledToBlock::<T>::put(block_number);
			T::DbWeight::get().reads_writes(1, 1)
		}

		fn integrity_test() {
			assert!(T::MaxNoticeFrames::get() > 0, "maximum notice must be positive");
			assert!(
				T::ProgramExitCirculation::get() > 0,
				"program exit circulation must be positive"
			);
		}
	}

	#[pallet::call]
	impl<T: Config> Pallet<T> {
		/// Set terms for a standalone wallet or, when signed by its default wallet, a linked group.
		/// A shorter notice or opt-out serves the effective notice.
		#[pallet::call_index(0)]
		#[pallet::weight(weights::set_commitment::<T>(*terms))]
		pub fn set_commitment(
			origin: OriginFor<T>,
			terms: Option<CommitmentTerms>,
		) -> DispatchResult {
			let account = ensure_signed(origin)?;
			match ProgramState::<T>::get() {
				ProgramStatus::Inactive => return Err(Error::<T>::NotActivated.into()),
				ProgramStatus::Ended => return Err(Error::<T>::ProgramEnded.into()),
				ProgramStatus::Active => {},
			}

			let default_account = T::AccountSecurity::default_account(&account);
			ensure!(account == default_account, Error::<T>::NotDefaultAccount);
			Self::ensure_investment_history_complete(&default_account)?;
			if let Some(terms) = terms {
				ensure!(
					(1..=T::MaxNoticeFrames::get()).contains(&terms.notice_frames),
					Error::<T>::InvalidNotice
				);
			}
			if terms != Some(CommitmentTerms { notice_frames: T::MaxNoticeFrames::get() }) {
				let members = T::AccountSecurity::linked_accounts(&default_account);
				ensure!(
					!members
						.iter()
						.any(|member| T::OperationalAccounts::operational_account(member).is_some()),
					Error::<T>::OperatorCommitmentRequired
				);
			}
			if terms.is_some() {
				T::AccountSecurity::register_account_group(&default_account)?;
			}

			let frame = T::CurrentFrame::get();
			let mut account_record = CommitmentsByDefaultAccount::<T>::get(&default_account);
			let existing = account_record.commitment;
			let active_terms =
				existing.and_then(|record| Self::active_terms_at_frame(record, frame));

			// A wallet without active terms can enroll immediately or clear its old record.
			let mut commitment = terms.map(|initial| Commitment {
				initial,
				changed_at_frame: frame,
				change: Change::Rolling,
			});
			if let Some(active) = active_terms {
				if let Some(pending) =
					existing.filter(|record| record.change == Change::Replace(terms))
				{
					// Preserve the notice already served for this request.
					commitment = Some(pending);
				} else if let Some(next) = &mut commitment {
					let requested = next.initial;
					if requested.notice_frames < active.notice_frames {
						next.initial.notice_frames = active.notice_frames;
						next.change = Change::Shorten { notice_frames: requested.notice_frames };
					}
				} else {
					commitment = Some(Commitment {
						initial: active,
						changed_at_frame: frame,
						change: Change::Replace(None),
					});
				}
			}

			account_record.commitment = commitment;
			if account_record == AccountCommitment::default() {
				CommitmentsByDefaultAccount::<T>::remove(&default_account);
			} else {
				CommitmentsByDefaultAccount::<T>::insert(&default_account, account_record);
			}

			Self::deposit_event(Event::CommitmentChanged { default_account, commitment });

			Ok(())
		}

		/// Move loose tokens into the wallet's withdrawable balance and start the notice period.
		/// Their value draws down remaining principal first. The wallet chooses where to send them
		/// when the notice matures.
		#[pallet::call_index(1)]
		#[pallet::weight(weights::request_withdrawable_funds::<T>())]
		pub fn request_withdrawable_funds(
			origin: OriginFor<T>,
			asset: AssetKind,
			#[pallet::compact] amount: Balance,
		) -> DispatchResult {
			let account = ensure_signed(origin)?;
			ensure!(amount > 0, Error::<T>::ZeroAmount);
			let terms = Self::active_commitment(&account).ok_or(Error::<T>::NoActiveCommitment)?;
			let matures_at_frame = T::CurrentFrame::get().ensure_add(terms.notice_frames)?;

			ensure!(amount <= Self::loose_balance(&account, asset), TokenError::FundsUnavailable);
			let default = T::AccountSecurity::default_account(&account);
			let value_in_microgons = Self::investment_value(asset, amount, Rounding::Up)?;
			Self::reserve_withdrawable_funds(
				&account,
				&default,
				asset,
				matures_at_frame,
				WithdrawableFunds { amount, value_in_microgons },
			)
		}

		/// Return tokens from the withdrawable balance to the wallet under any current terms. Use
		/// later maturities first so funds already available to send stay available as long as
		/// possible.
		#[pallet::call_index(2)]
		#[pallet::weight(weights::commit_withdrawable_funds::<T>(T::MaxWithdrawalNotices::get()))]
		pub fn commit_withdrawable_funds(
			origin: OriginFor<T>,
			asset: AssetKind,
			#[pallet::compact] amount: Balance,
		) -> DispatchResult {
			let account = ensure_signed(origin)?;
			ensure!(amount > 0, Error::<T>::ZeroAmount);

			let mut funds_by_maturity_frame: Vec<_> =
				WithdrawableFundsByAccountAndMaturityFrame::<T>::iter_prefix(&account)
					.filter_map(|((currency, maturity_frame), funds)| {
						(currency == asset).then_some((maturity_frame, funds))
					})
					.collect();
			funds_by_maturity_frame
				.sort_unstable_by_key(|(maturity_frame, _)| Reverse(*maturity_frame));

			let mut remaining = amount;
			let mut recommitted_value: Balance = 0;
			let mut removed_slots = 0u32;
			for (maturity_frame, mut funds) in funds_by_maturity_frame {
				let committed = funds.take(remaining.min(funds.amount), Rounding::Down)?;
				recommitted_value.ensure_add_assign(committed.value_in_microgons)?;

				if funds.amount == 0 {
					WithdrawableFundsByAccountAndMaturityFrame::<T>::remove(
						&account,
						(asset, maturity_frame),
					);
					removed_slots.saturating_accrue(1);
				} else {
					WithdrawableFundsByAccountAndMaturityFrame::<T>::insert(
						&account,
						(asset, maturity_frame),
						funds,
					);
				}

				remaining.saturating_reduce(committed.amount);
				if remaining == 0 {
					break
				}
			}
			ensure!(remaining == 0, Error::<T>::InsufficientNotice);

			let reason = HoldReason::WithdrawableFunds.into();
			match asset {
				AssetKind::Argon => T::Argon::release(&reason, &account, amount, Precision::Exact)?,
				AssetKind::Argonot =>
					T::Argonot::release(&reason, &account, amount, Precision::Exact)?,
			};
			// Keep principal reserved for the rest of the account's withdrawable balance.
			let default = T::AccountSecurity::default_account(&account);
			let investment_in_microgons = if recommitted_value > 0 {
				CommitmentsByDefaultAccount::<T>::try_mutate(default, |record| {
					record.release_withdrawal_value(recommitted_value)
				})?
			} else {
				0
			};
			if removed_slots > 0 {
				WithdrawalNoticeSlotsByAccount::<T>::mutate(&account, |count| {
					count.saturating_reduce(removed_slots)
				});
			}

			Self::deposit_event(Event::WithdrawableFundsCommitted {
				account,
				asset,
				amount,
				investment_in_microgons,
			});
			Ok(())
		}

		/// Permanently burn the approved loose earnings and make native-token principal immediately
		/// withdrawable. All group wallets must finish bidding and collect their earnings first.
		/// A later transfer refund or recommitment leaves the burn paid.
		#[pallet::call_index(3)]
		#[pallet::weight(weights::approve_principal_exit::<T>())]
		pub fn approve_principal_exit(
			origin: OriginFor<T>,
			asset: AssetKind,
			#[pallet::compact] amount: Balance,
			#[pallet::compact] burn_argons: Balance,
			#[pallet::compact] burn_argonots: Balance,
		) -> DispatchResult {
			let account = ensure_signed(origin)?;
			ensure!(amount > 0, Error::<T>::ZeroAmount);
			ensure!(Self::active_commitment(&account).is_some(), Error::<T>::NoActiveCommitment);
			let default = T::AccountSecurity::default_account(&account);
			let record = CommitmentsByDefaultAccount::<T>::get(&default);
			Self::ensure_investment_history_complete(&default)?;
			let investment = record.available_investment_in_microgons();
			ensure!(investment > 0, Error::<T>::InsufficientInvestment);
			let released_investment = Self::investment_value(asset, amount, Rounding::Up)?;
			ensure!(released_investment > 0, Error::<T>::InsufficientInvestment);
			ensure!(released_investment <= investment, Error::<T>::InsufficientInvestment);

			let account_value = Self::remaining_account_value(&default)?;
			let net_earnings = account_value.saturating_sub(investment);
			let required_burn = multiply_by_rational_with_rounding(
				released_investment,
				net_earnings,
				investment,
				Rounding::Up,
			)
			.ok_or(ArithmeticError::Overflow)?;
			let burn_value = burn_argons
				.checked_add(Self::investment_value(
					AssetKind::Argonot,
					burn_argonots,
					Rounding::Down,
				)?)
				.ok_or(ArithmeticError::Overflow)?;
			ensure!(burn_value >= required_burn, Error::<T>::InsufficientForfeiture);

			let needed_argons = if asset == AssetKind::Argon {
				amount.checked_add(burn_argons).ok_or(ArithmeticError::Overflow)?
			} else {
				burn_argons
			};
			let needed_argonots = if asset == AssetKind::Argonot {
				amount.checked_add(burn_argonots).ok_or(ArithmeticError::Overflow)?
			} else {
				burn_argonots
			};
			ensure!(
				needed_argons <= Self::loose_balance(&account, AssetKind::Argon),
				TokenError::FundsUnavailable
			);
			ensure!(
				needed_argonots <= Self::loose_balance(&account, AssetKind::Argonot),
				TokenError::FundsUnavailable
			);

			Self::reserve_withdrawable_funds(
				&account,
				&default,
				asset,
				T::CurrentFrame::get(),
				WithdrawableFunds { amount, value_in_microgons: released_investment },
			)?;
			if burn_argons > 0 {
				T::Argon::burn_from(
					&account,
					burn_argons,
					Preservation::Expendable,
					Precision::Exact,
					Fortitude::Polite,
				)?;
				T::BurnEventHandler::on_argon_burn(&burn_argons);
			}
			if burn_argonots > 0 {
				T::Argonot::burn_from(
					&account,
					burn_argonots,
					Preservation::Expendable,
					Precision::Exact,
					Fortitude::Polite,
				)?;
			}
			CommitmentsByDefaultAccount::<T>::mutate(&default, |record| {
				record.forfeited_earnings_in_microgons.saturating_accrue(burn_value);
			});
			Self::deposit_event(Event::PrincipalExitApproved {
				account,
				asset,
				amount,
				investment_in_microgons: investment,
				account_value_in_microgons: account_value,
				burn_argons,
				burn_argonots,
			});
			Ok(())
		}

		/// Add each account's history from genesis up to `history_from_block`, exclusively.
		/// Complete accounts are skipped on retry. A failed entry leaves other entries applied.
		/// Set `complete` only after every historical account has been imported successfully.
		#[pallet::call_index(4)]
		#[pallet::weight(weights::import_investment::<T>(imports.len() as u32))]
		pub fn import_investment(
			origin: OriginFor<T>,
			history_from_block: BlockNumberFor<T>,
			imports: BoundedVec<InvestmentHistoryImport<T::AccountId>, T::MaxInvestmentImports>,
			complete: bool,
		) -> DispatchResult {
			ensure_root(origin)?;
			let default_from_block = InvestmentHistoryBackfilledToBlock::<T>::get()
				.ok_or(Error::<T>::InvestmentHistoryIncomplete)?;
			ensure!(
				default_from_block.is_zero() || history_from_block == default_from_block,
				Error::<T>::InvalidInvestmentHistoryRange
			);

			let mut failed = false;
			for import in imports {
				let default = T::AccountSecurity::default_account(&import.account);
				let result = CommitmentsByDefaultAccount::<T>::try_mutate_exists(
					&default,
					|entry| -> DispatchResult {
						let covered_from = entry
							.as_ref()
							.and_then(|record| record.investment_history_backfilled_to_block)
							.unwrap_or(default_from_block);
						if covered_from.is_zero() {
							return Ok(())
						}

						ensure!(default == import.account, Error::<T>::NotDefaultAccount);
						ensure!(
							covered_from == history_from_block,
							Error::<T>::InvalidInvestmentHistoryRange
						);

						let record = entry.get_or_insert_default();
						record
							.transfer_in_value_in_microgons
							.ensure_add_assign(import.transfer_in_value_in_microgons)?;
						record
							.transfer_out_value_in_microgons
							.ensure_add_assign(import.transfer_out_value_in_microgons)?;
						record.investment_history_backfilled_to_block = Some(Zero::zero());
						Ok(())
					},
				);
				failed |= result.is_err();
				Self::deposit_event(Event::InvestmentHistoryImportResult {
					account: import.account,
					result,
				});
			}

			if complete && !failed {
				InvestmentHistoryBackfilledToBlock::<T>::put(BlockNumberFor::<T>::zero());
				Self::deposit_event(Event::InvestmentHistoryBackfillCompleted);
			}
			Ok(())
		}

		/// Enable commitment enrollment and reward reductions permanently. Until activation,
		/// everyone receives full rewards while investment history continues to accumulate.
		#[pallet::call_index(5)]
		#[pallet::weight(T::WeightInfo::activate())]
		pub fn activate(origin: OriginFor<T>) -> DispatchResult {
			ensure_root(origin)?;
			ensure!(
				ProgramState::<T>::get() == ProgramStatus::Inactive,
				Error::<T>::AlreadyActivated
			);
			if T::Argon::total_issuance() >= T::ProgramExitCirculation::get() {
				ProgramState::<T>::put(ProgramStatus::Ended);
				Self::deposit_event(Event::ProgramEnded);
				return Ok(())
			}

			ProgramState::<T>::put(ProgramStatus::Active);
			Self::deposit_event(Event::Activated);
			Ok(())
		}
	}

	impl<T: Config> Pallet<T> {
		/// Require complete history for the supplied canonical default account.
		pub(crate) fn ensure_investment_history_complete(default: &T::AccountId) -> DispatchResult {
			let record = CommitmentsByDefaultAccount::<T>::get(default);
			let covered_from = record
				.investment_history_backfilled_to_block
				.or_else(InvestmentHistoryBackfilledToBlock::<T>::get)
				.ok_or(Error::<T>::InvestmentHistoryIncomplete)?;
			ensure!(covered_from.is_zero(), Error::<T>::InvestmentHistoryIncomplete);
			Ok(())
		}

		/// Terms binding the actual wallet through its standalone or linked default account.
		/// Inactive and permanently ended programs impose no account notice restrictions.
		pub fn active_commitment(account: &T::AccountId) -> Option<CommitmentTerms> {
			if ProgramState::<T>::get() != ProgramStatus::Active {
				return None
			}
			let default = T::AccountSecurity::default_account(account);
			let record = CommitmentsByDefaultAccount::<T>::get(default).commitment?;
			Self::active_terms_at_frame(record, T::CurrentFrame::get())
		}

		/// Upper bound for resolving the wallet and reading its current commitment terms.
		pub fn active_commitment_weight() -> Weight {
			T::WeightInfo::active_commitment().saturating_add(WalletWeights::<T>::default_account())
		}

		/// Maximum rolling terms with no withdrawal funds or pending transfers in any linked
		/// wallet.
		pub fn is_fully_committed(account: &T::AccountId) -> (bool, Weight) {
			let account_weight = WalletWeights::<T>::default_account();
			let rejection_weight =
				account_weight.saturating_add(T::WeightInfo::is_fully_committed(0));
			let default = T::AccountSecurity::default_account(account);
			let record = CommitmentsByDefaultAccount::<T>::get(&default);
			let Some(commitment) = record.commitment else { return (false, rejection_weight) };
			if commitment.change != Change::Rolling {
				return (false, rejection_weight)
			}
			if commitment.initial.notice_frames != T::MaxNoticeFrames::get() {
				return (false, rejection_weight)
			}
			if ProgramState::<T>::get() != ProgramStatus::Active {
				return (false, rejection_weight)
			}
			if record.reserved_withdrawable_value_in_microgons > 0 {
				return (false, rejection_weight)
			}

			// Referral withdrawals have zero investment value, so reservations alone are
			// insufficient.
			let (wallets, lookup_weight) =
				T::AccountSecurity::linked_accounts_with_weight(&default);
			let mut checked_wallets = 0u32;
			let eligible = wallets.iter().all(|wallet| {
				checked_wallets += 1;
				WithdrawalNoticeSlotsByAccount::<T>::get(wallet) == 0
			});
			let weight = account_weight
				.saturating_add(lookup_weight)
				.saturating_add(T::WeightInfo::is_fully_committed(checked_wallets));
			(eligible, weight)
		}

		pub(crate) fn loose_balance(account: &T::AccountId, asset: AssetKind) -> Balance {
			match asset {
				AssetKind::Argon => T::Argon::reducible_balance(
					account,
					Preservation::Expendable,
					Fortitude::Polite,
				),
				AssetKind::Argonot => T::Argonot::reducible_balance(
					account,
					Preservation::Expendable,
					Fortitude::Polite,
				),
			}
		}

		/// Fraction of ordinary rewards payable under the wallet's effective terms at this block.
		/// The 50% base rises linearly to 100% at 90 daily frames of effective notice.
		pub fn reward_share(account: &T::AccountId) -> Permill {
			if ProgramState::<T>::get() != ProgramStatus::Active {
				return Permill::one()
			}

			let base_payout = Self::base_reward_share();
			let owner = T::AccountSecurity::default_account(account);
			let terms = CommitmentsByDefaultAccount::<T>::get(owner)
				.commitment
				.and_then(|record| Self::active_terms_at_frame(record, T::CurrentFrame::get()));

			let Some(terms) = terms else { return base_payout };
			let full_notice = Self::treasury_full_reward_notice_frames();
			let notice = terms.notice_frames.min(full_notice);
			let bonus = u64::from(Permill::one().deconstruct() - base_payout.deconstruct());
			// The fixed 90-frame bound keeps this product within u64. Round half parts upward.
			let bonus_parts = (bonus * notice + full_notice / 2) / full_notice;
			Permill::from_parts(base_payout.deconstruct() + bonus_parts as u32)
		}

		/// Terms that still bind the account after applying its pending notice.
		pub(super) fn active_terms_at_frame(
			record: Commitment,
			frame: FrameId,
		) -> Option<CommitmentTerms> {
			let remaining = record
				.initial
				.notice_frames
				.saturating_sub(frame.saturating_sub(record.changed_at_frame));

			let mut terms = record.initial;
			match record.change {
				Change::Rolling => {},
				Change::Shorten { notice_frames } =>
					terms.notice_frames = remaining.max(notice_frames),
				Change::Replace(next) if remaining == 0 => terms = next?,
				Change::Replace(_) => terms.notice_frames = remaining,
			}

			Some(terms)
		}

		/// Credit new capital to the wallet's current group. Product payouts and returned
		/// collateral do not enter this path; their transfers leave the recorded investment
		/// unchanged.
		pub(crate) fn record_investment(
			account: &T::AccountId,
			value_in_microgons: Balance,
		) -> DispatchResult {
			if value_in_microgons == 0 {
				return Ok(())
			}

			let default_account = T::AccountSecurity::default_account(account);
			CommitmentsByDefaultAccount::<T>::try_mutate(
				default_account,
				|record| -> DispatchResult {
					record.transfer_in_value_in_microgons.ensure_add_assign(value_in_microgons)?;
					Ok(())
				},
			)
		}

		/// Value ARGONOT using the previous completed frame's average. Price Index carries that
		/// average forward during oracle downtime; pending refunds restore their recorded
		/// deduction.
		pub(crate) fn investment_value(
			asset: AssetKind,
			amount: Balance,
			rounding: Rounding,
		) -> Result<Balance, DispatchError> {
			if amount == 0 {
				return Ok(0)
			}
			if asset == AssetKind::Argon {
				return Ok(amount)
			}

			let price = T::PriceProvider::get_average_microgons_per_argonot(
				T::CurrentFrame::get().saturating_sub(1),
			)
			.filter(|price| *price > 0)
			.ok_or(Error::<T>::MissingArgonotPrice)?;

			multiply_by_rational_with_rounding(amount, price, MICROGONS_PER_ARGON, rounding)
				.ok_or_else(|| ArithmeticError::Overflow.into())
		}

		/// Value the linked wallets after bids settle and earnings have been collected.
		/// Product holds count in the valuation, but only loose funds can pay an approved exit.
		fn remaining_account_value(default: &T::AccountId) -> Result<Balance, DispatchError> {
			let wallets = T::AccountSecurity::linked_accounts(default);
			T::AccountCommitments::ensure_principal_exit_allowed(&wallets).map_err(|error| {
				match error {
					AccountCommitmentsError::OutstandingMiningBid =>
						Error::<T>::OutstandingMiningBid.into(),
					AccountCommitmentsError::UncollectedEarnings =>
						Error::<T>::UncollectedEarnings.into(),
					AccountCommitmentsError::Other(error) => error,
				}
			})?;

			let non_wallet = T::AccountCommitments::non_wallet_balances(&wallets)?;
			let exempt = T::AccountCommitments::exempt_wallet_balances(&wallets)?;

			let withdrawable_funds = HoldReason::WithdrawableFunds.into();
			let mut argons: Balance = 0;
			let mut argonots: Balance = 0;
			for wallet in wallets {
				let wallet_argons = T::Argon::total_balance(&wallet)
					.ensure_sub(T::Argon::balance_on_hold(&withdrawable_funds, &wallet))?;
				let wallet_argonots = T::Argonot::total_balance(&wallet)
					.ensure_sub(T::Argonot::balance_on_hold(&withdrawable_funds, &wallet))?;

				argons.ensure_add_assign(wallet_argons)?;
				argonots.ensure_add_assign(wallet_argonots)?;
			}

			argons.ensure_sub_assign(exempt.microgons)?;
			argonots.ensure_sub_assign(exempt.micronots)?;
			argons.ensure_add_assign(non_wallet.microgons)?;
			argonots.ensure_add_assign(non_wallet.micronots)?;
			let argonot_value =
				Self::investment_value(AssetKind::Argonot, argonots, Rounding::Down)?;
			Ok(argons.ensure_add(argonot_value)?)
		}

		/// Reserve the withdrawal against the group's investment and hold the wallet's tokens.
		fn reserve_withdrawable_funds(
			account: &T::AccountId,
			default: &T::AccountId,
			asset: AssetKind,
			matures_at_frame: FrameId,
			funds: WithdrawableFunds,
		) -> DispatchResult {
			CommitmentsByDefaultAccount::<T>::try_mutate(default, |record| {
				record.reserve_withdrawal_value(funds.value_in_microgons)
			})?;
			Self::hold_withdrawable_funds(account, asset, matures_at_frame, funds)
		}

		pub(super) fn hold_withdrawable_funds(
			account: &T::AccountId,
			asset: AssetKind,
			matures_at_frame: FrameId,
			funds: WithdrawableFunds,
		) -> DispatchResult {
			let creates_notice =
				WithdrawableFundsByAccountAndMaturityFrame::<T>::try_mutate_exists(
					account,
					(asset, matures_at_frame),
					|notice| -> Result<bool, ArithmeticError> {
						let creates_notice = notice.is_none();
						notice.get_or_insert_default().try_accrue(funds)?;
						Ok(creates_notice)
					},
				)?;

			if creates_notice {
				WithdrawalNoticeSlotsByAccount::<T>::try_mutate(
					account,
					|slots| -> DispatchResult {
						ensure!(
							*slots < T::MaxWithdrawalNotices::get(),
							Error::<T>::TooManyWithdrawalNotices
						);
						slots.saturating_accrue(1);
						Ok(())
					},
				)?;
			}

			let reason = HoldReason::WithdrawableFunds.into();
			match asset {
				AssetKind::Argon => T::Argon::hold(&reason, account, funds.amount)?,
				AssetKind::Argonot => T::Argonot::hold(&reason, account, funds.amount)?,
			}

			Self::deposit_event(Event::WithdrawableFundsReserved {
				account: account.clone(),
				asset,
				amount: funds.amount,
				matures_at_frame,
			});

			Ok(())
		}
	}
}

/// Held tokens and their value when approved. Principal is accounted for across the group.
#[derive(
	Clone,
	Copy,
	Default,
	Debug,
	PartialEq,
	Eq,
	Encode,
	Decode,
	DecodeWithMemTracking,
	MaxEncodedLen,
	TypeInfo,
)]
pub struct WithdrawableFunds {
	/// Reserved tokens, in the asset's native micro-units.
	#[codec(compact)]
	pub amount: Balance,
	/// Microgons reserved against the group's investment and earnings. Paid referrals reserve
	/// zero.
	#[codec(compact)]
	pub value_in_microgons: Balance,
}

impl WithdrawableFunds {
	/// Combine held tokens and their original valuations.
	pub(crate) fn try_accrue(&mut self, other: Self) -> Result<(), ArithmeticError> {
		*self = Self {
			amount: self.amount.ensure_add(other.amount)?,
			value_in_microgons: self.value_in_microgons.ensure_add(other.value_in_microgons)?,
		};
		Ok(())
	}

	/// Split the recorded value in proportion to the tokens. The last portion takes any rounding
	/// remainder.
	pub(crate) fn take(
		&mut self,
		amount: Balance,
		rounding: Rounding,
	) -> Result<Self, ArithmeticError> {
		let remaining = self.amount.ensure_sub(amount)?;
		let value_in_microgons = if remaining == 0 {
			self.value_in_microgons
		} else {
			multiply_by_rational_with_rounding(
				self.value_in_microgons,
				amount,
				self.amount,
				rounding,
			)
			.ok_or(ArithmeticError::Overflow)?
		};
		self.amount = remaining;
		self.value_in_microgons.saturating_reduce(value_in_microgons);
		Ok(Self { amount, value_in_microgons })
	}
}

/// Historical contribution for one standalone wallet or an already linked default account.
#[derive(
	Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub struct InvestmentHistoryImport<AccountId> {
	/// Account whose earlier history is being imported. Linked groups use their default account.
	pub account: AccountId,
	/// Historical external capital received, in microgons at each movement's valuation.
	#[codec(compact)]
	pub transfer_in_value_in_microgons: Balance,
	/// Historical outflows, in microgons at each movement's valuation.
	#[codec(compact)]
	pub transfer_out_value_in_microgons: Balance,
}

/// Group-owned state survives changes to the rolling commitment.
#[derive(
	Clone,
	Copy,
	Default,
	Debug,
	PartialEq,
	Eq,
	Encode,
	Decode,
	DecodeWithMemTracking,
	MaxEncodedLen,
	TypeInfo,
)]
pub struct AccountCommitment<BlockNumber> {
	/// Current rolling terms and any requested change.
	pub commitment: Option<Commitment>,
	/// Total investment value assigned to held withdrawable funds and pending transfers, in
	/// microgons. Reservations reduce available investment without counting as settled outflows.
	#[codec(compact)]
	pub reserved_withdrawable_value_in_microgons: Balance,
	/// Cumulative value of external capital received by the group, in ARGON microgons at each
	/// movement. Internal moves, product payouts and refunds are excluded. Historical values need
	/// backfill. Together with outflows, this retains negative net contributions.
	#[codec(compact)]
	pub transfer_in_value_in_microgons: Balance,
	/// Cumulative value removed by external payments, including immediately withdrawable
	/// payments and transfer tips, in ARGON microgons at dispatch/request. Native calls count on
	/// success; gateway and Localchain transfers count at settlement. Refunds do not count.
	/// Historical values need backfill. Reservations check headroom before settlement.
	/// Product burns and principal-exit forfeiture do not cross the account boundary.
	#[codec(compact)]
	pub transfer_out_value_in_microgons: Balance,
	/// Lifetime value actually burned by early-withdrawal approvals, in ARGON microgons at the
	/// approval frame's average. This reporting counter is never deducted from account value
	/// again.
	#[codec(compact)]
	pub forfeited_earnings_in_microgons: Balance,
	/// Earliest block with covered investment history. None uses the shared default.
	/// Some(0) means the one-time historical contribution has been applied.
	pub investment_history_backfilled_to_block: Option<BlockNumber>,
}

impl<BlockNumber> AccountCommitment<BlockNumber> {
	/// Positive net contributions not already assigned to held or pending withdrawable funds.
	/// The cumulative inflow/outflow fields retain the deficit when this returns zero.
	pub fn available_investment_in_microgons(&self) -> Balance {
		self.transfer_in_value_in_microgons
			.saturating_sub(self.transfer_out_value_in_microgons)
			.saturating_sub(self.reserved_withdrawable_value_in_microgons)
	}

	fn reserve_withdrawal_value(&mut self, value: Balance) -> Result<(), ArithmeticError> {
		self.reserved_withdrawable_value_in_microgons.ensure_add_assign(value)?;
		// Finalization cannot fail: every pending payment fits even if they all settle first.
		self.transfer_out_value_in_microgons
			.ensure_add(self.reserved_withdrawable_value_in_microgons)?;
		Ok(())
	}

	fn release_withdrawal_value(&mut self, value: Balance) -> Result<Balance, ArithmeticError> {
		let before = self.available_investment_in_microgons();
		self.reserved_withdrawable_value_in_microgons.ensure_sub_assign(value)?;
		Ok(self.available_investment_in_microgons().saturating_sub(before))
	}
}

#[derive(
	Clone,
	Copy,
	Debug,
	PartialEq,
	Eq,
	Encode,
	Decode,
	DecodeWithMemTracking,
	MaxEncodedLen,
	TypeInfo,
)]
pub struct CommitmentTerms {
	/// Rolling number of mining frames required to release funds.
	pub notice_frames: FrameId,
}

#[derive(
	Clone,
	Copy,
	Debug,
	PartialEq,
	Eq,
	Encode,
	Decode,
	DecodeWithMemTracking,
	MaxEncodedLen,
	TypeInfo,
)]
pub enum Change {
	/// Keep the current terms rolling.
	Rolling,
	/// Count down to a shorter rolling notice.
	Shorten {
		/// Minimum rolling notice once the countdown completes, in mining frames.
		notice_frames: FrameId,
	},
	/// Serve the remaining notice before replacement terms or complete opt-out take effect.
	/// Replacement terms preserve pending changes created by previous runtime versions.
	Replace(Option<CommitmentTerms>),
}

#[derive(
	Clone,
	Copy,
	Debug,
	PartialEq,
	Eq,
	Encode,
	Decode,
	DecodeWithMemTracking,
	MaxEncodedLen,
	TypeInfo,
)]
pub struct Commitment {
	/// Terms in force when this change was made.
	pub initial: CommitmentTerms,
	/// Mining frame from which the notice counts down.
	pub changed_at_frame: FrameId,
	/// Requested terms at the end of the transition.
	pub change: Change,
}

impl<T: Config> AccountCommitmentsProvider<T::AccountId, T::RuntimeCall> for Pallet<T> {
	type Weights = weights::ProviderWeightAdapter<T>;

	fn reward_share(account: &T::AccountId) -> Permill {
		Self::reward_share(account)
	}

	fn is_fully_committed(account: &T::AccountId) -> (bool, Weight) {
		Self::is_fully_committed(account)
	}

	fn merge_account_records(default: &T::AccountId, accounts: &[T::AccountId]) -> DispatchResult {
		Self::merge_account_records(default, accounts, false)
	}

	fn merge_operational_account_records(
		default: &T::AccountId,
		accounts: &[T::AccountId],
	) -> DispatchResult {
		Self::merge_account_records(default, accounts, true)
	}

	fn ensure_wallet_is_empty(account: &T::AccountId) -> DispatchResult {
		ensure!(T::Argon::total_balance(account) == 0, Error::<T>::WalletNotEmpty);
		ensure!(T::Argonot::total_balance(account) == 0, Error::<T>::WalletNotEmpty);
		let record = CommitmentsByDefaultAccount::<T>::get(account);
		ensure!(record.available_investment_in_microgons() == 0, Error::<T>::WalletNotEmpty);
		Self::ensure_wallets_can_leave(account, core::slice::from_ref(account))
	}

	fn ensure_wallets_can_leave(
		default: &T::AccountId,
		accounts: &[T::AccountId],
	) -> DispatchResult {
		if !accounts.is_empty() {
			let program_ended = ProgramState::<T>::get() == ProgramStatus::Ended;
			ensure!(
				CommitmentsByDefaultAccount::<T>::get(default)
					.reserved_withdrawable_value_in_microgons ==
					0,
				Error::<T>::WalletNotEmpty
			);
			for wallet in accounts {
				if !program_ended {
					ensure!(
						T::OperationalAccounts::operational_account(wallet).is_none(),
						Error::<T>::AccountAlreadyCommitted
					);
				}
				// Only free ED dust may leave without withdrawal accounting.
				ensure!(
					T::Argon::total_balance(wallet) <= T::Argon::minimum_balance(),
					Error::<T>::WalletNotEmpty
				);
				ensure!(
					T::Argonot::total_balance(wallet) <= T::Argonot::minimum_balance(),
					Error::<T>::WalletNotEmpty
				);
				ensure!(T::Argon::total_balance_on_hold(wallet) == 0, Error::<T>::WalletNotEmpty);
				ensure!(T::Argonot::total_balance_on_hold(wallet) == 0, Error::<T>::WalletNotEmpty);
				ensure!(
					WithdrawalNoticeSlotsByAccount::<T>::get(wallet) == 0,
					Error::<T>::WalletNotEmpty
				);
			}
			let balances = T::AccountCommitments::non_wallet_balances(accounts)?;
			ensure!(balances.microgons == 0 && balances.micronots == 0, Error::<T>::WalletNotEmpty);
			ensure!(
				T::AccountCommitments::ensure_principal_exit_allowed(accounts).is_ok(),
				Error::<T>::WalletNotEmpty
			);
		}
		Ok(())
	}

	fn on_accounts_unlinked(default: &T::AccountId, accounts: &[T::AccountId]) -> DispatchResult {
		Self::ensure_investment_history_complete(default)?;
		for wallet in accounts {
			// The group's existing investment stays with the group. Retain history coverage so
			// a subsequent import cannot credit the same wallet's past capital a second time.
			CommitmentsByDefaultAccount::<T>::mutate(wallet, |record| {
				record.investment_history_backfilled_to_block = Some(Zero::zero());
			});
		}
		Ok(())
	}

	fn on_referral_reward_paid(claimant: &T::AccountId, amount: Balance) -> DispatchResult {
		if Self::active_commitment(claimant).is_none() {
			return Ok(())
		}

		Self::hold_withdrawable_funds(
			claimant,
			AssetKind::Argon,
			T::CurrentFrame::get(),
			WithdrawableFunds { amount, value_in_microgons: 0 },
		)
	}
}

impl<T: Config> OnNewSlot<T::AccountId> for Pallet<T> {
	type Key = BlockSealAuthorityId;

	fn on_frame_start(_frame_id: FrameId) {
		if ProgramState::<T>::get() == ProgramStatus::Ended {
			return
		}
		if T::Argon::total_issuance() >= T::ProgramExitCirculation::get() {
			ProgramState::<T>::put(ProgramStatus::Ended);
			Self::deposit_event(Event::ProgramEnded);
		}
	}

	fn on_frame_start_weight(_frame_id: FrameId) -> Weight {
		T::WeightInfo::on_frame_start()
	}
}

pub struct RegistrationWeights<T>(PhantomData<T>);

impl<T: Config> OperationalRegistrationHookWeightInfo for RegistrationWeights<T> {
	fn on_operational_registration() -> Weight {
		T::WeightInfo::check_registration()
			.saturating_add(OperatorWeights::<T>::operational_account().saturating_mul(3))
			.saturating_add(T::DbWeight::get().reads_writes(6, 3))
	}
}

impl<T: Config> OperationalRegistrationHook<T::AccountId> for Pallet<T> {
	type Weights = RegistrationWeights<T>;

	fn on_operational_registration(
		default: &T::AccountId,
		members: &[T::AccountId],
	) -> DispatchResult {
		Self::merge_account_records(default, members, true)?;
		if ProgramState::<T>::get() != ProgramStatus::Ended {
			let frame = T::CurrentFrame::get();
			let commitment = CommitmentsByDefaultAccount::<T>::mutate(default, |record| {
				let commitment = Self::operator_commitment(record.commitment, frame);
				record.commitment = Some(commitment);
				commitment
			});
			Self::deposit_event(Event::CommitmentChanged {
				default_account: default.clone(),
				commitment: Some(commitment),
			});
		}
		Ok(())
	}
}

impl<T: Config> Pallet<T> {
	/// Combine previously independent accounting records once when wallets join this group.
	fn merge_account_records(
		default: &T::AccountId,
		members: &[T::AccountId],
		operator_registration: bool,
	) -> DispatchResult {
		for member in members {
			Self::ensure_investment_history_complete(member)?;
		}
		Self::ensure_investment_history_complete(default)?;

		let program_active = ProgramState::<T>::get() == ProgramStatus::Active;
		let frame = T::CurrentFrame::get();
		let rolling_notice = CommitmentsByDefaultAccount::<T>::get(default)
			.commitment
			.filter(|record| record.change == Change::Rolling)
			.map(|record| record.initial.notice_frames);
		let mut members_to_merge = Vec::new();
		let mut reserved_value: Balance = 0;
		let mut transfer_in_to_merge: Balance = 0;
		let mut transfer_out_to_merge: Balance = 0;
		let mut forfeited_to_merge: Balance = 0;
		for member in members {
			if member == default || members_to_merge.contains(&member) {
				continue
			}
			ensure!(
				T::OperationalAccounts::operational_account(member).is_none(),
				Error::<T>::AccountAlreadyCommitted
			);

			let record = CommitmentsByDefaultAccount::<T>::get(member);
			if record == AccountCommitment::default() {
				continue
			}
			let terms_to_preserve = if program_active && !operator_registration {
				record
					.commitment
					.and_then(|commitment| Self::active_terms_at_frame(commitment, frame))
			} else {
				None
			};
			if let Some(terms) = terms_to_preserve {
				ensure!(
					rolling_notice.is_some_and(|notice| notice >= terms.notice_frames),
					Error::<T>::AccountAlreadyCommitted
				);
			}

			reserved_value.ensure_add_assign(record.reserved_withdrawable_value_in_microgons)?;
			transfer_in_to_merge.ensure_add_assign(record.transfer_in_value_in_microgons)?;
			transfer_out_to_merge.ensure_add_assign(record.transfer_out_value_in_microgons)?;
			forfeited_to_merge.saturating_accrue(record.forfeited_earnings_in_microgons);
			members_to_merge.push(member);
		}

		if members.iter().any(|member| member != default) {
			CommitmentsByDefaultAccount::<T>::try_mutate(default, |record| -> DispatchResult {
				record
					.reserved_withdrawable_value_in_microgons
					.ensure_add_assign(reserved_value)?;
				record.transfer_in_value_in_microgons.ensure_add_assign(transfer_in_to_merge)?;
				record
					.transfer_out_value_in_microgons
					.ensure_add_assign(transfer_out_to_merge)?;
				record
					.transfer_out_value_in_microgons
					.ensure_add(record.reserved_withdrawable_value_in_microgons)?;
				record.forfeited_earnings_in_microgons.saturating_accrue(forfeited_to_merge);
				record.investment_history_backfilled_to_block = Some(Zero::zero());
				Ok(())
			})?;
		}

		for member in members_to_merge {
			CommitmentsByDefaultAccount::<T>::remove(member);
		}

		Ok(())
	}

	/// Retain an existing full rolling term, or replace optional terms with the operator minimum.
	pub(crate) fn operator_commitment(existing: Option<Commitment>, frame: FrameId) -> Commitment {
		let initial = CommitmentTerms { notice_frames: T::MaxNoticeFrames::get() };
		match existing {
			Some(commitment)
				if commitment.initial == initial && commitment.change == Change::Rolling =>
				commitment,
			_ => Commitment { initial, changed_at_frame: frame, change: Change::Rolling },
		}
	}
}

/// Native wallet transfers inspected before their actual dispatch.
pub trait WalletWithdrawalAmount<AccountId, Call> {
	fn is_withdrawal(call: &Call) -> bool;
	fn withdrawal_amount(account: &AccountId, call: &Call) -> Option<Balance>;
	fn destination(call: &Call) -> Result<Option<AccountId>, DispatchError>;
}

impl<T, I: 'static> WalletWithdrawalAmount<T::AccountId, T::RuntimeCall> for BalancesPallet<T, I>
where
	T: BalancesConfig<I, Balance = Balance>,
	T::RuntimeCall: IsSubType<BalancesCall<T, I>>,
{
	fn is_withdrawal(call: &T::RuntimeCall) -> bool {
		matches!(
			call.is_sub_type(),
			Some(
				BalancesCall::transfer_allow_death { .. } |
					BalancesCall::transfer_keep_alive { .. } |
					BalancesCall::transfer_all { .. } |
					BalancesCall::burn { .. }
			)
		)
	}

	fn withdrawal_amount(account: &T::AccountId, call: &T::RuntimeCall) -> Option<Balance> {
		match call.is_sub_type()? {
			BalancesCall::transfer_allow_death { value, .. } |
			BalancesCall::transfer_keep_alive { value, .. } |
			BalancesCall::burn { value, .. } => Some(*value),
			BalancesCall::transfer_all { keep_alive, .. } => {
				let preservation =
					if *keep_alive { Preservation::Preserve } else { Preservation::Expendable };
				Some(Self::reducible_balance(account, preservation, Fortitude::Polite))
			},
			_ => None,
		}
	}

	fn destination(call: &T::RuntimeCall) -> Result<Option<T::AccountId>, DispatchError> {
		match call.is_sub_type() {
			Some(
				BalancesCall::transfer_allow_death { dest, .. } |
				BalancesCall::transfer_keep_alive { dest, .. } |
				BalancesCall::transfer_all { dest, .. },
			) => T::Lookup::lookup(dest.clone())
				.map(Some)
				.map_err(|_| DispatchError::CannotLookup),
			_ => Ok(None),
		}
	}
}

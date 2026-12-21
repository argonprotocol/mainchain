#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;

use frame_support::traits::{
	fungible::{Balanced, Credit},
	tokens::{Balance as TokenBalance, Imbalance},
};
pub use pallet::*;
use pallet_prelude::*;
pub use weights::*;

#[cfg(test)]
mod mock;

#[cfg(test)]
mod tests;

#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;
#[cfg(feature = "try-runtime")]
mod try_state;
pub mod weights;

/// The Vaults pallet allows a user to fund BitcoinLocks for bitcoin holders. This allows them to
/// participate in treasury pools. Vaults define the securitization available for Bitcoin locks
/// and the Bitcoin lock terms. Regular bonds can be bought up to the vault's securitization;
/// flexible bonds yield admission space to regular bonds.
///
/// ** Activated Securitization **
/// Securitization backing funded Bitcoin is locked for the duration of its locks and can be taken
/// if the Bitcoin is not cosigned on release.
#[frame_support::pallet]
pub mod pallet {
	use super::*;
	use alloc::collections::BTreeSet;
	use argon_bitcoin::{CosignScript, CosignScriptArgs};
	use argon_primitives::{
		bitcoin::{
			get_rounded_up_bitcoin_day_height, BitcoinCosignScriptPubkey, BitcoinHeight,
			BitcoinNetwork, BitcoinXPub, CompressedBitcoinPubkey, OpaqueBitcoinXpub, Satoshis,
		},
		treasury::{
			CollectAmounts, CollectSource, TreasuryPositionProvider, VaultEarningsProvider,
		},
		vault::{
			BitcoinLockFunding, BitcoinVaultProvider, CosignRequest, CosignerGuarantee,
			LostBitcoinCompensation, RegistrationVaultData, ReserveSecuritizationRequest,
			TreasuryVaultProvider, Vault, VaultArgonotSecuritization, VaultError,
			VaultParticipationCapacity, VaultSecuritization, VaultTerms,
			VaultTreasuryFrameEarnings,
		},
		AccountSecurityProvider, AmountRankKey, BurnEventHandler, CollectBlockerProvider,
		MiningFrameProvider, OnNewSlot, OperationalAccountProvider, OperationalAccountsHook,
		OperationalAccountsHookWeightInfo, TickProvider, TreasuryPoolProvider,
	};
	use core::iter::Sum;
	use frame_support::traits::Incrementable;
	use sp_runtime::traits::SaturatedConversion;

	pub(super) const STORAGE_VERSION: StorageVersion = StorageVersion::new(21);

	#[pallet::pallet]
	#[pallet::storage_version(STORAGE_VERSION)]
	pub struct Pallet<T>(_);

	/// Configure the pallet by specifying the parameters and types on which it depends.
	#[pallet::config]
	pub trait Config: polkadot_sdk::frame_system::Config {
		type WeightInfo: WeightInfo;
		/// Checks that a newly assigned delegate has consented to the vault operator's financial
		/// group.
		type AccountSecurity: AccountSecurityProvider<Self::AccountId>;

		type Currency: MutateHold<Self::AccountId, Reason = Self::RuntimeHoldReason, Balance = Self::Balance>
			+ Mutate<Self::AccountId, Balance = Self::Balance>
			+ Balanced<Self::AccountId, Balance = Self::Balance>;

		type OwnershipCurrency: MutateHold<Self::AccountId, Reason = Self::RuntimeHoldReason, Balance = Self::Balance>
			+ Mutate<Self::AccountId, Balance = Self::Balance>
			+ InspectHold<Self::AccountId, Reason = Self::RuntimeHoldReason, Balance = Self::Balance>
			+ Inspect<Self::AccountId, Balance = Self::Balance>;

		type Balance: TokenBalance
			+ AtLeast32BitUnsigned
			+ codec::FullCodec
			+ Copy
			+ MaybeSerializeDeserialize
			+ DecodeWithMemTracking
			+ core::fmt::Debug
			+ Default
			+ From<u128>
			+ TryInto<u128>
			+ TypeInfo
			+ MaxEncodedLen
			+ Sum;

		/// The hold reason when reserving funds for entering or extending the safe-mode.
		type RuntimeHoldReason: From<HoldReason>;

		/// The max pending vault term changes per block
		#[pallet::constant]
		type MaxPendingTermModificationsPerTick: Get<u32>;

		/// A provider of mining frame timing information
		type MiningFrameProvider: MiningFrameProvider;

		/// Provides the bitcoin network this blockchain is connected to
		type GetBitcoinNetwork: Get<BitcoinNetwork>;
		/// Bitcoin time provider
		type BitcoinBlockHeightChange: Get<(BitcoinHeight, BitcoinHeight)>;
		/// Bitcoin blocks in the securitization exit notice period.
		#[pallet::constant]
		type SecuritizationExitNoticeBlocks: Get<BitcoinHeight>;
		/// Bitcoin blocks in the term of a newly created Bitcoin lock.
		#[pallet::constant]
		type BitcoinLockDurationBlocks: Get<BitcoinHeight>;
		/// Estimated ticks per bitcoin block for release-schedule horizon calculations.
		type TicksPerBitcoinBlock: Get<Tick>;
		/// Ticks in one frame for commitment horizon calculations.
		type TicksPerFrame: Get<Tick>;

		type TickProvider: TickProvider<Self::Block>;

		type CurrentFrameId: Get<FrameId>;

		/// The max number of vaults that can be created
		#[pallet::constant]
		type MaxVaults: Get<u32>;

		/// Max concurrent cosigns pending per vault
		#[pallet::constant]
		type MaxPendingCosignsPerVault: Get<u32>;

		/// The number of frames within which revenue must be collected
		#[pallet::constant]
		type RevenueCollectionExpirationFrames: Get<FrameId>;
		/// Vault securitization committed when the operator becomes operational.
		#[pallet::constant]
		type OperationalMinimumVaultSecuritization: Get<Self::Balance>;
		/// Hook to notify operational accounts about vault lifecycle events.
		type OperationalAccountsHook: OperationalAccountsHook<Self::AccountId, Self::Balance>;
		/// Updates flexible-bond eligibility when open securitization changes.
		type TreasuryPoolProvider: TreasuryPoolProvider<Self::AccountId, Balance = Self::Balance>;
		/// Maintains network Bitcoin coverage used by Treasury.
		type PositionProvider: TreasuryPositionProvider<Self::AccountId, Self::Balance>;
		/// Tracks unattributable burns of expired earnings recovered during upgrade.
		type BurnEventHandler: BurnEventHandler<Self::Balance>;
		/// Provider for whether restricted vault creation requires an upgraded
		/// operational account.
		type OperationalAccountProvider: OperationalAccountProvider<Self::AccountId>;
		/// External collect blockers that must be cleared before revenue can be collected.
		type CollectBlockerProvider: CollectBlockerProvider<Self::AccountId>;
	}

	/// A reason for the pallet placing a hold on funds.
	#[pallet::composite_enum]
	pub enum HoldReason {
		EnterVault,
		#[deprecated]
		ObligationFee,
		/// Fund are pending the vault operator running "collect"
		PendingCollect,
	}

	#[pallet::storage]
	pub type NextVaultId<T: Config> = StorageValue<_, VaultId, OptionQuery>;

	/// Vaults by id
	#[pallet::storage]
	pub type VaultsById<T: Config> =
		StorageMap<_, Twox64Concat, VaultId, Vault<T::AccountId, T::Balance>, OptionQuery>;

	/// Open vaults ordered by raw securitization (largest first), then vault ID.
	#[pallet::storage]
	pub type VaultSecuritizationRanks<T: Config> =
		StorageMap<_, Identity, AmountRankKey<VaultId>, (), OptionQuery>;

	/// Raw securitization across all open vaults, including those below the payout cutoff.
	#[pallet::storage]
	pub type TotalVaultSecuritization<T: Config> = StorageValue<_, T::Balance, ValueQuery>;

	/// Vaults by owner
	#[pallet::storage]
	pub type VaultIdByOperator<T: Config> =
		StorageMap<_, Twox64Concat, T::AccountId, VaultId, OptionQuery>;

	/// Argonots held for the vault, with reward commitments and cross-chain encumbrances.
	#[pallet::storage]
	pub type ArgonotSecuritizationByVaultId<T: Config> =
		StorageMap<_, Twox64Concat, VaultId, VaultArgonotSecuritization<T::Balance>, OptionQuery>;

	/// Vault Bitcoin Xpub and current child counter by VaultId
	#[pallet::storage]
	pub type VaultXPubById<T: Config> =
		StorageMap<_, Twox64Concat, VaultId, (BitcoinXPub, u32), OptionQuery>;

	/// The last collect frame of each vault
	#[pallet::storage]
	pub type LastCollectFrameByVaultId<T: Config> =
		StorageMap<_, Twox64Concat, VaultId, FrameId, OptionQuery>;

	/// Pending terms that will be committed at the given block number (must be a minimum of 1
	/// frame change away)
	#[pallet::storage]
	pub type PendingTermsModificationsByTick<T: Config> = StorageMap<
		_,
		Twox64Concat,
		Tick,
		BoundedVec<VaultId, T::MaxPendingTermModificationsPerTick>,
		ValueQuery,
	>;

	/// Pending signing requests ordered by their Collect due frame within each vault.
	/// Big-endian frame bytes put the earliest obligation first in storage iteration.
	#[pallet::storage]
	pub type PendingCosignsByVault<T: Config> = StorageDoubleMap<
		_,
		Twox64Concat,
		VaultId,
		Identity,
		([u8; 8], CosignRequest<T::AccountId>),
		(),
		OptionQuery,
	>;

	/// The vaults that have funds releasing at a given bitcoin height
	#[pallet::storage]
	pub type VaultFundsReleasingByHeight<T: Config> = StorageMap<
		_,
		Twox64Concat,
		BitcoinHeight,
		BoundedBTreeSet<VaultId, T::MaxVaults>,
		ValueQuery,
	>;

	/// Tracks revenue from Bitcoin Locks and Treasury Pools for the trailing frames for each vault
	/// (a frame is a "mining day" in Argon). Newest frames are first. Frames are removed after the
	/// collect expiration window (`RevenueCollectionExpirationFrames`).
	#[pallet::storage]
	pub type RevenuePerFrameByVault<T: Config> = StorageMap<
		_,
		Twox64Concat,
		VaultId,
		BoundedVec<VaultFrameRevenue<T>, ConstU32<12>>,
		ValueQuery,
	>;

	#[pallet::storage]
	pub type RevenuePerFrameByVaultCount<T: Config> = StorageValue<_, u32, ValueQuery>;

	#[pallet::event]
	#[pallet::generate_deposit(pub(super) fn deposit_event)]
	pub enum Event<T: Config> {
		VaultCreated {
			vault_id: VaultId,
			securitization: T::Balance,
			operator_account_id: T::AccountId,
			opened_tick: Tick,
		},
		VaultModified {
			vault_id: VaultId,
			/// The new securitization amount after modification
			securitization: T::Balance,
			/// The securitization target amount after modification (this is the long term target)
			securitization_target: T::Balance,
		},
		VaultTermsChangeScheduled {
			vault_id: VaultId,
			change_tick: Tick,
		},
		VaultTermsChanged {
			vault_id: VaultId,
		},
		VaultClosed {
			vault_id: VaultId,
			securitization_remaining: T::Balance,
			securitization_released: T::Balance,
		},
		SecuritizationExitRequested {
			vault_id: VaultId,
			amount: T::Balance,
			notice_ends_at: BitcoinHeight,
		},
		SecuritizationExitReleased {
			vault_id: VaultId,
			amount: T::Balance,
		},
		VaultBitcoinXpubChange {
			vault_id: VaultId,
		},
		ReservedSecuritizationSpaceChanged {
			vault_id: VaultId,
			reserved_securitization_space: T::Balance,
		},
		/// Vault revenue was not collected within the required window, so has been burned
		VaultRevenueUncollected {
			vault_id: VaultId,
			frame_id: FrameId,
			amount: T::Balance,
		},
		/// The vault cleared its revenue for this collection.
		VaultCollected {
			vault_id: VaultId,
			/// Vault revenue paid to the recipient under the current commitment.
			collected_revenue_microgons: T::Balance,
			/// Vault revenue the recipient could have collected at a 100% reward share.
			gross_revenue_microgons: T::Balance,
		},
		SecuritizationReserved {
			vault_id: VaultId,
			locker: T::AccountId,
			securitization_microgons: T::Balance,
			fee_revenue: T::Balance,
			did_use_fee_coupon: bool,
		},
		SecuritizationReturned {
			vault_id: VaultId,
			amount: T::Balance,
		},
		FundsScheduledForRelease {
			vault_id: VaultId,
			securitization: T::Balance,
			release_height: BitcoinHeight,
		},
		LostBitcoinCompensated {
			vault_id: VaultId,
			beneficiary: T::AccountId,
			to_beneficiary: T::Balance,
			shortfall: T::Balance,
			burned: T::Balance,
		},
		FundsReleased {
			vault_id: VaultId,
			securitization: T::Balance,
		},
		FundsReleasedError {
			vault_id: VaultId,
			error: DispatchError,
		},
		TreasuryRecordingError {
			vault_id: VaultId,
			frame_id: FrameId,
			vault_earnings: T::Balance,
			error: DispatchError,
		},
		ArgonotSecuritizationSet {
			vault_id: VaultId,
			operator_account_id: T::AccountId,
			amount: T::Balance,
		},
		ArgonotExitRequested {
			vault_id: VaultId,
			amount: T::Balance,
			notice_ends_at: BitcoinHeight,
		},
		ArgonotExitReleased {
			vault_id: VaultId,
			amount: T::Balance,
		},
	}

	#[pallet::error]
	pub enum Error<T> {
		/// Internally, the vault ids are maxed out
		NoMoreVaultIds,
		/// The user doesn't have enough funds to complete this request
		InsufficientFunds,
		/// There aren't enough funds in the vault to cover the requested bitcoin lock
		InsufficientVaultFunds,
		/// The proposed transaction would take the account below the minimum (existential) balance
		AccountBelowMinimumBalance,
		/// This vault is closed
		VaultClosed,
		/// Funding would result in an overflow of the balance type
		InvalidVaultAmount,
		/// This reduction in vault securitization goes below the amount already committed
		VaultReductionBelowSecuritization,
		/// An invalid securitization percent was provided for the vault. NOTE: it cannot be
		/// decreased (or negative)
		InvalidSecuritization,
		/// The vault bitcoin xpubkey has already been used
		ReusedVaultBitcoinXpub,
		/// The bitcoin script to lock this bitcoin has errors
		InvalidBitcoinScript,
		/// Unable to decode xpubkey
		InvalidXpubkey,
		/// Wrong Xpub Network
		WrongXpubNetwork,
		/// The XPub is unsafe to use in a public blockchain (aka, unhardened)
		UnsafeXpubkey,
		/// Unable to derive xpubkey child
		UnableToDeriveVaultXpubChild,
		/// Bitcoin conversion to compressed pubkey failed
		BitcoinConversionFailed,
		NoPermissions,
		HoldUnexpectedlyModified,
		UnrecoverableHold,
		VaultNotFound,
		/// The vault is not yet active
		VaultNotYetActive,
		/// No Vault public keys are available
		NoVaultBitcoinPubkeysAvailable,
		/// The terms modification list could not handle any more items
		TermsModificationOverflow,
		/// Terms are already scheduled to be changed
		TermsChangeAlreadyScheduled,
		/// An internal processing error occurred
		InternalError,
		/// Unable to generate a new vault bitcoin pubkey
		UnableToGenerateVaultBitcoinPubkey,
		/// A funding change is already scheduled
		FundingChangeAlreadyScheduled,
		/// A vault must clear out all pending cosigns before it can collect
		PendingCosignsBeforeCollect,
		/// A vault must clear out all pending orphan cosigns before it can collect
		PendingOrphanedUtxoCosignsBeforeCollect,
		/// A vault must clear out all overdue external collect blockers before it can collect.
		OverdueCollectBlockersBeforeCollect,
		/// An account may only be associated with a single vault
		AccountAlreadyHasVault,
		/// Vault creation currently requires a prior operational-account upgrade.
		OperationalAccountRegistrationRequired,
		/// Held Argonots cannot be reduced below the amount already crosschain-encumbered.
		ArgonotsBelowEncumberedBacking,
		/// The vault's frame ledger differs from its aggregate earnings in Positions.
		VaultRevenueMismatch,
		/// A new delegate has not consented to the vault operator's financial account group.
		DelegateNotAssociated,
	}

	impl<T> From<VaultError> for Error<T> {
		fn from(e: VaultError) -> Error<T> {
			match e {
				VaultError::InsufficientFunds => Error::<T>::InsufficientFunds,
				VaultError::HoldUnexpectedlyModified => Error::<T>::HoldUnexpectedlyModified,
				VaultError::UnrecoverableHold => Error::<T>::UnrecoverableHold,
				VaultError::VaultNotFound => Error::<T>::VaultNotFound,
				VaultError::InsufficientVaultFunds => Error::<T>::InsufficientVaultFunds,
				VaultError::VaultClosed => Error::<T>::VaultClosed,
				VaultError::AccountWouldBeBelowMinimum => Error::<T>::AccountBelowMinimumBalance,
				VaultError::InvalidBitcoinScript => Error::<T>::InvalidBitcoinScript,
				VaultError::NoVaultBitcoinPubkeysAvailable =>
					Error::<T>::NoVaultBitcoinPubkeysAvailable,
				VaultError::InternalError => Error::<T>::InternalError,
				VaultError::UnableToGenerateVaultBitcoinPubkey =>
					Error::<T>::UnableToGenerateVaultBitcoinPubkey,
				VaultError::VaultNotYetActive => Error::<T>::VaultNotYetActive,
				VaultError::ArgonotsBelowEncumberedBacking =>
					Error::<T>::ArgonotsBelowEncumberedBacking,
			}
		}
	}

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		CloneNoBound,
		PartialEqNoBound,
		EqNoBound,
		DebugNoBound,
		TypeInfo,
		MaxEncodedLen,
	)]
	pub struct VaultConfig<AccountId, Balance>
	where
		AccountId: Codec + MaxEncodedLen + Clone + TypeInfo + PartialEq + Eq + Debug,
		Balance: Codec + MaxEncodedLen + Clone + TypeInfo + PartialEq + Eq + Debug,
	{
		/// Terms of this vault configuration
		pub terms: VaultTerms<Balance>,
		/// Optional account allowed to perform delegated vault actions.
		pub delegate_account_id: Option<AccountId>,
		/// The amount of argons to be vaulted for bitcoin locks
		#[codec(compact)]
		pub securitization: Balance,
		/// Bytes for a hardened XPub. Will be used to generate child public keys
		pub bitcoin_xpubkey: OpaqueBitcoinXpub,
	}

	#[pallet::hooks]
	impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
		#[cfg(feature = "try-runtime")]
		fn try_state(_: BlockNumberFor<T>) -> Result<(), sp_runtime::TryRuntimeError> {
			crate::try_state::check::<T>()
		}

		fn on_initialize(_n: BlockNumberFor<T>) -> Weight {
			let (start_bitcoin_height, bitcoin_block_height) = T::BitcoinBlockHeightChange::get();
			let mut completions = 0u32;
			for height in start_bitcoin_height..=bitcoin_block_height {
				for vault_id in VaultFundsReleasingByHeight::<T>::take(height) {
					completions.saturating_accrue(1);
					let res = with_storage_layer(|| {
						Self::release_funds(vault_id, bitcoin_block_height)
							.map_err(Error::<T>::from)
							.map_err(DispatchError::from)
					});
					if let Err(e) = res {
						let retry_height = bitcoin_block_height.saturating_add(1);
						VaultFundsReleasingByHeight::<T>::mutate(retry_height, |ids| {
							let _ = ids.try_insert(vault_id);
						});
						log::error!("Vault `{vault_id}` unable to recoup released funds {e:?}");
						Self::deposit_event(Event::<T>::FundsReleasedError { vault_id, error: e });
					}
				}
			}

			let height_range =
				bitcoin_block_height.saturating_sub(start_bitcoin_height).saturating_add(1) as u32;
			T::WeightInfo::on_initialize_with_vault_releases(height_range, completions)
		}

		fn on_finalize(_n: BlockNumberFor<T>) {
			let previous_tick = T::TickProvider::previous_tick();
			let current_tick = T::TickProvider::current_tick();
			let terms =
				(previous_tick..=current_tick).flat_map(PendingTermsModificationsByTick::<T>::take);
			for vault_id in terms {
				VaultsById::<T>::mutate(vault_id, |vault| {
					let Some(vault) = vault else {
						return;
					};
					if let Some((_, terms)) = vault.pending_terms.take() {
						vault.terms = terms;
						Self::deposit_event(Event::VaultTermsChanged { vault_id });
					}
				});
			}
		}
	}

	#[pallet::call]
	impl<T: Config> Pallet<T> {
		#[pallet::call_index(0)]
		#[pallet::weight(
			T::WeightInfo::create().saturating_add(
				<T::OperationalAccountsHook as OperationalAccountsHook<T::AccountId, T::Balance>>::Weights::vault_created(),
			)
		)]
		pub fn create(
			origin: OriginFor<T>,
			vault_config: VaultConfig<T::AccountId, T::Balance>,
		) -> DispatchResult {
			let who = ensure_signed(origin)?;
			ensure!(
				T::OperationalAccountProvider::is_eligible(&who),
				Error::<T>::OperationalAccountRegistrationRequired
			);
			let VaultConfig { delegate_account_id, securitization, terms, bitcoin_xpubkey } =
				vault_config;
			if let Some(delegate) = &delegate_account_id {
				ensure!(
					T::AccountSecurity::default_account(delegate) ==
						T::AccountSecurity::default_account(&who),
					Error::<T>::DelegateNotAssociated
				);
			}

			let xpub: BitcoinXPub = bitcoin_xpubkey.try_into().map_err(|e| {
				log::error!("Unable to decode xpubkey: {e:?}");
				Error::<T>::InvalidXpubkey
			})?;
			ensure!(xpub.is_hardened(), Error::<T>::UnsafeXpubkey);
			ensure!(
				xpub.matches_network(T::GetBitcoinNetwork::get()),
				Error::<T>::WrongXpubNetwork
			);
			ensure!(
				!VaultIdByOperator::<T>::contains_key(&who),
				Error::<T>::AccountAlreadyHasVault
			);
			// make sure we can derive
			let _xpub =
				xpub.derive_pubkey(0).map_err(|_| Error::<T>::UnableToDeriveVaultXpubChild)?;

			let vault_id = NextVaultId::<T>::get().unwrap_or(1);
			VaultIdByOperator::<T>::insert(&who, vault_id);
			let next_vault_id = vault_id.increment().ok_or(Error::<T>::NoMoreVaultIds)?;
			NextVaultId::<T>::set(Some(next_vault_id));

			let opened_tick = T::TickProvider::current_tick();

			ensure!(securitization > T::Balance::zero(), Error::<T>::InvalidVaultAmount);

			let vault = Vault {
				operator_account_id: who.clone(),
				delegate_account_id,
				securitization,
				securitization_target: securitization,
				securitization_locked: 0u32.into(),
				flexible_securitization_locked: 0u32.into(),
				reserved_securitization_space: 0u32.into(),
				securitized_satoshis: 0,
				terms,
				opened_tick,
				securitization_release_schedule: Default::default(),
				committed_microgons: T::Balance::zero(),
				is_closed: false,
				pending_terms: None,
				securitization_pending_activation: 0u32.into(),
				total_satoshis: 0,
			};
			VaultXPubById::<T>::insert(vault_id, (xpub, 0));

			Self::hold(&who, securitization, HoldReason::EnterVault).map_err(Error::<T>::from)?;

			VaultsById::<T>::insert(vault_id, vault);
			Self::update_vault_rank(vault_id, T::Balance::zero(), securitization)
				.map_err(Error::<T>::from)?;
			T::OperationalAccountsHook::vault_created(&who);
			Self::deposit_event(Event::VaultCreated {
				vault_id,
				securitization,
				operator_account_id: who,
				opened_tick,
			});

			Ok(())
		}

		/// Modify funds allocated by the vault without changing existing Bitcoin locks.
		///
		/// Funds not yet used in a reward snapshot may leave without notice if not needed for
		/// Bitcoin commitments. Reward-committed funds require a one-year Bitcoin-height exit
		/// notice and remain held until both the notice and any Bitcoin commitment have ended.
		/// To stop issuing locks, use `close`.
		#[pallet::call_index(1)]
		#[pallet::weight(T::WeightInfo::modify_funding())]
		pub fn modify_funding(
			origin: OriginFor<T>,
			vault_id: VaultId,
			securitization: T::Balance,
		) -> DispatchResult {
			let who = ensure_signed(origin)?;
			let mut vault = VaultsById::<T>::get(vault_id).ok_or(Error::<T>::VaultNotFound)?;
			let old_open_securitization =
				if vault.is_closed { T::Balance::zero() } else { vault.securitization };
			// mutable because if it increases, we need to delay it to keep bidding markets fair.
			ensure!(vault.operator_account_id == who, Error::<T>::NoPermissions);

			Self::change_securitization_target(vault_id, &mut vault, securitization)
				.map_err(Error::<T>::from)?;

			Self::deposit_event(Event::VaultModified {
				vault_id,
				securitization_target: vault.securitization_target,
				securitization: vault.securitization,
			});
			let next_open_securitization =
				if vault.is_closed { T::Balance::zero() } else { vault.securitization };
			VaultsById::<T>::insert(vault_id, vault);
			Self::update_vault_rank(vault_id, old_open_securitization, next_open_securitization)
				.map_err(Error::<T>::from)?;

			Ok(())
		}

		/// Change the terms of this vault. The change will be applied at the next mining frame
		/// change that is at least `MinTermsModificationBlockDelay` blocks away.
		#[pallet::call_index(2)]
		#[pallet::weight(T::WeightInfo::modify_terms())]
		pub fn modify_terms(
			origin: OriginFor<T>,
			vault_id: VaultId,
			terms: VaultTerms<T::Balance>,
		) -> DispatchResult {
			let who = ensure_signed(origin)?;
			let mut vault = VaultsById::<T>::get(vault_id).ok_or(Error::<T>::VaultNotFound)?;

			ensure!(vault.operator_account_id == who, Error::<T>::NoPermissions);
			ensure!(vault.pending_terms.is_none(), Error::<T>::TermsChangeAlreadyScheduled);
			let terms_change_tick = Self::get_terms_active_tick();

			PendingTermsModificationsByTick::<T>::mutate(terms_change_tick, |a| {
				if !a.contains(&vault_id) {
					return a.try_push(vault_id);
				}
				Ok(())
			})
			.map_err(|_| Error::<T>::TermsModificationOverflow)?;
			vault.pending_terms = Some((terms_change_tick, terms));
			VaultsById::<T>::insert(vault_id, vault);

			Self::deposit_event(Event::VaultTermsChangeScheduled {
				vault_id,
				change_tick: terms_change_tick,
			});

			Ok(())
		}

		/// Stop offering new Bitcoin locks. Existing locks continue; securitization exits after
		/// its notice and any existing Bitcoin commitment.
		#[pallet::call_index(3)]
		#[pallet::weight(T::WeightInfo::close())]
		pub fn close(origin: OriginFor<T>, vault_id: VaultId) -> DispatchResult {
			let who = ensure_signed(origin)?;

			let mut vault = VaultsById::<T>::get(vault_id).ok_or(Error::<T>::VaultNotFound)?;

			ensure!(vault.operator_account_id == who, Error::<T>::NoPermissions);
			let previous_reward_securitization =
				if vault.is_closed { T::Balance::zero() } else { vault.securitization };

			vault.is_closed = true;
			let start_securitization = vault.securitization;
			Self::change_securitization_target(vault_id, &mut vault, T::Balance::zero())
				.map_err(Error::<T>::from)?;
			let securitization_remaining = vault.securitization;

			Self::deposit_event(Event::VaultClosed {
				vault_id,
				securitization_remaining,
				securitization_released: start_securitization
					.saturating_sub(securitization_remaining),
			});
			VaultsById::<T>::insert(vault_id, vault);
			Self::update_vault_rank(vault_id, previous_reward_securitization, T::Balance::zero())
				.map_err(Error::<T>::from)?;

			Ok(())
		}

		/// Replace the bitcoin xpubkey for this vault. This will not affect existing bitcoin locks,
		/// but will be used for any locks after this point. Will be rejected if already
		/// used.
		#[pallet::call_index(4)]
		#[pallet::weight(T::WeightInfo::replace_bitcoin_xpub())]
		pub fn replace_bitcoin_xpub(
			origin: OriginFor<T>,
			vault_id: VaultId,
			bitcoin_xpub: OpaqueBitcoinXpub,
		) -> DispatchResult {
			let who = ensure_signed(origin)?;

			let vault = VaultsById::<T>::get(vault_id).ok_or(Error::<T>::VaultNotFound)?;

			ensure!(vault.operator_account_id == who, Error::<T>::NoPermissions);

			let xpub =
				BitcoinXPub::try_from(bitcoin_xpub).map_err(|_| Error::<T>::InvalidXpubkey)?;
			if let Some(existing) = VaultXPubById::<T>::get(vault_id) {
				ensure!(existing.0 != xpub, Error::<T>::ReusedVaultBitcoinXpub);
			}
			ensure!(xpub.is_hardened(), Error::<T>::UnsafeXpubkey);
			ensure!(
				xpub.matches_network(T::GetBitcoinNetwork::get()),
				Error::<T>::WrongXpubNetwork
			);
			let _try_derive =
				xpub.derive_pubkey(0).map_err(|_| Error::<T>::UnableToDeriveVaultXpubChild)?;
			VaultXPubById::<T>::insert(vault_id, (xpub, 0));
			Self::deposit_event(Event::VaultBitcoinXpubChange { vault_id });

			Ok(())
		}

		#[pallet::call_index(6)]
		#[pallet::weight(T::WeightInfo::set_delegate_account())]
		pub fn set_delegate_account(
			origin: OriginFor<T>,
			delegate_account_id: Option<T::AccountId>,
		) -> DispatchResult {
			let who = ensure_signed(origin)?;
			let vault_id = VaultIdByOperator::<T>::get(&who).ok_or(Error::<T>::VaultNotFound)?;
			if let Some(delegate) = &delegate_account_id {
				ensure!(
					T::AccountSecurity::default_account(delegate) ==
						T::AccountSecurity::default_account(&who),
					Error::<T>::DelegateNotAssociated
				);
			}

			VaultsById::<T>::try_mutate(vault_id, |vault| {
				let vault = vault.as_mut().ok_or::<Error<T>>(Error::<T>::VaultNotFound)?;
				vault.delegate_account_id = delegate_account_id.clone();
				Ok::<(), Error<T>>(())
			})?;
			Ok(())
		}

		#[pallet::call_index(8)]
		#[pallet::weight(T::WeightInfo::set_argonot_securitization())]
		/// Set the desired Argonot backing. Surplus above the latest reward commitment releases
		/// immediately; required backing withdraws after one-year notice. Cross-chain backing stays
		/// held.
		pub fn set_argonot_securitization(
			origin: OriginFor<T>,
			#[pallet::compact] amount: T::Balance,
		) -> DispatchResult {
			let who = ensure_signed(origin)?;
			let vault_id = VaultIdByOperator::<T>::get(&who).ok_or(Error::<T>::VaultNotFound)?;
			let mut vault = VaultsById::<T>::get(vault_id).ok_or(Error::<T>::VaultNotFound)?;
			let mut commitment = Self::argonot_securitization(vault_id, &who);
			ensure!(
				amount >= commitment.encumbered_micronots,
				Error::<T>::ArgonotsBelowEncumberedBacking,
			);

			let scheduled_withdrawals: T::Balance = vault
				.securitization_release_schedule
				.values()
				.map(|entry| entry.argonot_withdrawals)
				.sum();

			let held = amount.max(commitment.committed_micronots);
			let pending_withdrawals = held.saturating_sub(amount);
			if pending_withdrawals < scheduled_withdrawals {
				vault.cancel_argonot_exits(
					scheduled_withdrawals.saturating_sub(pending_withdrawals),
				);
			} else if pending_withdrawals > scheduled_withdrawals {
				let notice = pending_withdrawals.saturating_sub(scheduled_withdrawals);
				let notice_height = get_rounded_up_bitcoin_day_height(
					T::BitcoinBlockHeightChange::get()
						.1
						.saturating_add(T::SecuritizationExitNoticeBlocks::get()),
				);
				vault
					.scheduled_release(notice_height)
					.map_err(Error::<T>::from)?
					.argonot_withdrawals
					.saturating_accrue(notice);
				Self::track_securitization_withdrawal_schedule(vault_id, notice_height)
					.map_err(Error::<T>::from)?;
				Self::deposit_event(Event::ArgonotExitRequested {
					vault_id,
					amount: notice,
					notice_ends_at: notice_height,
				});
			}

			let hold_reason = HoldReason::EnterVault;
			let current = T::OwnershipCurrency::balance_on_hold(&hold_reason.into(), &who);

			if held > current {
				let additional = held.saturating_sub(current);
				if current.is_zero() {
					let _ = frame_system::Pallet::<T>::inc_providers(&who);
				}

				T::OwnershipCurrency::hold(&hold_reason.into(), &who, additional).map_err(
					|e| -> DispatchError {
						match e {
							Token(TokenError::BelowMinimum) =>
								DispatchError::from(Error::<T>::AccountBelowMinimumBalance),
							_ => {
								let balance = T::OwnershipCurrency::balance(&who);
								if balance.checked_sub(&additional).is_some() &&
									balance.saturating_sub(additional) <
										T::OwnershipCurrency::minimum_balance()
								{
									return DispatchError::from(
										Error::<T>::AccountBelowMinimumBalance,
									);
								}

								DispatchError::from(Error::<T>::InsufficientFunds)
							},
						}
					},
				)?;
			} else if held < current {
				let release_amount = current.saturating_sub(held);
				T::OwnershipCurrency::release(
					&hold_reason.into(),
					&who,
					release_amount,
					Precision::Exact,
				)
				.map_err(|_| Error::<T>::UnrecoverableHold)?;

				if T::OwnershipCurrency::balance_on_hold(&hold_reason.into(), &who).is_zero() {
					let _ = frame_system::Pallet::<T>::dec_providers(&who);
				}
			}

			commitment.held_micronots = held;
			ArgonotSecuritizationByVaultId::<T>::insert(vault_id, commitment);
			VaultsById::<T>::insert(vault_id, vault);

			Self::deposit_event(Event::ArgonotSecuritizationSet {
				vault_id,
				operator_account_id: who,
				amount,
			});
			Ok(())
		}

		#[pallet::call_index(9)]
		#[pallet::weight(T::WeightInfo::set_reserved_securitization_space())]
		/// Reserve vault securitization space for future Bitcoin locks.
		pub fn set_reserved_securitization_space(
			origin: OriginFor<T>,
			reserved_securitization_space: T::Balance,
		) -> DispatchResult {
			let who = ensure_signed(origin)?;
			let vault_id = VaultIdByOperator::<T>::get(&who).ok_or(Error::<T>::VaultNotFound)?;
			VaultsById::<T>::try_mutate(vault_id, |vault| {
				let vault = vault.as_mut().ok_or(Error::<T>::VaultNotFound)?;
				vault.set_reserved_securitization_space(reserved_securitization_space)?;
				Ok::<(), Error<T>>(())
			})?;
			Self::deposit_event(Event::ReservedSecuritizationSpaceChanged {
				vault_id,
				reserved_securitization_space,
			});
			Ok(())
		}
	}

	impl<T: Config> Pallet<T> {
		fn argonot_securitization(
			vault_id: VaultId,
			account_id: &T::AccountId,
		) -> VaultArgonotSecuritization<T::Balance> {
			ArgonotSecuritizationByVaultId::<T>::get(vault_id).unwrap_or_else(|| {
				VaultArgonotSecuritization {
					held_micronots: T::OwnershipCurrency::balance_on_hold(
						&HoldReason::EnterVault.into(),
						account_id,
					),
					committed_micronots: T::Balance::zero(),
					encumbered_micronots: T::Balance::default(),
				}
			})
		}

		pub(crate) fn get_terms_active_tick() -> Tick {
			if T::MiningFrameProvider::is_seat_bidding_started() {
				return T::MiningFrameProvider::get_next_frame_tick();
			}
			T::TickProvider::current_tick()
		}

		pub(crate) fn bitcoin_height_after_tick_range(
			current_height: BitcoinHeight,
			ticks_until_horizon: Tick,
		) -> Option<BitcoinHeight> {
			let ticks_per_bitcoin_block = T::TicksPerBitcoinBlock::get();
			if ticks_per_bitcoin_block == 0 {
				return None;
			}

			Some(
				current_height.saturating_add(
					ticks_until_horizon
						.saturating_add(ticks_per_bitcoin_block.saturating_sub(1))
						.saturating_div(ticks_per_bitcoin_block)
						.saturated_into::<BitcoinHeight>(),
				),
			)
		}

		fn hold(
			who: &T::AccountId,
			amount: T::Balance,
			reason: HoldReason,
		) -> Result<(), VaultError> {
			if amount == T::Balance::zero() {
				return Ok(());
			}

			if T::Currency::balance_on_hold(&reason.into(), who) == 0u128.into() {
				let _ = frame_system::Pallet::<T>::inc_providers(who);
			}

			T::Currency::hold(&reason.into(), who, amount).map_err(|e| match e {
				Token(TokenError::BelowMinimum) => VaultError::AccountWouldBeBelowMinimum,
				_ => {
					let balance = T::Currency::balance(who);
					if balance.checked_sub(&amount).is_some() &&
						balance.saturating_sub(amount) < T::Currency::minimum_balance()
					{
						return VaultError::AccountWouldBeBelowMinimum;
					}

					VaultError::InsufficientFunds
				},
			})?;
			Ok(())
		}

		fn release_hold(
			who: &T::AccountId,
			amount: T::Balance,
			reason: HoldReason,
		) -> Result<T::Balance, DispatchError> {
			if amount == T::Balance::zero() {
				return Ok(amount);
			}
			let balance = T::Currency::release(&reason.into(), who, amount, Precision::Exact)
				.inspect_err(|e| {
					log::warn!(
						"Error releasing {reason:?} hold for {who:?}. Amount {amount:?}. {e:?}"
					);
				})?;

			if T::Currency::balance_on_hold(&reason.into(), who) == 0u128.into() {
				let _ = frame_system::Pallet::<T>::dec_providers(who);
			}
			Ok(balance)
		}

		fn release_funds(vault_id: VaultId, block_height: BitcoinHeight) -> Result<(), VaultError> {
			let mut vault = VaultsById::<T>::get(vault_id).ok_or(VaultError::VaultNotFound)?;
			let previous_open_securitization =
				if vault.is_closed { T::Balance::zero() } else { vault.securitization };

			let swept = vault.sweep_released(block_height);
			Self::deposit_event(Event::FundsReleased { vault_id, securitization: swept });
			Self::release_due_securitization_exits(vault_id, &mut vault, block_height)?;
			let next_open_securitization =
				if vault.is_closed { T::Balance::zero() } else { vault.securitization };
			VaultsById::<T>::insert(vault_id, vault);
			Self::update_vault_rank(
				vault_id,
				previous_open_securitization,
				next_open_securitization,
			)?;
			Ok(())
		}

		fn release_due_securitization_exits(
			vault_id: VaultId,
			vault: &mut Vault<T::AccountId, T::Balance>,
			block_height: BitcoinHeight,
		) -> Result<(), VaultError> {
			let amount = vault.release_matured_securitization_exits(
				block_height,
				vault.securitization.saturating_sub(
					vault
						.securitization_target
						.max(
							vault.securitization_locked.saturating_add(vault.get_relock_capacity()),
						)
						.max(
							vault
								.regular_securitization_locked()
								.saturating_add(vault.reserved_securitization_space),
						),
				),
			);
			Self::release_hold(&vault.operator_account_id, amount, HoldReason::EnterVault)
				.map_err(|_| VaultError::UnrecoverableHold)?;
			if !amount.is_zero() {
				Self::deposit_event(Event::SecuritizationExitReleased { vault_id, amount });
			}
			let mut argonots = Self::argonot_securitization(vault_id, &vault.operator_account_id);
			let mut available =
				argonots.held_micronots.saturating_sub(argonots.encumbered_micronots);
			let mut released = T::Balance::zero();
			for (height, entry) in vault.securitization_release_schedule.iter_mut() {
				if *height > block_height || entry.argonot_withdrawals > available {
					break;
				}
				available.saturating_reduce(entry.argonot_withdrawals);
				released.saturating_accrue(entry.argonot_withdrawals);
				entry.argonot_withdrawals = T::Balance::zero();
			}
			if !released.is_zero() {
				T::OwnershipCurrency::release(
					&HoldReason::EnterVault.into(),
					&vault.operator_account_id,
					released,
					Precision::Exact,
				)
				.map_err(|_| VaultError::UnrecoverableHold)?;
				argonots.held_micronots.saturating_reduce(released);
				argonots.committed_micronots =
					argonots.committed_micronots.min(argonots.held_micronots);
				if argonots.held_micronots.is_zero() {
					let _ = frame_system::Pallet::<T>::dec_providers(&vault.operator_account_id);
				}
				ArgonotSecuritizationByVaultId::<T>::insert(vault_id, argonots);
				Self::deposit_event(Event::ArgonotExitReleased { vault_id, amount: released });
			}
			vault.securitization_release_schedule.retain(|_, entry| !entry.is_empty());
			if vault.securitization_release_schedule.iter().any(|(height, entry)| {
				*height <= block_height &&
					(!entry.argon_withdrawals.is_zero() || !entry.argonot_withdrawals.is_zero())
			}) {
				let retry_height =
					get_rounded_up_bitcoin_day_height(block_height.saturating_add(1));
				Self::track_securitization_withdrawal_schedule(vault_id, retry_height)?;
			}
			Ok(())
		}

		fn update_vault_rank(
			vault_id: VaultId,
			previous: T::Balance,
			next: T::Balance,
		) -> Result<(), VaultError> {
			if previous == next {
				return Ok(());
			}
			if !previous.is_zero() {
				VaultSecuritizationRanks::<T>::remove(AmountRankKey::new(
					previous.saturated_into::<u128>(),
					vault_id,
				));
			}
			if !next.is_zero() {
				VaultSecuritizationRanks::<T>::insert(
					AmountRankKey::new(next.saturated_into::<u128>(), vault_id),
					(),
				);
			}
			TotalVaultSecuritization::<T>::mutate(|total| {
				*total = total.saturating_sub(previous).saturating_add(next);
			});
			T::TreasuryPoolProvider::vault_securitization_changed(vault_id, next)
				.map_err(|_| VaultError::InternalError)
		}

		fn update_network_securitized_satoshis(
			previous: Satoshis,
			current: Satoshis,
		) -> Result<(), VaultError> {
			if previous == current {
				return Ok(());
			}
			T::PositionProvider::network_securitized_satoshis_updated(
				previous as u128,
				current as u128,
			)
			.map_err(|_| VaultError::InternalError)
		}

		fn change_securitization_target(
			vault_id: VaultId,
			vault: &mut Vault<T::AccountId, T::Balance>,
			new_target: T::Balance,
		) -> Result<(), VaultError> {
			let previous_target = vault.securitization_target;
			let current_height = T::BitcoinBlockHeightChange::get().1;
			if new_target > previous_target {
				let cancelled =
					new_target.saturating_sub(previous_target).min(vault.exit_notice_amount());
				vault.cancel_securitization_exits(cancelled);
				let added = new_target.saturating_sub(vault.securitization);
				Self::hold(&vault.operator_account_id, added, HoldReason::EnterVault)?;
				vault.securitization.saturating_accrue(added);
			} else if new_target < previous_target {
				let reduction = previous_target.saturating_sub(new_target);
				let immediately_releasable = reduction
					.min(vault.securitization.saturating_sub(vault.committed_microgons))
					.min(vault.uninhibited_securitization())
					.min(vault.available_securitization_space(true, None));
				Self::release_hold(
					&vault.operator_account_id,
					immediately_releasable,
					HoldReason::EnterVault,
				)
				.map_err(|_| VaultError::UnrecoverableHold)?;
				vault.securitization.saturating_reduce(immediately_releasable);
				let notice = reduction.saturating_sub(immediately_releasable);
				if !notice.is_zero() {
					let notice_height = get_rounded_up_bitcoin_day_height(
						current_height.saturating_add(T::SecuritizationExitNoticeBlocks::get()),
					);
					vault.request_securitization_exit(notice, notice_height)?;
					Self::track_securitization_withdrawal_schedule(vault_id, notice_height)?;
					Self::deposit_event(Event::SecuritizationExitRequested {
						vault_id,
						amount: notice,
						notice_ends_at: notice_height,
					});
				}
			}
			vault.securitization_target = new_target;
			Ok(())
		}

		pub(crate) fn mutate_frame_revenue(
			vault_id: VaultId,
			frame_id: FrameId,
			callback: impl FnOnce(&mut VaultFrameRevenue<T>) -> Result<(), VaultError>,
		) -> Result<(), VaultError> {
			let had_revenue = RevenuePerFrameByVault::<T>::contains_key(vault_id);
			RevenuePerFrameByVault::<T>::try_mutate(vault_id, |x| {
				let vault = VaultsById::<T>::get(vault_id).ok_or(VaultError::VaultNotFound)?;
				let current_frame_id = T::CurrentFrameId::get();
				let found = x.iter_mut().find(|x| x.frame_id == frame_id);
				if let Some(entry) = found {
					entry.update_securitization(&vault, current_frame_id);
					callback(entry)
				} else {
					let mut entry = VaultFrameRevenue::new(frame_id);
					entry.update_securitization(&vault, current_frame_id);
					callback(&mut entry)?;
					let new_pos = x.iter().position(|x| frame_id > x.frame_id).unwrap_or(0);
					x.try_insert(new_pos, entry).map_err(|_| {
						tracing::error!("Unable to push new vault revenue");
						VaultError::InternalError
					})
				}
			})?;
			if !had_revenue {
				RevenuePerFrameByVaultCount::<T>::mutate(|count| {
					*count = count.saturating_add(1);
				});
			}
			Ok(())
		}

		pub(crate) fn update_vault_bitcoin_metrics(
			metrics: BitcoinLockUpdate<T>,
		) -> Result<(), VaultError> {
			let BitcoinLockUpdate {
				vault_id,
				locks_created,
				total_fee,
				fee_discount,
				securitization_locked,
				total_satoshis_added,
				total_satoshis_released,
				securitization_released,
				..
			} = metrics;
			let current_frame_id = T::CurrentFrameId::get();
			Self::mutate_frame_revenue(vault_id, current_frame_id, |revenue| {
				revenue.bitcoin_lock_fee_revenue.saturating_accrue(total_fee);
				revenue.bitcoin_lock_fee_coupon_value_used.saturating_accrue(fee_discount);
				revenue
					.uncollected_revenue
					.saturating_accrue(total_fee.saturating_sub(fee_discount));
				revenue.bitcoin_locks_created.saturating_accrue(locks_created);
				revenue.bitcoin_locks_added_satoshis.saturating_accrue(total_satoshis_added);
				revenue
					.bitcoin_locks_new_securitization
					.saturating_accrue(securitization_locked);
				revenue
					.bitcoin_locks_released_securitization
					.saturating_accrue(securitization_released);
				revenue
					.bitcoin_locks_released_satoshis
					.saturating_accrue(total_satoshis_released);
				Ok(())
			})
		}

		fn track_vault_release_schedule(
			vault_id: VaultId,
			vault: &mut Vault<T::AccountId, T::Balance>,
			release_heights: BTreeSet<BitcoinHeight>,
		) -> Result<(), VaultError> {
			let current_height = T::BitcoinBlockHeightChange::get().1;
			for height in release_heights {
				if height <= current_height {
					continue;
				}
				VaultFundsReleasingByHeight::<T>::mutate(height, |x| x.try_insert(vault_id))
					.map_err(|_| VaultError::InternalError)?;
			}
			let swept = vault.sweep_released(current_height);
			if !swept.is_zero() {
				Self::deposit_event(Event::FundsReleased { vault_id, securitization: swept });
			}
			Ok(())
		}

		fn track_securitization_withdrawal_schedule(
			vault_id: VaultId,
			height: BitcoinHeight,
		) -> Result<(), VaultError> {
			VaultFundsReleasingByHeight::<T>::mutate(height, |ids| ids.try_insert(vault_id))
				.map_err(|_| VaultError::InternalError)?;
			Ok(())
		}
	}

	impl<T: Config> Pallet<T> {
		fn ensure_collect_allowed(who: &T::AccountId, vault_id: VaultId) -> Result<(), Error<T>> {
			let vault = VaultsById::<T>::get(vault_id).ok_or(Error::<T>::VaultNotFound)?;

			ensure!(vault.operator_account_id == *who, Error::<T>::NoPermissions);
			if let Some((frame, _)) = PendingCosignsByVault::<T>::iter_key_prefix(vault_id).next() {
				ensure!(
					u64::from_be_bytes(frame) > T::CurrentFrameId::get(),
					Error::<T>::PendingCosignsBeforeCollect
				);
			}
			ensure!(
				!T::CollectBlockerProvider::has_overdue_collect_blocker(who),
				Error::<T>::OverdueCollectBlockersBeforeCollect,
			);

			Ok(())
		}

		fn fund_fee_earnings(
			payer: &T::AccountId,
			operator: &T::AccountId,
			amount: T::Balance,
		) -> DispatchResult {
			T::PositionProvider::prepare_collect()?;
			let custody =
				T::PositionProvider::collect_account().ok_or(DispatchError::Unavailable)?;
			let funding = T::Currency::withdraw(
				payer,
				amount,
				Precision::Exact,
				Preservation::Expendable,
				Fortitude::Force,
			)?;
			T::Currency::resolve(&custody, funding).map_err(|_| TokenError::BelowMinimum)?;
			T::PositionProvider::record_funding(CollectAmounts::from_source(
				CollectSource::Vaults,
				amount,
			));
			T::PositionProvider::accrue(operator, CollectSource::Vaults, amount)
		}
	}

	impl<T: Config> VaultEarningsProvider<T::AccountId, T::Balance> for Pallet<T> {
		type Weights = weights::VaultEarningsWeights<T>;

		fn collect_earnings(
			account: &T::AccountId,
			gross_revenue_microgons: T::Balance,
			collected_revenue_microgons: T::Balance,
		) -> Result<bool, DispatchError> {
			let Some(vault_id) = VaultIdByOperator::<T>::get(account) else {
				ensure!(gross_revenue_microgons.is_zero(), Error::<T>::VaultNotFound);
				return Ok(false)
			};
			match Self::ensure_collect_allowed(account, vault_id) {
				Ok(()) => {},
				Err(
					Error::<T>::PendingCosignsBeforeCollect |
					Error::<T>::PendingOrphanedUtxoCosignsBeforeCollect |
					Error::<T>::OverdueCollectBlockersBeforeCollect,
				) => return Ok(false),
				Err(error) => return Err(error.into()),
			}

			let current_frame = T::CurrentFrameId::get();
			let expired_frame =
				current_frame.checked_sub(T::RevenueCollectionExpirationFrames::get());
			let collected = RevenuePerFrameByVault::<T>::try_mutate_exists(
				vault_id,
				|revenue| -> Result<bool, DispatchError> {
					let Some(revenue) = revenue else {
						ensure!(
							gross_revenue_microgons.is_zero(),
							Error::<T>::VaultRevenueMismatch
						);
						return Ok(true);
					};

					if revenue.iter().any(|frame| {
						expired_frame.is_some_and(|expired| frame.frame_id <= expired) &&
							!frame.uncollected_revenue.is_zero()
					}) {
						return Ok(false)
					}
					let available = revenue.iter().fold(T::Balance::zero(), |sum, frame| {
						sum.saturating_add(frame.uncollected_revenue)
					});
					ensure!(available == gross_revenue_microgons, Error::<T>::VaultRevenueMismatch);
					for frame in revenue {
						frame.collect();
					}
					Ok(true)
				},
			)?;
			if collected {
				LastCollectFrameByVaultId::<T>::insert(vault_id, current_frame);
				if !gross_revenue_microgons.is_zero() {
					Self::deposit_event(Event::VaultCollected {
						vault_id,
						collected_revenue_microgons,
						gross_revenue_microgons,
					});
				}
			}
			Ok(collected)
		}
	}

	impl<T: Config> OnNewSlot<T::AccountId> for Pallet<T> {
		type Key = BlockSealAuthorityId;
		fn on_frame_start(frame_id: FrameId) {
			let ended_frame_id = frame_id.saturating_sub(1);
			let collect_expired_frame =
				frame_id.checked_sub(T::RevenueCollectionExpirationFrames::get());
			let vaults = RevenuePerFrameByVault::<T>::iter_keys().collect::<Vec<_>>();
			for vault_id in vaults {
				let result = with_storage_layer(|| -> DispatchResult {
					let mut is_empty = false;
					RevenuePerFrameByVault::<T>::try_mutate(
						vault_id,
						|frames| -> DispatchResult {
							let vault =
								VaultsById::<T>::get(vault_id).ok_or(Error::<T>::VaultNotFound)?;
							for revenue in frames.iter_mut() {
								if revenue.frame_id == ended_frame_id {
									revenue.securitization_activated =
										vault.get_activated_securitization();
									revenue.securitization_relockable = vault.get_relock_capacity();
									revenue.securitization = vault.securitization;
								}
								if collect_expired_frame
									.is_some_and(|expired| revenue.frame_id <= expired) &&
									!revenue.uncollected_revenue.is_zero()
								{
									T::PositionProvider::expire_vault_earnings(
										&vault.operator_account_id,
										revenue.uncollected_revenue,
									)?;
									Self::deposit_event(Event::VaultRevenueUncollected {
										vault_id,
										frame_id: revenue.frame_id,
										amount: revenue.uncollected_revenue,
									});
								}
							}
							frames.retain(|revenue| {
								collect_expired_frame
									.is_none_or(|expired| revenue.frame_id > expired)
							});
							is_empty = frames.is_empty();
							Ok(())
						},
					)?;
					if is_empty {
						RevenuePerFrameByVault::<T>::remove(vault_id);
						RevenuePerFrameByVaultCount::<T>::mutate(|count| {
							count.saturating_reduce(1)
						});
					}
					Ok(())
				});
				if let Err(error) = result {
					log::error!("Error processing frame revenue for vault {vault_id}: {error:?}");
				}
			}
		}

		fn on_frame_start_weight(_frame_id: FrameId) -> Weight {
			T::DbWeight::get().reads(1).saturating_add(T::WeightInfo::on_frame_start(
				RevenuePerFrameByVaultCount::<T>::get(),
			))
		}
	}

	#[allow(dead_code)]
	pub(crate) struct BitcoinLockUpdate<T: Config> {
		pub vault_id: VaultId,
		pub locks_created: u32,
		pub total_fee: T::Balance,
		pub fee_discount: T::Balance,
		pub securitization_locked: T::Balance,
		pub securitization_released: T::Balance,
		pub total_satoshis_added: Satoshis,
		pub total_satoshis_released: Satoshis,
	}

	impl<T: Config> TreasuryVaultProvider for Pallet<T> {
		type Currency = T::Currency;
		type Weights = crate::weights::ProviderWeightAdapter<T>;
		type Balance = T::Balance;
		type AccountId = T::AccountId;

		fn get_participation_capacity(
			vault_id: VaultId,
		) -> Option<VaultParticipationCapacity<Self::Balance>> {
			let mut vault = VaultsById::<T>::get(vault_id)?;
			if vault.is_closed || vault.opened_tick > T::TickProvider::current_tick() {
				return None;
			}

			let current_height = T::BitcoinBlockHeightChange::get().1;
			// Match admission's cleanup before checking the bounded schedule.
			vault.securitization_release_schedule.retain(|height, entry| {
				if *height <= current_height {
					entry.locked_commitments = T::Balance::zero();
				}
				!entry.is_empty()
			});
			let lock_expiration =
				current_height.saturating_add(T::BitcoinLockDurationBlocks::get());
			// Public locks may displace flexible locks, but must mature before securitization
			// needed for a scheduled withdrawal can leave the vault.
			Some(VaultParticipationCapacity {
				available_securitization_space: vault
					.available_securitization_space(true, Some(lock_expiration)),
				regular_bond_capacity: vault
					.securitization
					.saturating_sub(vault.exit_notice_amount()),
			})
		}

		fn get_vault_securitization(vault_id: VaultId) -> Option<Self::Balance> {
			VaultsById::<T>::get(vault_id)
				.filter(|vault| !vault.is_closed)
				.map(|vault| vault.securitization)
		}

		fn commit_securitization_for_bonds(
			vault_id: VaultId,
			regular_bond_microgons: Self::Balance,
		) -> Result<(), VaultError> {
			VaultsById::<T>::try_mutate(vault_id, |vault| {
				let vault = vault.as_mut().ok_or(VaultError::VaultNotFound)?;
				ensure!(!vault.is_closed, VaultError::VaultClosed);
				ensure!(
					regular_bond_microgons <=
						vault.securitization.saturating_sub(vault.exit_notice_amount()),
					VaultError::InsufficientVaultFunds
				);
				vault.committed_microgons = vault.committed_microgons.max(regular_bond_microgons);
				Ok(())
			})
		}

		fn get_top_vaults_by_securitization(
			max_vaults: u32,
		) -> (Vec<VaultSecuritization<Self::Balance, Self::AccountId>>, Self::Balance) {
			let positions = VaultSecuritizationRanks::<T>::iter_keys()
				.take(max_vaults as usize)
				.filter_map(|rank| {
					let vault_id = rank.holder_id();
					VaultsById::<T>::get(vault_id).map(|vault| VaultSecuritization {
						vault_id,
						activated_securitization: vault.get_activated_securitization(),
						securitization_micronots: Self::argonot_securitization(
							vault_id,
							&vault.operator_account_id,
						)
						.held_micronots,
						bitcoin_locked_satoshis: vault.total_satoshis,
						securitized_satoshis: vault.securitized_satoshis,
						operator_account_id: vault.operator_account_id,
						securitization: vault.securitization,
					})
				})
				.collect();
			(positions, TotalVaultSecuritization::<T>::get())
		}

		fn commit_securitization_for_rewards(vault_id: VaultId, micronots: Self::Balance) {
			let Some(mut vault) = VaultsById::<T>::get(vault_id) else { return };
			if vault.committed_microgons != vault.securitization {
				vault.committed_microgons = vault.securitization;
				VaultsById::<T>::insert(vault_id, &vault);
			}
			if micronots.is_zero() {
				return;
			}
			let mut securitization =
				Self::argonot_securitization(vault_id, &vault.operator_account_id);
			let committed = micronots.min(securitization.held_micronots);
			if committed != securitization.committed_micronots {
				securitization.committed_micronots = committed;
				ArgonotSecuritizationByVaultId::<T>::insert(vault_id, securitization);
			}
		}

		fn get_vault_operator(vault_id: VaultId) -> Option<Self::AccountId> {
			VaultsById::<T>::get(vault_id).map(|a| a.operator_account_id)
		}

		fn get_vault_delegate(vault_id: VaultId) -> Option<Self::AccountId> {
			VaultsById::<T>::get(vault_id).and_then(|a| a.delegate_account_id)
		}

		fn is_vault_open(vault_id: VaultId) -> bool {
			VaultsById::<T>::get(vault_id).map(|a| !a.is_closed).unwrap_or_default()
		}

		fn record_vault_frame_earnings(
			funding: &mut Credit<Self::AccountId, Self::Currency>,
			profit: VaultTreasuryFrameEarnings<Self::Balance, Self::AccountId>,
		) -> DispatchResult {
			let VaultTreasuryFrameEarnings {
				vault_id,
				vault_operator_account_id,
				frame_id,
				earnings_for_vault,
				capital_contributed,
				capital_contributed_by_vault,
				earnings,
			} = profit;
			ensure!(earnings_for_vault <= funding.peek(), TokenError::FundsUnavailable);

			let payment_result = with_storage_layer(|| {
				Self::mutate_frame_revenue(vault_id, frame_id, |revenue| {
					revenue.treasury_total_earnings = earnings;
					revenue.treasury_vault_earnings = earnings_for_vault;
					revenue.treasury_external_capital =
						capital_contributed.saturating_sub(capital_contributed_by_vault);
					revenue.treasury_vault_capital = capital_contributed_by_vault;
					revenue.uncollected_revenue.saturating_accrue(earnings_for_vault);
					Ok(())
				})
				.map_err(|error| DispatchError::from(Error::<T>::from(error)))?;

				if earnings_for_vault.is_zero() {
					return Ok(None);
				}

				T::PositionProvider::prepare_collect()?;
				let custody =
					T::PositionProvider::collect_account().ok_or(DispatchError::Unavailable)?;
				let paid = T::Currency::deposit(&custody, earnings_for_vault, Precision::Exact)?;
				T::PositionProvider::record_funding(CollectAmounts::from_source(
					CollectSource::Vaults,
					earnings_for_vault,
				));
				T::PositionProvider::accrue(
					&vault_operator_account_id,
					CollectSource::Vaults,
					earnings_for_vault,
				)?;
				Ok(Some(paid))
			});

			let paid = match payment_result {
				Ok(paid) => paid,
				Err(dispatch_error) => {
					log::error!("Unable to record vault frame profits for vault {vault_id}: {dispatch_error:?}");
					Self::deposit_event(Event::TreasuryRecordingError {
						vault_id,
						frame_id,
						vault_earnings: earnings_for_vault,
						error: dispatch_error,
					});
					return Err(dispatch_error);
				},
			};

			// The transaction succeeded; consume exactly the credit backing its deposit.
			if let Some(paid) = paid {
				let _ = funding.extract(earnings_for_vault).offset(paid);
			}

			Ok(())
		}
	}

	impl<T: Config> BitcoinVaultProvider for Pallet<T> {
		type Weights = crate::weights::ProviderWeightAdapter<T>;
		type Balance = T::Balance;
		type AccountId = T::AccountId;

		fn is_owner(vault_id: VaultId, account_id: &T::AccountId) -> bool {
			if let Some(vault) = VaultsById::<T>::get(vault_id) {
				return &vault.operator_account_id == account_id;
			}
			false
		}

		fn get_vault_operator(vault_id: VaultId) -> Option<Self::AccountId> {
			VaultsById::<T>::get(vault_id).map(|a| a.operator_account_id)
		}

		fn get_vault_delegate(vault_id: VaultId) -> Option<Self::AccountId> {
			VaultsById::<T>::get(vault_id).and_then(|vault| vault.delegate_account_id)
		}

		fn get_vault_id(account_id: &Self::AccountId) -> Option<VaultId> {
			VaultIdByOperator::<T>::get(account_id)
		}

		fn get_locked_securitization(vault_id: VaultId) -> Option<Self::Balance> {
			VaultsById::<T>::get(vault_id).map(|vault| vault.securitization_locked)
		}

		fn get_registration_vault_data(
			account_id: &Self::AccountId,
		) -> Option<RegistrationVaultData<Self::Balance>> {
			let vault_id = VaultIdByOperator::<T>::get(account_id)?;
			let vault = VaultsById::<T>::get(vault_id)?;
			Some(RegistrationVaultData {
				vault_id,
				activated_securitization: vault.get_activated_securitization(),
				securitization: vault.securitization,
			})
		}

		fn get_committed_securitization(
			account_id: &Self::AccountId,
			min_frames_remaining: FrameId,
		) -> Option<Self::Balance> {
			let vault_id = VaultIdByOperator::<T>::get(account_id)?;
			let vault = VaultsById::<T>::get(vault_id)?;
			let current_tick = T::TickProvider::current_tick();
			let commitment_horizon_tick = if min_frames_remaining == 0 {
				current_tick
			} else {
				let remaining_current_frame_ticks =
					T::MiningFrameProvider::get_next_frame_tick().saturating_sub(current_tick);
				current_tick.saturating_add(remaining_current_frame_ticks).saturating_add(
					T::TicksPerFrame::get().saturating_mul(
						min_frames_remaining.saturating_sub(1).saturated_into::<Tick>(),
					),
				)
			};
			let current_height = T::BitcoinBlockHeightChange::get().1;
			let bitcoin_release_horizon_height = Self::bitcoin_height_after_tick_range(
				current_height,
				commitment_horizon_tick.saturating_sub(current_tick),
			)?;
			let withdrawals_due: T::Balance = vault
				.securitization_release_schedule
				.iter()
				.filter(|(height, _)| **height <= bitcoin_release_horizon_height)
				.map(|(_, entry)| entry.argon_withdrawals)
				.sum();
			let committed_securitization = vault
				.get_activated_securitization()
				.saturating_add(vault.get_relock_capacity_after(bitcoin_release_horizon_height))
				.max(vault.committed_microgons.saturating_sub(withdrawals_due));
			Some(committed_securitization)
		}

		fn get_held_argonots(account_id: &Self::AccountId) -> Option<Self::Balance> {
			let vault_id = VaultIdByOperator::<T>::get(account_id)?;
			Some(Self::argonot_securitization(vault_id, account_id).held_micronots)
		}

		fn encumber_argonots(
			account_id: &Self::AccountId,
			amount: Self::Balance,
		) -> Result<(), VaultError> {
			let vault_id =
				VaultIdByOperator::<T>::get(account_id).ok_or(VaultError::VaultNotFound)?;
			let mut commitment = Self::argonot_securitization(vault_id, account_id);
			let Some(next_encumbered) = commitment.encumbered_micronots.checked_add(&amount) else {
				return Err(VaultError::InternalError);
			};
			if next_encumbered > commitment.held_micronots {
				return Err(VaultError::ArgonotsBelowEncumberedBacking);
			}
			commitment.encumbered_micronots = next_encumbered;
			ArgonotSecuritizationByVaultId::<T>::insert(vault_id, commitment);
			Ok(())
		}

		fn release_encumbered_argonots(
			account_id: &Self::AccountId,
			amount: Self::Balance,
		) -> Result<(), VaultError> {
			let vault_id =
				VaultIdByOperator::<T>::get(account_id).ok_or(VaultError::VaultNotFound)?;
			let mut commitment = Self::argonot_securitization(vault_id, account_id);
			commitment.encumbered_micronots = commitment
				.encumbered_micronots
				.checked_sub(&amount)
				.ok_or(VaultError::ArgonotsBelowEncumberedBacking)?;
			ArgonotSecuritizationByVaultId::<T>::insert(vault_id, commitment);
			Ok(())
		}

		fn burn_encumbered_argonots(
			account_id: &Self::AccountId,
			amount: Self::Balance,
		) -> Result<(), VaultError> {
			let vault_id =
				VaultIdByOperator::<T>::get(account_id).ok_or(VaultError::VaultNotFound)?;
			let mut commitment = Self::argonot_securitization(vault_id, account_id);
			commitment.held_micronots = commitment
				.held_micronots
				.checked_sub(&amount)
				.ok_or(VaultError::ArgonotsBelowEncumberedBacking)?;
			commitment.encumbered_micronots = commitment
				.encumbered_micronots
				.checked_sub(&amount)
				.ok_or(VaultError::ArgonotsBelowEncumberedBacking)?;
			T::OwnershipCurrency::burn_held(
				&HoldReason::EnterVault.into(),
				account_id,
				amount,
				Precision::Exact,
				Fortitude::Force,
			)
			.map_err(|_| VaultError::UnrecoverableHold)?;
			if T::OwnershipCurrency::balance_on_hold(&HoldReason::EnterVault.into(), account_id)
				.is_zero()
			{
				let _ = frame_system::Pallet::<T>::dec_providers(account_id);
			}
			commitment.committed_micronots =
				commitment.committed_micronots.min(commitment.held_micronots);
			VaultsById::<T>::mutate(vault_id, |vault| {
				if let Some(vault) = vault {
					let pending: T::Balance = vault
						.securitization_release_schedule
						.values()
						.map(|entry| entry.argonot_withdrawals)
						.sum();
					vault.cancel_argonot_exits(pending.saturating_sub(commitment.held_micronots));
				}
			});
			ArgonotSecuritizationByVaultId::<T>::insert(vault_id, commitment);
			Ok(())
		}

		fn account_became_operational(vault_operator_account: &T::AccountId) {
			let Some(vault_id) = VaultIdByOperator::<T>::get(vault_operator_account) else {
				return;
			};
			VaultsById::<T>::mutate(vault_id, |maybe_vault| {
				if let Some(vault) = maybe_vault {
					vault.committed_microgons = vault.committed_microgons.max(
						T::OperationalMinimumVaultSecuritization::get().min(vault.securitization),
					);
				}
			});
		}

		fn record_bitcoin_lock_funding(
			vault_id: VaultId,
			previous_funding: BitcoinLockFunding<Self::Balance>,
			updated_funding: BitcoinLockFunding<Self::Balance>,
		) -> Result<(), VaultError> {
			if previous_funding.funded_satoshis == updated_funding.funded_satoshis &&
				previous_funding.securitized_satoshis == updated_funding.securitized_satoshis &&
				previous_funding.activated_securitization ==
					updated_funding.activated_securitization
			{
				return Ok(());
			}
			Self::update_vault_bitcoin_metrics(BitcoinLockUpdate {
				vault_id,
				locks_created: 0,
				total_fee: T::Balance::zero(),
				fee_discount: T::Balance::zero(),
				securitization_locked: T::Balance::zero(),
				securitization_released: T::Balance::zero(),
				total_satoshis_added: updated_funding
					.funded_satoshis
					.saturating_sub(previous_funding.funded_satoshis),
				total_satoshis_released: previous_funding
					.funded_satoshis
					.saturating_sub(updated_funding.funded_satoshis),
			})?;

			VaultsById::<T>::try_mutate(vault_id, |maybe_vault| {
				let vault = maybe_vault.as_mut().ok_or(VaultError::VaultNotFound)?;
				let previous_satoshis = vault.securitized_satoshis;
				vault.record_bitcoin_lock_funding(previous_funding, updated_funding)?;
				Self::update_network_securitized_satoshis(
					previous_satoshis,
					vault.securitized_satoshis,
				)?;
				T::OperationalAccountsHook::vault_bitcoin_lock_funded(
					&vault.operator_account_id,
					vault.get_activated_securitization(),
				);
				Ok(())
			})
		}

		fn set_bitcoin_lock_flexible(
			vault_id: VaultId,
			activated_securitization: Self::Balance,
			is_flexible: bool,
		) -> Result<(), VaultError> {
			VaultsById::<T>::try_mutate(vault_id, |maybe_vault| {
				let vault = maybe_vault.as_mut().ok_or(VaultError::VaultNotFound)?;
				vault.set_bitcoin_lock_flexible(activated_securitization, is_flexible)
			})
		}

		fn reserve_securitization(
			vault_id: VaultId,
			account_id: &T::AccountId,
			securitization: &CosignerGuarantee<Self::Balance>,
			request: ReserveSecuritizationRequest<Self::Balance>,
		) -> Result<(T::Balance, T::Balance), VaultError> {
			let ReserveSecuritizationRequest {
				fee_discount,
				lock_expiration,
				securitization_space_to_unreserve,
				..
			} = request;
			let mut vault =
				VaultsById::<T>::get(vault_id).ok_or::<VaultError>(VaultError::VaultNotFound)?;
			let is_operator = vault.operator_account_id == *account_id;
			let may_use_flexible_space = !is_operator;
			ensure!(
				vault.opened_tick <= T::TickProvider::current_tick(),
				VaultError::VaultNotYetActive
			);

			ensure!(!vault.is_closed, VaultError::VaultClosed);

			let total_fee = vault
				.terms
				.bitcoin_annual_percent_rate
				.saturating_mul_int(securitization.guaranteed_microgons)
				.saturating_add(vault.terms.bitcoin_base_fee);
			let fee_discount = if is_operator { total_fee } else { fee_discount.min(total_fee) };
			let fee_due = total_fee.saturating_sub(fee_discount);

			log::trace!(
				"Vault {vault_id} trying to reserve {:?} for total fee {:?} with discount {:?}",
				securitization.guaranteed_microgons,
				total_fee,
				fee_discount
			);

			Self::update_vault_bitcoin_metrics(BitcoinLockUpdate {
				vault_id,
				locks_created: 1,
				total_fee,
				fee_discount,
				securitization_locked: securitization.guaranteed_microgons,
				securitization_released: 0u32.into(),
				total_satoshis_added: 0,
				total_satoshis_released: 0,
			})?;

			// do this second so the 'provider' is already on the account
			if fee_due > T::Balance::zero() {
				Self::fund_fee_earnings(account_id, &vault.operator_account_id, fee_due).map_err(
					|e| match e {
						Token(TokenError::BelowMinimum) => VaultError::AccountWouldBeBelowMinimum,
						_ => VaultError::InsufficientFunds,
					},
				)?;
			}

			vault
				.reserved_securitization_space
				.saturating_reduce(securitization_space_to_unreserve);
			let current_height = T::BitcoinBlockHeightChange::get().1;
			vault.securitization_release_schedule.retain(|height, entry| {
				if *height <= current_height {
					entry.locked_commitments = T::Balance::zero();
				}
				!entry.is_empty()
			});
			vault.reserve_securitization(
				securitization,
				may_use_flexible_space,
				lock_expiration,
			)?;

			Self::deposit_event(Event::SecuritizationReserved {
				vault_id,
				locker: account_id.clone(),
				securitization_microgons: securitization.guaranteed_microgons,
				fee_revenue: total_fee,
				did_use_fee_coupon: fee_discount > T::Balance::zero(),
			});
			VaultsById::<T>::insert(vault_id, vault);
			Ok((total_fee, fee_discount))
		}

		fn resecuritize(
			vault_id: VaultId,
			account_id: &T::AccountId,
			existing_guarantee: &CosignerGuarantee<T::Balance>,
			replacement_guarantee: &mut CosignerGuarantee<T::Balance>,
			funded_satoshis: Satoshis,
			securitization_request: ReserveSecuritizationRequest<T::Balance>,
		) -> Result<(T::Balance, T::Balance), VaultError> {
			let mut vault = VaultsById::<T>::get(vault_id).ok_or(VaultError::VaultNotFound)?;
			let previous_satoshis = vault.securitized_satoshis;
			if replacement_guarantee.basis.satoshis > 0 {
				ensure!(
					vault.opened_tick <= T::TickProvider::current_tick(),
					VaultError::VaultNotYetActive
				);
				ensure!(!vault.is_closed, VaultError::VaultClosed);
			}

			// Charge only for additional securitization; the current allocation is already paid
			// for.
			let existing_guaranteed_microgons = existing_guarantee.guaranteed_microgons;
			let replacement_guaranteed_microgons = replacement_guarantee.guaranteed_microgons;
			let additional_securitization =
				replacement_guaranteed_microgons.saturating_sub(existing_guaranteed_microgons);
			let total_fee = if additional_securitization.is_zero() {
				T::Balance::zero()
			} else {
				vault
					.terms
					.bitcoin_annual_percent_rate
					.saturating_mul(securitization_request.remaining_term)
					.saturating_mul_int(additional_securitization)
					.saturating_add(vault.terms.bitcoin_base_fee)
			};
			let fee_discount = if vault.operator_account_id == *account_id {
				total_fee
			} else {
				securitization_request.fee_discount.min(total_fee)
			};

			Self::update_vault_bitcoin_metrics(BitcoinLockUpdate {
				vault_id,
				locks_created: 0,
				total_fee,
				fee_discount,
				securitization_locked: additional_securitization,
				securitization_released: existing_guaranteed_microgons
					.saturating_sub(replacement_guaranteed_microgons),
				total_satoshis_added: 0,
				total_satoshis_released: 0,
			})?;

			vault
				.reserved_securitization_space
				.saturating_reduce(securitization_request.securitization_space_to_unreserve);

			// Release the current allocation so the replacement can reuse its securitization.
			let may_use_flexible_space = vault.operator_account_id != *account_id;
			let release_heights = vault.unwind_bitcoin_lock_securitization(
				existing_guarantee,
				existing_guarantee.unactivated_securitization(funded_satoshis),
				securitization_request.lock_expiration,
				securitization_request.is_flexible,
			)?;

			if replacement_guarantee.basis.satoshis > 0 {
				vault.extend_lock(
					replacement_guarantee,
					securitization_request.lock_expiration,
					securitization_request.is_flexible,
					may_use_flexible_space,
				)?;
			}

			let previous_securitized_satoshis =
				existing_guarantee.securitized_satoshis(funded_satoshis);
			ensure!(
				previous_securitized_satoshis <= vault.securitized_satoshis,
				VaultError::InternalError
			);
			vault.securitized_satoshis = vault
				.securitized_satoshis
				.saturating_sub(previous_securitized_satoshis)
				.saturating_add(replacement_guarantee.securitized_satoshis(funded_satoshis));
			ensure!(vault.securitized_satoshis <= vault.total_satoshis, VaultError::InternalError);

			let unactivated_securitization =
				replacement_guarantee.unactivated_securitization(funded_satoshis);
			vault
				.securitization_pending_activation
				.saturating_accrue(unactivated_securitization);
			if securitization_request.is_flexible {
				vault
					.flexible_securitization_locked
					.saturating_reduce(unactivated_securitization);
			}

			Self::track_vault_release_schedule(vault_id, &mut vault, release_heights)?;

			let fee_due = total_fee.saturating_sub(fee_discount);
			if !fee_due.is_zero() {
				Self::fund_fee_earnings(account_id, &vault.operator_account_id, fee_due).map_err(
					|e| match e {
						Token(TokenError::BelowMinimum) => VaultError::AccountWouldBeBelowMinimum,
						_ => VaultError::InsufficientFunds,
					},
				)?;
			}

			T::OperationalAccountsHook::vault_bitcoin_lock_funded(
				&vault.operator_account_id,
				vault.get_activated_securitization(),
			);
			Self::update_network_securitized_satoshis(
				previous_satoshis,
				vault.securitized_satoshis,
			)?;

			VaultsById::<T>::insert(vault_id, vault);

			Ok((total_fee, fee_discount))
		}

		fn extend_securitization_hold(
			vault_id: VaultId,
			guarantees: &[CosignerGuarantee<T::Balance>],
			previous_expiration: BitcoinHeight,
			expiration: BitcoinHeight,
		) -> Result<(), VaultError> {
			VaultsById::<T>::try_mutate(vault_id, |entry| {
				let vault = entry.as_mut().ok_or(VaultError::VaultNotFound)?;
				vault.extend_securitization_hold(guarantees, previous_expiration, expiration)
			})
		}

		fn shrink_securitization(
			vault_id: VaultId,
			released_guarantee: &CosignerGuarantee<T::Balance>,
			lock_expiration: BitcoinHeight,
			release_unused_immediately: bool,
		) -> Result<(), VaultError> {
			let released_microgons = released_guarantee.guaranteed_microgons;

			// Funding-window expiry releases unused coverage immediately, except for existing
			// holds.
			let held_microgons = if release_unused_immediately {
				released_guarantee
					.fund_hold_extensions
					.values()
					.copied()
					.fold(T::Balance::zero(), |total, hold_microgons| {
						total.saturating_add(hold_microgons)
					})
			} else {
				released_microgons
			};

			let mut vault = VaultsById::<T>::get(vault_id).ok_or(VaultError::VaultNotFound)?;
			ensure!(held_microgons <= released_microgons, VaultError::InternalError);
			ensure!(
				released_microgons <= vault.securitization_pending_activation,
				VaultError::InternalError
			);

			vault.update_locked_commitments(
				released_guarantee,
				lock_expiration,
				T::Balance::zero(),
				released_microgons,
				false,
			)?;

			vault.securitization_pending_activation.saturating_reduce(held_microgons);
			let release_heights = vault.schedule_release(
				held_microgons,
				released_guarantee
					.fund_hold_extensions
					.iter()
					.map(|(height, amount)| (*height, *amount)),
				lock_expiration,
				false,
			)?;
			vault.release_unactivated_securitization(
				released_microgons.saturating_sub(held_microgons),
			)?;

			Self::track_vault_release_schedule(vault_id, &mut vault, release_heights)?;
			VaultsById::<T>::insert(vault_id, vault);

			Self::update_vault_bitcoin_metrics(BitcoinLockUpdate {
				vault_id,
				locks_created: 0,
				total_fee: T::Balance::zero(),
				fee_discount: T::Balance::zero(),
				securitization_locked: T::Balance::zero(),
				securitization_released: released_microgons,
				total_satoshis_added: 0,
				total_satoshis_released: 0,
			})?;

			Self::deposit_event(Event::SecuritizationReturned {
				vault_id,
				amount: released_microgons,
			});

			Ok(())
		}

		fn release_bitcoin_lock_securitization(
			vault_id: VaultId,
			existing_guarantee: &CosignerGuarantee<Self::Balance>,
			lock_funded_satoshis: Satoshis,
			lock_expiration: BitcoinHeight,
			is_flexible: bool,
		) -> Result<(), VaultError> {
			let securitized_satoshis =
				existing_guarantee.securitized_satoshis(lock_funded_satoshis);
			let securitization_to_schedule =
				existing_guarantee.securitization_for_satoshis(securitized_satoshis);

			// All securitization leaves the Lock. Funded amounts and hold extensions keep their
			// release dates; unused securitization without an extension is released immediately.
			Self::update_vault_bitcoin_metrics(BitcoinLockUpdate {
				vault_id,
				locks_created: 0,
				total_fee: 0u32.into(),
				fee_discount: T::Balance::zero(),
				securitization_locked: 0u32.into(),
				securitization_released: existing_guarantee.guaranteed_microgons,
				total_satoshis_added: 0,
				total_satoshis_released: lock_funded_satoshis,
			})?;

			let mut vault = VaultsById::<T>::get(vault_id).ok_or(VaultError::VaultNotFound)?;
			let previous_satoshis = vault.securitized_satoshis;
			let release_heights = vault.release_bitcoin_lock_securitization(
				existing_guarantee,
				lock_funded_satoshis,
				lock_expiration,
				is_flexible,
			)?;

			Self::track_vault_release_schedule(vault_id, &mut vault, release_heights)?;
			Self::update_network_securitized_satoshis(
				previous_satoshis,
				vault.securitized_satoshis,
			)?;
			VaultsById::<T>::insert(vault_id, vault);

			Self::deposit_event(Event::FundsScheduledForRelease {
				vault_id,
				securitization: securitization_to_schedule,
				release_height: lock_expiration,
			});

			Ok(())
		}

		/// Pay the lesser of the funded Lock's insurance and its frozen redemption value.
		fn compensate_lost_bitcoin(
			vault_id: VaultId,
			beneficiary: &T::AccountId,
			securitization: &CosignerGuarantee<Self::Balance>,
			funded_satoshis: Satoshis,
			lock_expiration: BitcoinHeight,
			is_flexible: bool,
			redemption_amount: Self::Balance,
		) -> Result<LostBitcoinCompensation<Self::Balance>, VaultError> {
			let compensation_amount =
				redemption_amount.min(securitization.securitization_for_satoshis(funded_satoshis));
			let mut vault = VaultsById::<T>::get(vault_id).ok_or(VaultError::VaultNotFound)?;
			let previous_satoshis = vault.securitized_satoshis;
			let previous_open =
				if vault.is_closed { T::Balance::zero() } else { vault.securitization };

			let burn_result = vault.burn(
				&[(securitization, funded_satoshis)],
				compensation_amount,
				lock_expiration,
				is_flexible,
			)?;

			Self::track_vault_release_schedule(vault_id, &mut vault, burn_result.release_heights)?;

			let to_beneficiary = burn_result.burned_amount;
			if !to_beneficiary.is_zero() {
				T::Currency::transfer_on_hold(
					&HoldReason::EnterVault.into(),
					&vault.operator_account_id,
					beneficiary,
					to_beneficiary,
					Precision::Exact,
					Restriction::Free,
					Fortitude::Force,
				)
				.map_err(|_| VaultError::UnrecoverableHold)?;
			}
			Self::deposit_event(Event::LostBitcoinCompensated {
				vault_id,
				beneficiary: beneficiary.clone(),
				to_beneficiary,
				shortfall: compensation_amount.saturating_sub(to_beneficiary),
				burned: T::Balance::zero(),
			});
			let next_open = if vault.is_closed { T::Balance::zero() } else { vault.securitization };
			Self::update_network_securitized_satoshis(
				previous_satoshis,
				vault.securitized_satoshis,
			)?;
			VaultsById::<T>::insert(vault_id, vault);
			Self::update_vault_rank(vault_id, previous_open, next_open)?;

			Ok(LostBitcoinCompensation { to_beneficiary, burned: T::Balance::zero() })
		}

		/// Burn vault securitization.
		fn burn(
			vault_id: VaultId,
			guarantees: &[(&CosignerGuarantee<Self::Balance>, Satoshis)],
			lock_expiration: BitcoinHeight,
			is_flexible: bool,
			market_rate: T::Balance,
		) -> Result<T::Balance, VaultError> {
			let mut vault = VaultsById::<T>::get(vault_id).ok_or(VaultError::VaultNotFound)?;
			let previous_satoshis = vault.securitized_satoshis;
			let previous_open =
				if vault.is_closed { T::Balance::zero() } else { vault.securitization };

			let burn_result = vault.burn(guarantees, market_rate, lock_expiration, is_flexible)?;
			Self::update_vault_bitcoin_metrics(BitcoinLockUpdate {
				vault_id,
				locks_created: 0,
				total_fee: T::Balance::zero(),
				fee_discount: T::Balance::zero(),
				securitization_locked: T::Balance::zero(),
				securitization_released: guarantees
					.iter()
					.fold(T::Balance::zero(), |total, (guarantee, _)| {
						total.saturating_add(guarantee.guaranteed_microgons)
					}),
				total_satoshis_added: 0,
				total_satoshis_released: guarantees
					.iter()
					.fold(0u64, |total, (_, funded)| total.saturating_add(*funded)),
			})?;

			let burn_amount = burn_result.burned_amount;
			Self::track_vault_release_schedule(vault_id, &mut vault, burn_result.release_heights)?;

			if !burn_amount.is_zero() {
				T::Currency::burn_held(
					&HoldReason::EnterVault.into(),
					&vault.operator_account_id,
					burn_amount,
					Precision::Exact,
					Fortitude::Force,
				)
				.map_err(|_| VaultError::UnrecoverableHold)?;
			}

			let next_open = if vault.is_closed { T::Balance::zero() } else { vault.securitization };
			Self::update_network_securitized_satoshis(
				previous_satoshis,
				vault.securitized_satoshis,
			)?;
			VaultsById::<T>::insert(vault_id, vault);
			Self::update_vault_rank(vault_id, previous_open, next_open)?;

			Ok(burn_amount)
		}

		fn create_utxo_script_pubkey(
			vault_id: VaultId,
			owner_pubkey: CompressedBitcoinPubkey,
			vault_claim_height: BitcoinHeight,
			open_claim_height: BitcoinHeight,
			current_height: BitcoinHeight,
		) -> Result<(BitcoinXPub, BitcoinXPub, BitcoinCosignScriptPubkey), VaultError> {
			let (vault_xpubkey, vault_claim_pubkey) = VaultXPubById::<T>::mutate(vault_id, |a| {
				let (xpub, counter) =
					a.as_mut().ok_or(VaultError::NoVaultBitcoinPubkeysAvailable)?;

				let mut next =
					counter.checked_add(1).ok_or(VaultError::UnableToGenerateVaultBitcoinPubkey)?;
				let pubkey = xpub
					.derive_pubkey(next)
					.map_err(|_| VaultError::UnableToGenerateVaultBitcoinPubkey)?;

				next = next.checked_add(1).ok_or(VaultError::UnableToGenerateVaultBitcoinPubkey)?;
				let pubkey2 = xpub
					.derive_pubkey(next)
					.map_err(|_| VaultError::UnableToGenerateVaultBitcoinPubkey)?;

				*a = Some((xpub.clone(), next));
				Ok((pubkey, pubkey2))
			})?;

			let script_args = CosignScriptArgs {
				vault_pubkey: vault_xpubkey.public_key,
				vault_claim_pubkey: vault_claim_pubkey.public_key,
				owner_pubkey,
				vault_claim_height,
				open_claim_height,
				created_at_height: current_height,
			};

			let network = T::GetBitcoinNetwork::get();
			let script_pubkey = CosignScript::new(script_args, network.into())
				.map_err(|_| VaultError::InvalidBitcoinScript)?;

			Ok((
				vault_xpubkey,
				vault_claim_pubkey,
				script_pubkey
					.script
					.to_p2wsh()
					.try_into()
					.map_err(|_| VaultError::InvalidBitcoinScript)?,
			))
		}

		fn update_pending_cosign(
			vault_id: VaultId,
			collect_due_frame: FrameId,
			request: CosignRequest<T::AccountId>,
			should_remove: bool,
		) {
			let key = (collect_due_frame.to_be_bytes(), request);
			if should_remove {
				PendingCosignsByVault::<T>::remove(vault_id, key);
			} else {
				PendingCosignsByVault::<T>::insert(vault_id, key, ());
			}
		}
	}

	/// Tracks the fee revenue for a Vault for a single Frame (mining day). Includes the associated
	/// amount of bitcoin locked up in Satoshi and Argon values.
	#[derive(
		Encode,
		Decode,
		CloneNoBound,
		PartialEqNoBound,
		EqNoBound,
		DebugNoBound,
		TypeInfo,
		MaxEncodedLen,
	)]
	#[scale_info(skip_type_params(T))]
	pub struct VaultFrameRevenue<T: Config> {
		/// The frame id in question
		#[codec(compact)]
		pub frame_id: FrameId,
		/// The bitcoin lock fee revenue (including all redeemed coupons)
		#[codec(compact)]
		pub bitcoin_lock_fee_revenue: T::Balance,
		/// The bitcoin lock fee coupons redeemed during this frame
		#[codec(compact)]
		pub bitcoin_lock_fee_coupon_value_used: T::Balance,
		/// The number of bitcoin locks created
		#[codec(compact)]
		pub bitcoin_locks_created: u32,
		/// The securitization newly locked for Bitcoin.
		#[codec(compact)]
		pub bitcoin_locks_new_securitization: T::Balance,
		/// The amount of securitization released
		#[codec(compact)]
		pub bitcoin_locks_released_securitization: T::Balance,
		/// The number of satoshis locked into the vault during this period
		#[codec(compact)]
		pub bitcoin_locks_added_satoshis: Satoshis,
		/// The number of satoshis released during this period
		#[codec(compact)]
		pub bitcoin_locks_released_satoshis: Satoshis,
		/// The amount of securitization activated at the end of this frame
		#[codec(compact)]
		pub securitization_activated: T::Balance,
		/// The amount of securitization that can be relocked from this frame
		#[codec(compact)]
		pub securitization_relockable: T::Balance,
		/// The securitization committed at the end of this frame
		#[codec(compact)]
		pub securitization: T::Balance,
		/// The vault treasury pool profits for this frame
		#[codec(compact)]
		pub treasury_vault_earnings: T::Balance,
		/// The treasury pool aggregate profit
		#[codec(compact)]
		pub treasury_total_earnings: T::Balance,
		/// Vault treasury pool capital capital
		#[codec(compact)]
		pub treasury_vault_capital: T::Balance,
		/// External capital contributed
		#[codec(compact)]
		pub treasury_external_capital: T::Balance,
		/// The amount of revenue still to be collected
		#[codec(compact)]
		pub uncollected_revenue: T::Balance,
	}

	impl<T: Config> VaultFrameRevenue<T> {
		pub fn new(frame_id: FrameId) -> Self {
			Self {
				frame_id,
				bitcoin_lock_fee_revenue: T::Balance::zero(),
				bitcoin_lock_fee_coupon_value_used: T::Balance::zero(),
				bitcoin_locks_created: 0,
				bitcoin_locks_new_securitization: T::Balance::zero(),
				bitcoin_locks_released_securitization: T::Balance::zero(),
				bitcoin_locks_added_satoshis: 0,
				bitcoin_locks_released_satoshis: 0,
				securitization_relockable: T::Balance::zero(),
				securitization_activated: T::Balance::zero(),
				securitization: T::Balance::zero(),
				treasury_vault_earnings: T::Balance::zero(),
				treasury_total_earnings: T::Balance::zero(),
				treasury_vault_capital: T::Balance::zero(),
				treasury_external_capital: T::Balance::zero(),
				uncollected_revenue: T::Balance::zero(),
			}
		}

		pub fn collect(&mut self) -> T::Balance {
			let collected = self.uncollected_revenue;
			self.uncollected_revenue = T::Balance::zero();
			collected
		}

		pub fn update_securitization(
			&mut self,
			vault: &Vault<T::AccountId, T::Balance>,
			current_frame_id: FrameId,
		) {
			if current_frame_id >= self.frame_id {
				self.securitization = vault.securitization;
				self.securitization_activated = vault.get_activated_securitization();
				self.securitization_relockable = vault.get_relock_capacity();
			}
		}
	}
}

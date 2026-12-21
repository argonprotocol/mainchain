#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub mod migrations;

use alloc::{boxed::Box, vec, vec::Vec};
use argon_primitives::{
	account_security::{composite::KeySignature, ApprovalSignature},
	AccountCommitmentsProvider, AccountCommitmentsProviderWeightInfo, AccountSecurityProvider,
	AccountSecurityProviderWeightInfo, CallDispatcher, OperationalRegistrationHook,
	OperationalRegistrationHookWeightInfo, OperationalRegistrationProvider,
};
use core::{iter::once, marker::PhantomData};
use frame_support::{
	dispatch::{
		extract_actual_weight, DispatchResultWithPostInfo, GetDispatchInfo, PostDispatchInfo,
	},
	traits::{IsSubType, OriginTrait, ReservableCurrency},
	EqNoBound, PartialEqNoBound,
};
use frame_system::{Account as SystemAccount, Config as SystemConfig, Pallet as System};
pub use pallet::*;
use pallet_prelude::*;
use sp_runtime::{
	traits::{
		DispatchOriginOf, IdentifyAccount, Implication, TransactionExtension, ValidateResult,
		Verify,
	},
	transaction_validity::{
		InvalidTransaction, TransactionSource, TransactionValidityError, ValidTransaction,
	},
};

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;
mod types;
mod wallets;
mod weights;

#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;

pub use argon_primitives::account_security::{ApprovalKind, ApprovalSigner};
pub use weights::WeightInfo;

use types::ApprovalStatus;
pub use types::{
	Approval, Authorization, AuthorizationContext, AuthorizationInspection, CallRequirement,
	OperationalRegistrationConsent, PendingPolicyUpdate, Policy, Registration,
};
use wallets::CommitmentWeights;

pub type RuntimeCallOf<T> = <T as SystemConfig>::RuntimeCall;

const STORAGE_VERSION: StorageVersion = StorageVersion::new(2);

/// Runtime-owned call access and account roles. This pallet owns consent, proofs and nonces.
pub trait AccountCallFilter<T: Config> {
	/// Check a complete call for the effective signed account and candidate approval group.
	fn ensure_allowed(
		account: &T::AccountId,
		call: &RuntimeCallOf<T>,
		authorization_group: Option<&T::AccountId>,
	) -> Result<(), Error<T>>;
	/// Upper bound for call traversal, account lookups and authorization checks.
	fn weight(call: &RuntimeCallOf<T>) -> Weight;
	/// Clone a direct operator registration with its AccountSecurity approval vector cleared.
	fn canonical_operational_registration(call: &RuntimeCallOf<T>) -> Option<RuntimeCallOf<T>>;
	/// Primary role wallets and the consent carried by the exact registration package.
	fn operational_registration(
		call: &RuntimeCallOf<T>,
	) -> Option<([T::AccountId; 3], &OperationalRegistrationConsent<T>)>;

	/// Resolve primary operational roles using their existing registration indexes.
	fn primary_account(account: &T::AccountId) -> T::AccountId;
	fn primary_accounts(account: &T::AccountId) -> Vec<T::AccountId>;
	/// Source reads outside the registry's measured index-update operation.
	fn primary_account_weight() -> Weight;
	fn primary_accounts_weight() -> Weight;

	/// Populate the owning pallets' largest valid records for a singleton fee wallet.
	#[cfg(feature = "runtime-benchmarks")]
	fn prepare_benchmark_fee_account(account: &T::AccountId, index: u32);

	/// Assign eligible native roles for the wallets whose consent is benchmarked.
	#[cfg(feature = "runtime-benchmarks")]
	fn prepare_benchmark_fee_roles(owner: &T::AccountId, wallets: &[T::AccountId]);

	#[cfg(feature = "runtime-benchmarks")]
	fn prepare_benchmark_account(member: &T::AccountId, default_account: &T::AccountId);
}

/// Constructs native wallet signing bytes using the runtime's real transaction-extension tuple.
pub trait ApprovalPayloadProvider<Call> {
	fn signing_payload(
		call: Call,
		with_metadata_hash: bool,
	) -> Result<Vec<u8>, TransactionValidityError>;
}

#[frame_support::pallet]
#[allow(clippy::too_many_arguments)] // Flat policy fields are part of hardware-wallet review.
pub mod pallet {
	use super::*;

	#[pallet::config]
	pub trait Config:
		polkadot_sdk::frame_system::Config<
		RuntimeCall: Dispatchable<PostInfo = PostDispatchInfo>
		                 + From<Call<Self>>
		                 + IsSubType<Call<Self>>,
	>
	{
		/// Dispatches an approved child together with its economic withdrawal checks.
		type CallDispatcher: CallDispatcher<RuntimeCallOf<Self>>;
		/// Investment accounting notified explicitly when a wallet joins or leaves the group.
		type AccountCommitments: AccountCommitmentsProvider<Self::AccountId, RuntimeCallOf<Self>>;
		type CallFilter: AccountCallFilter<Self>;
		type SigningPayload: ApprovalPayloadProvider<RuntimeCallOf<Self>>;
		type Signature: Parameter
			+ Member
			+ MaxEncodedLen
			+ AsRef<ApprovalSignature>
			+ Verify<Signer: IdentifyAccount<AccountId = Self::AccountId>>;
		type MaxSigners: Get<u32>;
		/// Maximum financial group size, including the default and every associated wallet.
		#[pallet::constant]
		type MaxLinkedAccounts: Get<u32>;
		/// Bounds complete group consent, including member wallets and policy authorities.
		#[pallet::constant]
		type MaxApprovals: Get<u32>;
		type MaxApprovalLifetime: Get<BlockNumberFor<Self>>;
		/// Consensus clock for recovery windows; independent of signature-expiry blocks.
		type CurrentTick: Get<Tick>;
		type SecurityCurrency: ReservableCurrency<Self::AccountId, Balance = u128>;
		type DepositBase: Get<u128>;
		type DepositPerSigner: Get<u128>;
		type WeightInfo: WeightInfo;
	}

	#[pallet::pallet]
	#[pallet::storage_version(STORAGE_VERSION)]
	pub struct Pallet<T>(_);

	/// One registration at the default account; linked members never duplicate it.
	#[pallet::storage]
	pub type Registrations<T: Config> =
		StorageMap<_, Blake2_128Concat, T::AccountId, Registration<T>>;

	/// Financial member to its group default, including a self entry for the default.
	/// Membership applies commitment and accounting rules; it grants no operational permissions.
	#[pallet::storage]
	pub type ManagedWalletOwnerByAccount<T: Config> =
		StorageMap<_, Blake2_128Concat, T::AccountId, T::AccountId>;

	/// Complete financial membership, including the default, independent of proxies or vaults.
	/// A member remains here until explicitly unlinked after its funds and obligations clear.
	#[pallet::storage]
	pub type AccountsByDefaultAccount<T: Config> = StorageMap<
		_,
		Blake2_128Concat,
		T::AccountId,
		BoundedBTreeSet<T::AccountId, T::MaxLinkedAccounts>,
		ValueQuery,
	>;

	/// Next group authorization nonce. Never removed or reset by policy changes or linking.
	#[pallet::storage]
	pub type NextNonce<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, u64, ValueQuery>;

	/// At most one delayed policy replacement per default account, separately deposit-backed.
	#[pallet::storage]
	pub type PendingPolicyUpdates<T: Config> =
		StorageMap<_, Blake2_128Concat, T::AccountId, PendingPolicyUpdate<T>>;

	#[pallet::error]
	#[derive(EqNoBound, PartialEqNoBound)]
	pub enum Error<T> {
		/// The main account or a required policy/recovery/acceptance signature is missing.
		ApprovalRequired,
		/// A proxy origin or transfer destination could not be resolved to an account.
		InvalidProxy,
		/// Pre-dispatch state cannot safely authorize the nested call combination.
		UnsupportedComposition,
		/// Nested depth, call count, or a native multisig's signatory count exceeds its limit.
		CallLimitExceeded,
		/// A wallet is already owned by another group, protected independently, or owns other
		/// wallets.
		ManagedWalletAlreadyLinked,
		/// Linking would discard a participant's policy or backup authority.
		IncompatibleAccountProtection,
		/// The default account has not enrolled protection.
		NotRegistered,
		/// Initial enrollment cannot overwrite an existing policy.
		AlreadyRegistered,
		/// Only a group's default account may manage its configuration.
		NotDefaultAccount,
		/// Signing roles overlap the protected group or recovery overlaps a policy signer.
		KeysNotIndependent,
		/// A threshold is invalid or signers are empty, duplicated or not sorted.
		InvalidPolicy,
		/// The approval expired or exceeds the allowed future lifetime.
		InvalidExpiry,
		/// The supplied nonce is not the group's next unused authorization nonce.
		InvalidNonce,
		/// The account group or current policy differs from the signed authorization.
		StalePolicy,
		/// A proof does not verify against its account and the exact canonical call payload.
		InvalidSignature,
		/// One account supplied more than one proof.
		DuplicateApproval,
		/// Native wallet signing context could not be constructed for this security call.
		InvalidSigningPayload,
		/// Only recovery-origin management may be submitted through native wrappers.
		IndirectAuthorization,
		/// Authorization nonces cannot wrap or be reused.
		CounterExhausted,
		/// A delayed replacement is already pending; cancel it before proposing another.
		PolicyUpdatePending,
		/// No pending replacement exists with this proposal's consumed authorization nonce.
		UnknownPolicyUpdate,
		/// The current tick has not reached the pending replacement's execution tick.
		RecoveryDelayActive,
		/// Adding the configured delay to the current tick would overflow.
		TickOverflow,
		/// Historical role-gating error retained for decoding; association is now
		/// role-independent.
		NotFeeWallet,
		/// Adding these wallets would exceed the bounded financial group size.
		TooManyLinkedAccounts,
		/// An unlink request names a wallet outside this financial group.
		AccountNotLinked,
		/// The default and registered primary operator wallets cannot be financially unlinked.
		PrimaryAccountRequired,
	}

	#[pallet::event]
	#[pallet::generate_deposit(pub(super) fn deposit_event)]
	pub enum Event<T: Config> {
		Registered {
			account: T::AccountId,
		},
		PolicyUpdated {
			account: T::AccountId,
		},
		/// A failed child still consumes its nonce; inspect this result, not outer success.
		Executed {
			account: T::AccountId,
			nonce: u64,
			result: DispatchResult,
		},
		GroupLinked {
			default_account: T::AccountId,
		},
		PolicyUpdateScheduled {
			account: T::AccountId,
			nonce: u64,
			execute_after_tick: Tick,
		},
		PolicyUpdateCancelled {
			account: T::AccountId,
			nonce: u64,
		},
		/// Wallets explicitly accepted financial membership; no operational authority is granted.
		AccountsLinked {
			account: T::AccountId,
			wallets: Vec<T::AccountId>,
		},
		/// Empty, settled wallets were explicitly removed from financial membership.
		AccountsUnlinked {
			account: T::AccountId,
			wallets: Vec<T::AccountId>,
		},
	}

	#[pallet::call]
	impl<T: Config> Pallet<T> {
		/// Enroll the approval policy and backup atomically; every initial authority must accept.
		/// Policy fields stay flat so hardware wallets can label the choices being approved.
		/// Associated wallets accept the same financial rules, without requiring operational roles.
		/// Every newly associated wallet signs this exact call, including empty wallets.
		#[pallet::call_index(0)]
		#[pallet::weight(
			<T as Config>::WeightInfo::register()
				.saturating_add(Pallet::<T>::wallet_update_weight(linked_accounts.len() as u32))
				.saturating_add(Pallet::<T>::approval_weight(approvals))
		)]
		pub fn register(
			origin: OriginFor<T>,
			account: T::AccountId,
			signers: BoundedVec<ApprovalSigner<T::AccountId>, T::MaxSigners>,
			quorum: u16,
			recovery_account: ApprovalSigner<T::AccountId>,
			recovery_delay: Tick,
			linked_accounts: BoundedVec<T::AccountId, T::MaxLinkedAccounts>,
			authorization: Authorization<T>,
			approvals: BoundedVec<Approval<T>, T::MaxApprovals>,
		) -> DispatchResult {
			let submitter = ensure_signed(origin)?;
			let policy = Policy::<T> { signers, quorum, recovery_account, recovery_delay };

			Self::ensure_default(&account)?;
			ensure!(!Registrations::<T>::contains_key(&account), Error::<T>::AlreadyRegistered);
			Self::validate_policy(&account, &policy)?;
			Self::check_authorization(&account, &authorization)?;

			let call = Call::<T>::register {
				account: account.clone(),
				signers: policy.signers.clone(),
				quorum: policy.quorum,
				recovery_account: policy.recovery_account.clone(),
				recovery_delay,
				linked_accounts: linked_accounts.clone(),
				authorization: authorization.clone(),
				approvals: BoundedVec::default(),
			}
			.into();
			let signers = Self::verify_approvals(&call, &approvals)?;
			Self::ensure_main_consent(&submitter, &account, &signers)?;
			for signer in &policy.signers {
				ensure!(signer.is_approved_by(&signers), Error::<T>::ApprovalRequired);
			}
			ensure!(
				Self::recovery_approved(&policy.recovery_account, &submitter, &signers),
				Error::<T>::ApprovalRequired
			);

			for wallet in &linked_accounts {
				if Self::default_account(wallet) != account {
					ensure!(
						ApprovalSigner::from(wallet.clone()).is_approved_by(&signers),
						Error::<T>::ApprovalRequired
					);
				}
			}
			Self::extend_group(&account, &linked_accounts, false)?;
			ManagedWalletOwnerByAccount::<T>::insert(&account, &account);
			Self::validate_policy(&account, &policy)?;

			Self::store_policy(&account, policy)?;
			Self::consume_nonce(&authorization)?;
			Self::deposit_event(Event::Registered { account });
			Ok(())
		}
		/// Normal signer changes use the current quorum immediately. Recovery uses the backup
		/// after the current tick delay; replacing the backup or delay uses the current quorum
		/// after that same delay. Main consent and new authorities' acceptance are always required.
		#[pallet::call_index(1)]
		#[pallet::weight(
			<T as Config>::WeightInfo::update_policy()
				.max(<T as Config>::WeightInfo::schedule_policy_update())
				.saturating_add(Pallet::<T>::approval_weight(approvals))
		)]
		pub fn update_policy(
			origin: OriginFor<T>,
			account: T::AccountId,
			signers: BoundedVec<ApprovalSigner<T::AccountId>, T::MaxSigners>,
			quorum: u16,
			recovery_account: ApprovalSigner<T::AccountId>,
			recovery_delay: Tick,
			authorization: Authorization<T>,
			approvals: BoundedVec<Approval<T>, T::MaxApprovals>,
		) -> DispatchResult {
			let submitter = ensure_signed(origin)?;
			let policy = Policy::<T> { signers, quorum, recovery_account, recovery_delay };

			Self::ensure_default(&account)?;
			Self::check_authorization(&account, &authorization)?;
			let current = Registrations::<T>::get(&account).ok_or(Error::<T>::NotRegistered)?;
			Self::validate_policy(&account, &policy)?;

			let call = Call::<T>::update_policy {
				account: account.clone(),
				signers: policy.signers.clone(),
				quorum: policy.quorum,
				recovery_account: policy.recovery_account.clone(),
				recovery_delay: policy.recovery_delay,
				authorization: authorization.clone(),
				approvals: BoundedVec::default(),
			}
			.into();
			let signers = Self::verify_approvals(&call, &approvals)?;
			Self::ensure_main_consent(&submitter, &account, &signers)?;

			let quorum_approved = Self::has_quorum(&current.policy, &signers);
			let changes_recovery = policy.recovery_account != current.policy.recovery_account ||
				policy.recovery_delay != current.policy.recovery_delay;
			if !quorum_approved {
				ensure!(!changes_recovery, Error::<T>::ApprovalRequired);
				ensure!(
					Self::recovery_approved(&current.policy.recovery_account, &submitter, &signers),
					Error::<T>::ApprovalRequired
				);
			}
			if policy.recovery_account != current.policy.recovery_account {
				ensure!(
					Self::recovery_approved(&policy.recovery_account, &submitter, &signers),
					Error::<T>::ApprovalRequired
				);
			}
			for signer in &policy.signers {
				if !current.policy.signers.contains(signer) {
					ensure!(signer.is_approved_by(&signers), Error::<T>::ApprovalRequired);
				}
			}

			let delayed = !quorum_approved || changes_recovery;
			if delayed && current.policy.recovery_delay > 0 {
				ensure!(
					!PendingPolicyUpdates::<T>::contains_key(&account),
					Error::<T>::PolicyUpdatePending
				);
				let execute_after_tick = T::CurrentTick::get()
					.checked_add(current.policy.recovery_delay)
					.ok_or(Error::<T>::TickOverflow)?;
				let deposit = Self::storage_deposit(policy.signers.len() + 1);
				T::SecurityCurrency::reserve(&account, deposit)?;
				Self::retain_policy_accounts(&policy);
				PendingPolicyUpdates::<T>::insert(
					&account,
					PendingPolicyUpdate {
						policy,
						nonce: authorization.nonce,
						previous_policy_hash: authorization.policy_hash,
						execute_after_tick,
						deposit,
					},
				);
				Self::consume_nonce(&authorization)?;
				Self::deposit_event(Event::PolicyUpdateScheduled {
					account,
					nonce: authorization.nonce,
					execute_after_tick,
				});
				return Ok(())
			}

			Self::store_policy(&account, policy)?;
			Self::consume_nonce(&authorization)?;
			Self::deposit_event(Event::PolicyUpdated { account });
			Ok(())
		}
		/// Submit one full call/batch and its collected off-chain approvals. The main account
		/// signs the outer transaction or supplies its own proof when a relayer submits.
		/// Every execution consumes the group's approval nonce and therefore requires quorum,
		/// even when the child could also be submitted directly without approval.
		/// Association and policy-management calls must be submitted outside this wrapper.
		#[pallet::call_index(2)]
		#[pallet::weight(
			<T as Config>::WeightInfo::execute(call.encoded_size() as u32)
				.saturating_add(Pallet::<T>::approval_weight(approvals))
				.saturating_add(T::CallFilter::weight(call))
				.saturating_add(call.get_dispatch_info().call_weight)
				.saturating_add(T::CallDispatcher::weight(call))
		)]
		pub fn execute(
			origin: OriginFor<T>,
			account: T::AccountId,
			call: Box<RuntimeCallOf<T>>,
			authorization: Authorization<T>,
			approvals: BoundedVec<Approval<T>, T::MaxApprovals>,
		) -> DispatchResultWithPostInfo {
			let submitter = ensure_signed(origin)?;
			Self::check_authorization(&account, &authorization)?;
			let current =
				Registrations::<T>::get(&authorization.group).ok_or(Error::<T>::NotRegistered)?;
			T::CallFilter::ensure_allowed(&account, &call, Some(&authorization.group))?;

			let security_call = Call::<T>::execute {
				account: account.clone(),
				call: call.clone(),
				authorization: authorization.clone(),
				approvals: BoundedVec::default(),
			}
			.into();
			let signers = Self::verify_approvals(&security_call, &approvals)?;
			Self::ensure_main_consent(&submitter, &account, &signers)?;
			ensure!(Self::has_quorum(&current.policy, &signers), Error::<T>::ApprovalRequired);

			Self::consume_nonce(&authorization)?;
			let inspection_weight = T::CallFilter::weight(&call);
			let execution_weight = <T as Config>::WeightInfo::execute(call.encoded_size() as u32);
			let mut info = call.get_dispatch_info();
			let withdrawal_weight = T::CallDispatcher::weight(&call);
			info.call_weight.saturating_accrue(withdrawal_weight);
			let result = T::CallDispatcher::dispatch(
				*call,
				frame_system::RawOrigin::Signed(account.clone()).into(),
				false,
			);
			let actual_weight = extract_actual_weight(&result, &info);
			Self::deposit_event(Event::Executed {
				account,
				nonce: authorization.nonce,
				result: result.map(|_| ()).map_err(|error| error.error),
			});
			Ok(Some(
				execution_weight
					.saturating_add(Self::approval_weight(&approvals))
					.saturating_add(inspection_weight)
					.saturating_add(actual_weight),
			)
			.into())
		}

		/// Complete an accepted policy replacement after its tick window. Anyone may pay the
		/// submission fee; all authority and new-key acceptance was captured at scheduling.
		#[pallet::call_index(3)]
		#[pallet::weight(<T as Config>::WeightInfo::complete_policy_update())]
		pub fn complete_policy_update(
			origin: OriginFor<T>,
			account: T::AccountId,
			update_nonce: u64,
		) -> DispatchResult {
			ensure_signed(origin)?;
			Self::ensure_default(&account)?;
			let pending =
				PendingPolicyUpdates::<T>::get(&account).ok_or(Error::<T>::UnknownPolicyUpdate)?;
			ensure!(pending.nonce == update_nonce, Error::<T>::UnknownPolicyUpdate);
			ensure!(
				T::CurrentTick::get() >= pending.execute_after_tick,
				Error::<T>::RecoveryDelayActive
			);
			let current = Registrations::<T>::get(&account).ok_or(Error::<T>::NotRegistered)?;
			ensure!(
				Some(current.policy).using_encoded(blake2_256) == pending.previous_policy_hash,
				Error::<T>::StalePolicy
			);
			Self::validate_policy(&account, &pending.policy)?;

			Self::store_policy(&account, pending.policy)?;
			// Invalidate signatures collected during the waiting period, even if the policy
			// later returns to an older configuration. Unrelated operations need not stop.
			let nonce = NextNonce::<T>::get(&account)
				.checked_add(1)
				.ok_or(Error::<T>::CounterExhausted)?;
			NextNonce::<T>::insert(&account, nonce);
			Self::deposit_event(Event::PolicyUpdated { account });
			Ok(())
		}

		/// Main plus either current authority can veto or withdraw the exact pending update.
		#[pallet::call_index(4)]
		#[pallet::weight(
			<T as Config>::WeightInfo::cancel_policy_update()
				.saturating_add(Pallet::<T>::approval_weight(approvals))
		)]
		pub fn cancel_policy_update(
			origin: OriginFor<T>,
			account: T::AccountId,
			update_nonce: u64,
			authorization: Authorization<T>,
			approvals: BoundedVec<Approval<T>, T::MaxApprovals>,
		) -> DispatchResult {
			let submitter = ensure_signed(origin)?;
			Self::ensure_default(&account)?;
			Self::check_authorization(&account, &authorization)?;
			let pending =
				PendingPolicyUpdates::<T>::get(&account).ok_or(Error::<T>::UnknownPolicyUpdate)?;
			ensure!(pending.nonce == update_nonce, Error::<T>::UnknownPolicyUpdate);
			let current = Registrations::<T>::get(&account).ok_or(Error::<T>::NotRegistered)?;
			let call = Call::<T>::cancel_policy_update {
				account: account.clone(),
				update_nonce,
				authorization: authorization.clone(),
				approvals: BoundedVec::default(),
			}
			.into();
			let signers = Self::verify_approvals(&call, &approvals)?;
			Self::ensure_main_consent(&submitter, &account, &signers)?;
			let recovery_approved =
				Self::recovery_approved(&current.policy.recovery_account, &submitter, &signers);
			ensure!(
				recovery_approved || Self::has_quorum(&current.policy, &signers),
				Error::<T>::ApprovalRequired
			);

			Self::clear_pending_policy(&account);
			Self::consume_nonce(&authorization)?;
			Self::deposit_event(Event::PolicyUpdateCancelled { account, nonce: update_nonce });
			Ok(())
		}

		/// Associate wallets with this financial group, independently of operational permissions.
		/// Every newly associated wallet signs this exact call, including empty wallets.
		/// Protected groups also require quorum.
		/// This works without enrolling an approval policy.
		/// Cannot be nested inside an approved `execute` call.
		#[pallet::call_index(5)]
		#[pallet::weight(
			<T as Config>::WeightInfo::link_accounts()
				.saturating_add(Pallet::<T>::wallet_update_weight(linked_accounts.len() as u32))
				.saturating_add(Pallet::<T>::approval_weight(approvals))
		)]
		pub fn link_accounts(
			origin: OriginFor<T>,
			account: T::AccountId,
			linked_accounts: BoundedVec<T::AccountId, T::MaxLinkedAccounts>,
			authorization: Authorization<T>,
			approvals: BoundedVec<Approval<T>, T::MaxApprovals>,
		) -> DispatchResult {
			let submitter = ensure_signed(origin)?;
			Self::ensure_default(&account)?;
			Self::check_authorization(&account, &authorization)?;

			let call = Call::<T>::link_accounts {
				account: account.clone(),
				linked_accounts: linked_accounts.clone(),
				authorization: authorization.clone(),
				approvals: BoundedVec::default(),
			}
			.into();
			let signers = Self::verify_approvals(&call, &approvals)?;
			Self::ensure_main_consent(&submitter, &account, &signers)?;
			if let Some(registration) = Registrations::<T>::get(&account) {
				ensure!(
					Self::has_quorum(&registration.policy, &signers),
					Error::<T>::ApprovalRequired
				);
			}
			for wallet in &linked_accounts {
				if Self::default_account(wallet) != account {
					ensure!(
						ApprovalSigner::from(wallet.clone()).is_approved_by(&signers),
						Error::<T>::ApprovalRequired
					);
				}
			}

			Self::extend_group(&account, &linked_accounts, false)?;
			ManagedWalletOwnerByAccount::<T>::insert(&account, &account);
			Self::consume_nonce(&authorization)?;
			Self::deposit_event(Event::AccountsLinked {
				account,
				wallets: linked_accounts.into_inner(),
			});
			Ok(())
		}

		/// Remove settled wallets from financial membership without changing operational roles.
		/// Cannot be nested inside an approved `execute` call.
		#[pallet::call_index(6)]
		#[pallet::weight(
			<T as Config>::WeightInfo::link_accounts()
				.saturating_add(Pallet::<T>::wallet_update_weight(0))
				.saturating_add(Pallet::<T>::approval_weight(approvals))
				.saturating_add(CommitmentWeights::<T>::ensure_wallet_is_empty().saturating_mul(linked_accounts.len() as u64))
				.saturating_add(CommitmentWeights::<T>::ensure_wallets_can_leave(linked_accounts.len() as u32))
				.saturating_add(CommitmentWeights::<T>::on_accounts_unlinked(linked_accounts.len() as u32))
		)]
		pub fn unlink_accounts(
			origin: OriginFor<T>,
			account: T::AccountId,
			linked_accounts: BoundedVec<T::AccountId, T::MaxLinkedAccounts>,
			authorization: Authorization<T>,
			approvals: BoundedVec<Approval<T>, T::MaxApprovals>,
		) -> DispatchResult {
			let submitter = ensure_signed(origin)?;
			Self::ensure_default(&account)?;
			Self::check_authorization(&account, &authorization)?;

			let call = Call::<T>::unlink_accounts {
				account: account.clone(),
				linked_accounts: linked_accounts.clone(),
				authorization: authorization.clone(),
				approvals: BoundedVec::default(),
			}
			.into();
			let signers = Self::verify_approvals(&call, &approvals)?;
			Self::ensure_main_consent(&submitter, &account, &signers)?;
			if let Some(registration) = Registrations::<T>::get(&account) {
				ensure!(
					Self::has_quorum(&registration.policy, &signers),
					Error::<T>::ApprovalRequired
				);
			}
			Self::remove_group_accounts(&account, &linked_accounts)?;
			Self::consume_nonce(&authorization)?;
			Self::deposit_event(Event::AccountsUnlinked {
				account,
				wallets: linked_accounts.into_inner(),
			});
			Ok(())
		}
	}
}

impl<T: Config> From<Error<T>> for TransactionValidityError {
	fn from(error: Error<T>) -> Self {
		let encoded = error.encode();
		InvalidTransaction::Custom(100u8.saturating_add(encoded[0])).into()
	}
}

/// Mandatory enforcement for ordinary signed native calls, including their wrapper origins.
#[derive(Encode, Decode, DecodeWithMemTracking, DefaultNoBound, Clone, Eq, PartialEq, TypeInfo)]
#[scale_info(skip_type_params(T))]
pub struct CheckAccountSecurity<T> {
	_marker: PhantomData<T>,
}

impl<T: Config + Send + Sync> core::fmt::Debug for CheckAccountSecurity<T> {
	fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
		f.write_str("CheckAccountSecurity")
	}
}

impl<T: Config + Send + Sync> CheckAccountSecurity<T> {
	pub fn new() -> Self {
		Self::default()
	}
}

impl<T: Config + Send + Sync> TransactionExtension<RuntimeCallOf<T>> for CheckAccountSecurity<T> {
	const IDENTIFIER: &'static str = "CheckAccountSecurity";
	type Implicit = ();
	type Val = ();
	type Pre = ();

	fn weight(&self, call: &RuntimeCallOf<T>) -> Weight {
		T::CallFilter::weight(call)
	}

	fn validate(
		&self,
		origin: DispatchOriginOf<RuntimeCallOf<T>>,
		call: &RuntimeCallOf<T>,
		_info: &DispatchInfoOf<RuntimeCallOf<T>>,
		_len: usize,
		_self_implicit: (),
		_inherited_implication: &impl Implication,
		_source: TransactionSource,
	) -> ValidateResult<(), RuntimeCallOf<T>> {
		if let Some(signer) = origin.as_signer() {
			Pallet::<T>::ensure_authorized(signer, call)?;
		}
		Ok((ValidTransaction::default(), (), origin))
	}

	// Inclusion runs validate again immediately before prepare; pool validation is not reused.
	sp_runtime::impl_tx_ext_default!(RuntimeCallOf<T>; prepare);
}

impl<T: Config> Pallet<T> {
	pub fn ensure_authorized(
		signer: &T::AccountId,
		call: &RuntimeCallOf<T>,
	) -> Result<(), Error<T>> {
		T::CallFilter::ensure_allowed(signer, call, None)
	}

	/// Check owner consent and runtime-selected requirements for one resolved call.
	/// Returns false for AccountSecurity entry points, which enforce their own proofs.
	pub fn check_call_requirements(
		call: &RuntimeCallOf<T>,
		context: &AuthorizationContext<T>,
		depth: u32,
		is_leaf: bool,
		requirements: Vec<CallRequirement<T::AccountId>>,
		inspection: &mut AuthorizationInspection<T::AccountId>,
	) -> Result<bool, Error<T>> {
		let security: Option<&Call<T>> = call.is_sub_type();
		if let Some(security) = security {
			ensure!(context.authorized_group.is_none(), Error::<T>::UnsupportedComposition);
			if let Call::link_accounts { account, linked_accounts, .. } |
			Call::unlink_accounts { account, linked_accounts, .. } = security
			{
				let group = Self::default_account(account);
				let protected = Registrations::<T>::contains_key(&group);
				if protected {
					for wallet in linked_accounts {
						if matches!(security, Call::link_accounts { .. }) &&
							Self::default_account(wallet) == group
						{
							continue
						}
						inspection.changed_memberships.insert(wallet.clone());
					}
				}
				inspection.touches_protection |= protected;
				inspection.authorization_calls = inspection.authorization_calls.saturating_add(1);
				return Ok(false)
			}
			if depth != 0 {
				// Only recovery origins may come through native Proxy/Multisig. Main-account
				// consent must still be a real detached proof, never an inherited proxy origin.
				let recovery_origin = match security {
					Call::register { recovery_account, .. } =>
						recovery_account.matches_origin(&context.account),
					Call::update_policy { account, recovery_account, .. } =>
						recovery_account.matches_origin(&context.account) ||
							Registrations::<T>::get(account).is_some_and(|registration| {
								registration
									.policy
									.recovery_account
									.matches_origin(&context.account)
							}),
					Call::cancel_policy_update { account, .. } => Registrations::<T>::get(account)
						.is_some_and(|registration| {
							registration.policy.recovery_account.matches_origin(&context.account)
						}),
					_ => return Err(Error::<T>::UnsupportedComposition),
				};
				if !recovery_origin {
					return Err(Error::<T>::IndirectAuthorization)
				}
				inspection.authorization_calls = inspection.authorization_calls.saturating_add(1);
				inspection.changes_authority = true;
				inspection.touches_protection = true;
			}
			return Ok(false)
		}

		let checks_authorization = !requirements.is_empty();
		for requirement in requirements {
			if let CallRequirement::RequireApproval(account) |
			CallRequirement::CheckProtectionForBatch(account) = &requirement
			{
				ensure!(
					!inspection.changed_memberships.contains(account),
					Error::<T>::UnsupportedComposition
				);
			}

			match requirement {
				CallRequirement::ChangesMultisigApprovals(account) => {
					inspection.changes_authority = true;
					if !inspection.touches_protection {
						inspection.touches_protection =
							Self::approval_status(&account, context) != ApprovalStatus::Unprotected;
					}
				},
				CallRequirement::RequireAccountLinkApproval(participants) => {
					let authorized_registration =
						context.authorized_group.as_ref().and_then(Registrations::<T>::get);

					for participant in participants {
						let default_account = Self::default_account(&participant);
						let Some(registration) = Registrations::<T>::get(default_account) else {
							continue
						};
						inspection.touches_protection = true;

						let Some(authorized_registration) = &authorized_registration else {
							inspection.missing_approval |= context.executes;
							continue
						};

						if authorized_registration.policy != registration.policy {
							return Err(Error::<T>::IncompatibleAccountProtection)
						}
					}
				},
				CallRequirement::RequireApproval(account) => {
					match Self::approval_status(&account, context) {
						ApprovalStatus::Unprotected => {},
						ApprovalStatus::Approved => {
							inspection.touches_protection = true;
						},
						ApprovalStatus::Missing => {
							inspection.touches_protection = true;
							inspection.missing_approval |= context.executes;
						},
					}
				},
				CallRequirement::CheckProtectionForBatch(account) => {
					if !inspection.touches_protection {
						inspection.touches_protection =
							Self::approval_status(&account, context) != ApprovalStatus::Unprotected;
					}
				},
				CallRequirement::ChangesAuthorization => {
					// A verified approval binds the entire batch, including its authority changes.
					if Self::approval_status(&context.account, context) != ApprovalStatus::Approved
					{
						inspection.changes_authority = true;
					}
				},
			}
		}

		if is_leaf && checks_authorization {
			inspection.authorization_calls = inspection.authorization_calls.saturating_add(1);
		}
		Ok(true)
	}

	/// Reject a composition whose earlier authority changes can invalidate later checks,
	/// then require approval for every protected operation that can execute.
	pub fn ensure_inspection_authorized(
		inspection: &AuthorizationInspection<T::AccountId>,
	) -> Result<(), Error<T>> {
		if inspection.authorization_calls > 1 && inspection.changes_authority {
			ensure!(!inspection.touches_protection, Error::<T>::UnsupportedComposition);
		}
		ensure!(!inspection.missing_approval, Error::<T>::ApprovalRequired);

		Ok(())
	}

	/// Native transaction signing bytes for this call with approvals removed. Use the runtime's
	/// fixed nonce-zero, immortal, zero-tip signing context, not the relayer's transaction context.
	/// Runtime/genesis binding and the native short-payload hashing rule are preserved.
	pub fn approval_payload(
		call: &RuntimeCallOf<T>,
		with_metadata_hash: bool,
	) -> Result<Vec<u8>, Error<T>> {
		let security: Option<&Call<T>> = call.is_sub_type();
		let Some(security) = security else {
			let canonical = T::CallFilter::canonical_operational_registration(call)
				.ok_or(Error::<T>::InvalidSigningPayload)?;
			return T::SigningPayload::signing_payload(canonical, with_metadata_hash)
				.map_err(|_| Error::<T>::InvalidSigningPayload)
		};
		let mut canonical = security.clone();
		match &mut canonical {
			Call::register { approvals, .. } |
			Call::link_accounts { approvals, .. } |
			Call::unlink_accounts { approvals, .. } |
			Call::update_policy { approvals, .. } |
			Call::cancel_policy_update { approvals, .. } |
			Call::execute { approvals, .. } => approvals.clear(),
			_ => return Err(Error::<T>::InvalidSigningPayload),
		}
		T::SigningPayload::signing_payload(canonical.into(), with_metadata_hash)
			.map_err(|_| Error::<T>::InvalidSigningPayload)
	}

	/// Charge each proof's scheme; composites include the maximum three component verifications.
	/// Management measurements still retain their native proofs as a conservative base.
	pub fn approval_weight(approvals: &[Approval<T>]) -> Weight {
		let mut ed25519 = 0;
		let mut sr25519 = 0;
		let mut ecdsa = 0;
		let mut eth = 0;
		let mut p256 = 0;
		let mut composite = 0;
		let mut ml_dsa87 = 0;
		let mut slh_dsa = 0;

		for approval in approvals {
			match approval.signature.as_ref() {
				ApprovalSignature::Ed25519(_) => ed25519 += 1,
				ApprovalSignature::Sr25519(_) => sr25519 += 1,
				ApprovalSignature::Ecdsa(_) => ecdsa += 1,
				ApprovalSignature::Eth(_) => eth += 1,
				ApprovalSignature::P256(_) => p256 += 1,
				ApprovalSignature::Composite(proof) => {
					composite += 1;
					for signature in &proof.signatures {
						match signature {
							KeySignature::MlDsa87(_) => ml_dsa87 += 1,
							KeySignature::SlhDsaSha2256s(_) => slh_dsa += 1,
							_ => {},
						}
					}
				},
			}
		}

		let verifiers = [
			(ed25519, <T as Config>::WeightInfo::verify_ed25519 as fn(u32) -> Weight),
			(sr25519, <T as Config>::WeightInfo::verify_sr25519),
			(ecdsa, <T as Config>::WeightInfo::verify_ecdsa),
			(eth, <T as Config>::WeightInfo::verify_eth),
			(p256, <T as Config>::WeightInfo::verify_p256),
			(composite, <T as Config>::WeightInfo::verify_composite),
			(ml_dsa87, <T as Config>::WeightInfo::verify_ml_dsa87),
			(slh_dsa, <T as Config>::WeightInfo::verify_slh_dsa_sha2_256s),
		];
		verifiers
			.into_iter()
			.filter(|(count, _)| *count != 0)
			.fold(Weight::zero(), |weight, (count, verify)| weight.saturating_add(verify(count)))
	}

	fn check_authorization(
		account: &T::AccountId,
		authorization: &Authorization<T>,
	) -> Result<(), Error<T>> {
		ensure!(Self::default_account(account) == authorization.group, Error::<T>::StalePolicy);
		ensure!(
			NextNonce::<T>::get(&authorization.group) == authorization.nonce,
			Error::<T>::InvalidNonce
		);
		ensure!(authorization.nonce < u64::MAX, Error::<T>::CounterExhausted);

		let now = System::<T>::block_number();
		ensure!(now <= authorization.expires_at, Error::<T>::InvalidExpiry);
		ensure!(
			authorization.expires_at <= now.saturating_add(T::MaxApprovalLifetime::get()),
			Error::<T>::InvalidExpiry
		);

		let policy =
			Registrations::<T>::get(&authorization.group).map(|registration| registration.policy);
		ensure!(
			policy.using_encoded(blake2_256) == authorization.policy_hash,
			Error::<T>::StalePolicy
		);
		Ok(())
	}

	fn verify_approvals(
		call: &RuntimeCallOf<T>,
		approvals: &[Approval<T>],
	) -> Result<Vec<ApprovalSigner<T::AccountId>>, Error<T>> {
		let plain_payload = if approvals.iter().any(|approval| !approval.with_metadata_hash) {
			Self::approval_payload(call, false)?
		} else {
			vec![]
		};
		let metadata_payload = if approvals.iter().any(|approval| approval.with_metadata_hash) {
			Self::approval_payload(call, true)?
		} else {
			vec![]
		};

		let mut signers = vec![];
		for approval in approvals {
			ensure!(
				!signers
					.iter()
					.any(|signer: &ApprovalSigner<T::AccountId>| signer.id == approval.signer),
				Error::<T>::DuplicateApproval
			);
			let payload =
				if approval.with_metadata_hash { &metadata_payload } else { &plain_payload };
			ensure!(
				approval.signature.verify(payload.as_slice(), &approval.signer),
				Error::<T>::InvalidSignature
			);
			signers.push(ApprovalSigner {
				id: approval.signer.clone(),
				kind: approval.signature.as_ref().kind(),
			});
		}
		Ok(signers)
	}

	fn ensure_main_consent(
		submitter: &T::AccountId,
		account: &T::AccountId,
		signers: &[ApprovalSigner<T::AccountId>],
	) -> Result<(), Error<T>> {
		ensure!(
			submitter == account || ApprovalSigner::from(account.clone()).is_approved_by(signers),
			Error::<T>::ApprovalRequired
		);
		Ok(())
	}

	/// A wallet's own signature can reclaim its empty financial identity. Other groups' balances,
	/// accounting and policies stay with their existing default; primary operator roles cannot
	/// move.
	fn reclaim_empty_account(account: &T::AccountId) -> DispatchResult {
		if T::CallFilter::primary_account(account) != *account {
			return Ok(())
		}
		if ManagedWalletOwnerByAccount::<T>::get(account).is_some_and(|owner| owner != *account) {
			let default = Self::default_account(account);
			let accounts = core::slice::from_ref(account);
			T::AccountCommitments::ensure_wallet_is_empty(account)?;
			T::AccountCommitments::ensure_wallets_can_leave(&default, accounts)?;
			T::AccountCommitments::on_accounts_unlinked(&default, accounts)?;
			AccountsByDefaultAccount::<T>::mutate(default, |members| {
				members.remove(account);
			});
			ManagedWalletOwnerByAccount::<T>::remove(account);
		}
		Ok(())
	}

	fn consume_nonce(authorization: &Authorization<T>) -> Result<(), Error<T>> {
		let next = authorization.nonce.checked_add(1).ok_or(Error::<T>::CounterExhausted)?;
		NextNonce::<T>::insert(&authorization.group, next);
		Ok(())
	}

	fn has_quorum(policy: &Policy<T>, signers: &[ApprovalSigner<T::AccountId>]) -> bool {
		let quorum = usize::from(policy.quorum);
		policy
			.signers
			.iter()
			.filter(|signer| signer.is_approved_by(signers))
			.take(quorum)
			.count() == quorum
	}

	fn recovery_approved(
		recovery: &ApprovalSigner<T::AccountId>,
		submitter: &T::AccountId,
		signers: &[ApprovalSigner<T::AccountId>],
	) -> bool {
		recovery.matches_origin(submitter) || recovery.is_approved_by(signers)
	}

	fn store_policy(account: &T::AccountId, policy: Policy<T>) -> DispatchResult {
		let previous = Registrations::<T>::get(account);

		// Acquire replacement ownership first: a shared unfunded signer must never be
		// reaped between its pending/old policy and its new active policy.
		Self::retain_policy_accounts(&policy);
		Self::clear_pending_policy(account);

		let old_deposit =
			previous.as_ref().map(|registration| registration.deposit).unwrap_or_default();
		let deposit = Self::storage_deposit(policy.signers.len() + 1);
		if deposit > old_deposit {
			T::SecurityCurrency::reserve(account, deposit - old_deposit)?;
		} else {
			T::SecurityCurrency::unreserve(account, old_deposit - deposit);
		}

		if let Some(previous) = previous {
			Self::release_policy_accounts(&previous.policy);
		}
		Registrations::<T>::insert(account, Registration { policy, deposit });
		Ok(())
	}

	fn clear_pending_policy(account: &T::AccountId) {
		if let Some(pending) = PendingPolicyUpdates::<T>::take(account) {
			T::SecurityCurrency::unreserve(account, pending.deposit);
			Self::release_policy_accounts(&pending.policy);
		}
	}

	/// Each active or pending policy owns one sufficient reference per independent authority.
	/// This pays for a balance-free System record without granting provider-dependent consumers.
	fn retain_policy_accounts(policy: &Policy<T>) {
		for signer in policy.signers.iter().chain(once(&policy.recovery_account)) {
			if !matches!(signer.kind, ApprovalKind::Classical | ApprovalKind::Account) {
				continue;
			}
			let account = &signer.id;
			System::<T>::inc_sufficients(account);
			SystemAccount::<T>::mutate(account, |record| {
				if record.nonce.is_zero() {
					record.nonce = One::one();
				}
			});
		}
	}

	fn release_policy_accounts(policy: &Policy<T>) {
		for signer in policy.signers.iter().chain(once(&policy.recovery_account)) {
			if !matches!(signer.kind, ApprovalKind::Classical | ApprovalKind::Account) {
				continue;
			}
			let account = &signer.id;
			System::<T>::dec_sufficients(account);
		}
	}

	fn validate_policy(group: &T::AccountId, policy: &Policy<T>) -> Result<(), Error<T>> {
		let recovery = &policy.recovery_account;
		ensure!(recovery.id != *group, Error::<T>::KeysNotIndependent);
		ensure!(Self::default_account(&recovery.id) != *group, Error::<T>::KeysNotIndependent);
		ensure!(policy.quorum > 0, Error::<T>::InvalidPolicy);
		ensure!(usize::from(policy.quorum) <= policy.signers.len(), Error::<T>::InvalidPolicy);
		ensure!(
			policy.signers.windows(2).all(|pair| pair[0].id < pair[1].id),
			Error::<T>::InvalidPolicy
		);

		for signer in &policy.signers {
			ensure!(signer.id != *group, Error::<T>::KeysNotIndependent);
			ensure!(signer.id != recovery.id, Error::<T>::KeysNotIndependent);
			ensure!(Self::default_account(&signer.id) != *group, Error::<T>::KeysNotIndependent);
		}
		Ok(())
	}

	fn ensure_default(account: &T::AccountId) -> Result<(), Error<T>> {
		ensure!(Self::default_account(account) == *account, Error::<T>::NotDefaultAccount);
		Ok(())
	}

	fn storage_deposit(signers: usize) -> u128 {
		<T as Config>::DepositBase::get()
			.saturating_add(T::DepositPerSigner::get().saturating_mul(signers as u128))
	}

	fn approval_status(
		account: &T::AccountId,
		context: &AuthorizationContext<T>,
	) -> ApprovalStatus {
		let group = Self::default_account(account);
		if !Registrations::<T>::contains_key(&group) {
			return ApprovalStatus::Unprotected
		}
		if context.authorized_group.as_ref() == Some(&group) {
			ApprovalStatus::Approved
		} else {
			ApprovalStatus::Missing
		}
	}
}

pub struct ProviderWeights<T>(PhantomData<T>);
impl<T: Config> OperationalRegistrationHookWeightInfo for ProviderWeights<T> {
	fn on_operational_registration() -> Weight {
		<T as Config>::WeightInfo::on_operational_registration()
			.max(<T as Config>::WeightInfo::on_operational_registration_existing())
			.saturating_add(Pallet::<T>::wallet_update_weight(0))
	}
}

impl<T: Config> OperationalRegistrationProvider<T::AccountId, RuntimeCallOf<T>> for Pallet<T> {
	type Consent = OperationalRegistrationConsent<T>;

	fn registration_weight(consent: &Self::Consent) -> Weight {
		let wallets = T::MaxLinkedAccounts::get();
		<ProviderWeights<T> as OperationalRegistrationHookWeightInfo>::on_operational_registration()
			.saturating_add(CommitmentWeights::<T>::merge_account_records(
				consent.linked_accounts.len() as u32,
			))
			.saturating_add(Self::approval_weight(&consent.approvals))
			.saturating_add(
				<ProviderWeights<T> as AccountSecurityProviderWeightInfo>::linked_accounts()
					.saturating_mul(3),
			)
			.saturating_add(
				ProviderWeights::<T>::default_account().saturating_mul(u64::from(wallets + 3)),
			)
			.saturating_add(CommitmentWeights::<T>::ensure_wallet_is_empty().saturating_mul(3))
			.saturating_add(CommitmentWeights::<T>::ensure_wallets_can_leave(1).saturating_mul(3))
			.saturating_add(CommitmentWeights::<T>::on_accounts_unlinked(1).saturating_mul(3))
			.saturating_add(T::CallFilter::primary_account_weight().saturating_mul(3))
			.saturating_add(T::DbWeight::get().reads_writes(3, 3))
	}

	fn register_group(call: &RuntimeCallOf<T>) -> DispatchResult {
		let (participants, consent) = T::CallFilter::operational_registration(call)
			.ok_or(Error::<T>::InvalidSigningPayload)?;
		let default = &participants[1];
		let OperationalRegistrationConsent { linked_accounts, authorization, approvals } = consent;
		let signers = Self::verify_approvals(call, approvals)?;
		for participant in &participants {
			ensure!(
				ApprovalSigner::from(participant.clone()).is_approved_by(&signers),
				Error::<T>::ApprovalRequired
			);
		}
		for participant in &participants {
			if !participants.contains(&Self::default_account(participant)) {
				Self::reclaim_empty_account(participant)?;
			}
		}
		let groups = participants.iter().map(Self::default_account).collect::<Vec<_>>();
		ensure!(groups.contains(&authorization.group), Error::<T>::StalePolicy);
		Self::check_authorization(&authorization.group, authorization)?;

		let registration = Registrations::<T>::get(&authorization.group);
		for group in &groups {
			if let Some(existing) = Registrations::<T>::get(group) {
				ensure!(
					registration
						.as_ref()
						.is_some_and(|authorized| authorized.policy == existing.policy),
					Error::<T>::IncompatibleAccountProtection
				);
			}
		}
		if let Some(registration) = registration {
			ensure!(Self::has_quorum(&registration.policy, &signers), Error::<T>::ApprovalRequired);
		}

		let mut new_wallets = Vec::new();
		for wallet in linked_accounts {
			if groups.contains(&Self::default_account(wallet)) || participants.contains(wallet) {
				continue
			}
			ensure!(
				ApprovalSigner::from(wallet.clone()).is_approved_by(&signers),
				Error::<T>::ApprovalRequired
			);
			new_wallets.push(wallet.clone());
		}

		Self::consume_nonce(authorization)?;
		Self::link_operational_group(default, &participants)?;
		Self::extend_group(default, linked_accounts, true)?;
		if !new_wallets.is_empty() {
			Self::deposit_event(Event::AccountsLinked {
				account: default.clone(),
				wallets: new_wallets,
			});
		}
		Ok(())
	}

	#[cfg(feature = "runtime-benchmarks")]
	fn benchmark_consent(default: &T::AccountId) -> Self::Consent {
		let group = Self::default_account(default);
		let policy = Registrations::<T>::get(&group).map(|registration| registration.policy);
		OperationalRegistrationConsent {
			authorization: Authorization {
				nonce: NextNonce::<T>::get(&group),
				group,
				expires_at: System::<T>::block_number(),
				policy_hash: policy.using_encoded(blake2_256),
			},
			linked_accounts: Default::default(),
			approvals: Default::default(),
		}
	}
}

impl<T: Config> OperationalRegistrationHook<T::AccountId> for Pallet<T> {
	type Weights = ProviderWeights<T>;

	fn on_operational_registration(
		default_account: &T::AccountId,
		participants: &[T::AccountId],
	) -> DispatchResult {
		Self::link_operational_group(default_account, participants)
	}
}

impl<T: Config> Pallet<T> {
	fn link_operational_group(
		default_account: &T::AccountId,
		participants: &[T::AccountId],
	) -> DispatchResult {
		let mut accounts = participants.to_vec();
		accounts.push(default_account.clone());
		accounts.sort();
		accounts.dedup();

		let mut members = BoundedBTreeSet::<T::AccountId, T::MaxLinkedAccounts>::new();
		for account in &accounts {
			let group = Self::default_account(account);
			ensure!(accounts.contains(&group), Error::<T>::ManagedWalletAlreadyLinked);
			for wallet in Self::linked_accounts(&group) {
				members.try_insert(wallet).map_err(|_| Error::<T>::TooManyLinkedAccounts)?;
			}
		}
		let mut registrations: Vec<(T::AccountId, Registration<T>)> = vec![];
		let mut next_nonces = vec![];
		for account in &accounts {
			let nonce = NextNonce::<T>::get(account)
				.checked_add(1)
				.ok_or(Error::<T>::CounterExhausted)?;
			next_nonces.push((account.clone(), nonce));

			let Some(registration) = Registrations::<T>::get(account) else { continue };
			if let Some((_, existing)) = registrations.first() {
				ensure!(
					existing.policy == registration.policy,
					Error::<T>::IncompatibleAccountProtection
				);
			}
			registrations.push((account.clone(), registration));
		}

		if let Some((_, registration)) = registrations.first() {
			let policy = &registration.policy;
			for account in &accounts {
				Self::validate_policy(account, policy)?;
			}
			// Incoming roles may not have a reverse entry yet. Their keys still cannot be
			// independent approval or recovery factors for the combined group.
			for wallet in &members {
				ensure!(wallet != &policy.recovery_account.id, Error::<T>::KeysNotIndependent);
				ensure!(
					!policy.signers.iter().any(|signer| &signer.id == wallet),
					Error::<T>::KeysNotIndependent
				);
			}

			Self::store_policy(default_account, policy.clone())?;
			for (account, registration) in &registrations {
				if account == default_account {
					continue
				}
				Registrations::<T>::remove(account);
				T::SecurityCurrency::unreserve(account, registration.deposit);
				Self::release_policy_accounts(&registration.policy);
			}
			Self::deposit_event(Event::GroupLinked { default_account: default_account.clone() });
		}

		for wallet in &members {
			ManagedWalletOwnerByAccount::<T>::insert(wallet, default_account);
		}
		for account in &accounts {
			if account != default_account {
				AccountsByDefaultAccount::<T>::remove(account);
			}
		}
		AccountsByDefaultAccount::<T>::insert(default_account, members);

		for (account, nonce) in next_nonces {
			Self::clear_pending_policy(&account);
			NextNonce::<T>::insert(account, nonce);
		}
		Ok(())
	}
}

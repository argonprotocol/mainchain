#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;

use alloc::boxed::Box;
pub use argon_notary_audit::VerifyError as NotebookVerifyError;
pub use pallet::*;
use pallet_prelude::*;
pub use weights::*;

#[cfg(test)]
mod mock;

#[cfg(test)]
mod tests;

#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;
pub mod weights;

#[frame_support::pallet]
pub mod pallet {
	use alloc::collections::{btree_map::BTreeMap, btree_set::BTreeSet};
	use sp_core::crypto::AccountId32;
	use tracing::{info, trace, warn};

	use super::*;
	use argon_notary_audit::{notebook_verify, AccountHistoryLookupError, NotebookHistoryLookup};
	use argon_primitives::{
		inherents::{NotebookInherentData, NotebookInherentError},
		notary::{
			NotaryNotebookAuditSummary, NotaryNotebookAuditSummaryDecoded,
			NotaryNotebookAuditSummaryDetails, NotaryNotebookDetails, NotaryNotebookKeyDetails,
			NotaryNotebookRawVotes, NotaryProvider, NotaryState,
		},
		notebook::{AccountOrigin, Notebook, NotebookHeader},
		AccountOriginUid, BlockSealSpecProvider, BlockVote, ChainTransfer, ChainTransferLookup,
		Digestset, NotebookDigest as NotebookDigestT, NotebookEventHandler, NotebookProvider,
		NotebookSecret, NotebookSecretHash, NotebookVersionPolicy, NotebookVersionRequirement,
		SignedNotebookHeader, TickProvider, TransferToLocalchainId, VotingSchedule,
		NOTEBOOK_VERSION,
	};

	type NotebookDigest = NotebookDigestT<NotebookVerifyError>;

	#[pallet::pallet]
	pub struct Pallet<T>(_);

	/// This pallet is the entry point of notebooks to be submitted to the runtime. From here, there
	/// are multiple pallets that observe the notebooks and act on them. The main activity here is
	/// to confirm the inherent submitted accurately reflects the digest of notebooks, along with
	/// tracking for any notaries that failed audits and need to be locked.
	#[pallet::config]
	pub trait Config:
		polkadot_sdk::frame_system::Config<AccountId = AccountId32, Hash = H256>
	{
		/// Type representing the weight of this pallet
		type WeightInfo: WeightInfo;

		type EventHandler: NotebookEventHandler;

		type NotaryProvider: NotaryProvider<<Self as frame_system::Config>::Block, Self::AccountId>;

		type ChainTransferLookup: ChainTransferLookup<Self::AccountId, Balance>;

		type BlockSealSpecProvider: BlockSealSpecProvider<Self::Block>;
		type TickProvider: TickProvider<Self::Block>;

		type Digests: Get<Result<Digestset<NotebookVerifyError, Self::AccountId>, DispatchError>>;
	}

	const MAX_NOTEBOOK_DETAILS_PER_NOTARY: u32 = 16;

	/// One global compatibility floor and scheduled version deadline, independent of notebook
	/// volume.
	#[pallet::storage]
	pub type MinimumNotebookVersion<T: Config> = StorageValue<_, NotebookVersionPolicy, ValueQuery>;

	/// Double storage map of notary id + notebook # to the change root
	#[pallet::storage]
	pub type NotebookChangedAccountsRootByNotary<T: Config> = StorageDoubleMap<
		Hasher1 = Blake2_128Concat,
		Hasher2 = Twox64Concat,
		Key1 = NotaryId,
		Key2 = NotebookNumber,
		Value = H256,
		QueryKind = OptionQuery,
	>;

	/// Storage map of account origin (notary_id, notebook, account_uid) to the last
	/// notebook containing this account in the changed accounts merkle root
	/// (NotebookChangedAccountsRootByNotary)
	#[pallet::storage]
	pub type AccountOriginLastChangedNotebookByNotary<T: Config> = StorageDoubleMap<
		Hasher1 = Blake2_128Concat,
		Hasher2 = Blake2_128Concat,
		Key1 = NotaryId,
		Key2 = AccountOrigin,
		Value = NotebookNumber,
		QueryKind = OptionQuery,
	>;

	/// List of last few notebook details by notary. The bool is whether the notebook is eligible
	/// for votes (received at correct tick and audit passed)
	#[pallet::storage]
	pub type LastNotebookDetailsByNotary<T: Config> = StorageMap<
		_,
		Blake2_128Concat,
		NotaryId,
		BoundedVec<(NotaryNotebookKeyDetails, bool), ConstU32<MAX_NOTEBOOK_DETAILS_PER_NOTARY>>,
		ValueQuery,
	>;

	/// The notebooks included in this block
	#[pallet::storage]
	pub type BlockNotebooks<T: Config> = StorageValue<_, NotebookDigest, ValueQuery>;

	/// Check if the inherent was included
	#[pallet::storage]
	pub type InherentIncluded<T: Config> = StorageValue<_, bool, ValueQuery>;

	/// Notaries locked for failing audits
	#[pallet::storage]
	#[pallet::getter(fn notary_failed_audit_by_id)]
	pub type NotariesLockedForFailedAudit<T: Config> =
		StorageMap<_, Blake2_128Concat, NotaryId, (NotebookNumber, Tick, NotebookVerifyError)>;

	/// Notaries ready to start reprocessing at a given notebook number
	#[pallet::storage]
	pub type LockedNotaryReadyForReprocess<T: Config> =
		StorageMap<_, Blake2_128Concat, NotaryId, NotebookNumber>;

	#[pallet::event]
	#[pallet::generate_deposit(pub(super) fn deposit_event)]
	pub enum Event<T: Config> {
		NotebookSubmitted {
			notary_id: NotaryId,
			notebook_number: NotebookNumber,
		},
		NotebookAuditFailure {
			notary_id: NotaryId,
			notebook_number: NotebookNumber,
			notebook_hash: H256,
			first_failure_reason: NotebookVerifyError,
		},
		NotebookReadyForReprocess {
			notary_id: NotaryId,
			notebook_number: NotebookNumber,
		},
		MinimumNotebookVersionScheduled {
			version: u16,
			effective_tick: Tick,
		},
		/// Governance advanced past this exact notebook without accepting its financial state.
		NotebookRejected {
			notary_id: NotaryId,
			notebook_number: NotebookNumber,
			notebook_hash: H256,
		},
	}

	#[pallet::error]
	pub enum Error<T> {
		/// This notebook has already been submitted
		DuplicateNotebookNumber,
		/// Notebooks received out of order
		MissingNotebookNumber,
		/// A notebook was already provided at this tick
		NotebookTickAlreadyUsed,
		/// The signature of the notebook is invalid
		InvalidNotebookSignature,
		/// The secret or secret hash of the parent notebook do not match
		InvalidSecretProvided,
		/// Could not decode the scale bytes of the notebook
		CouldNotDecodeNotebook,
		/// The notebook digest was included more than once
		DuplicateNotebookDigest,
		/// The notebook digest was not included
		MissingNotebookDigest,
		/// The notebook digest did not match the included notebooks
		InvalidNotebookDigest,
		/// Multiple inherents provided
		MultipleNotebookInherentsProvided,
		/// Unable to track the notebook change list
		InternalError,
		/// A notebook was submitted for a notary that failed audit, which is not allowed
		NotebookSubmittedForLockedNotary,
		/// The notebook precedes the pending reprocessing boundary.
		InvalidReprocessNotebook,
		/// Invalid notary operator
		InvalidNotaryOperator,
		/// Invalid notebook submission tick
		InvalidNotebookSubmissionTick,
		/// A successful audit was claimed for a version forbidden at this notebook's tick.
		InvalidNotebookVersion,
		/// Governance requested an unknown format or a version no higher than the active minimum.
		InvalidMinimumNotebookVersion,
		/// A new deadline must be later than the current chain tick.
		NotebookVersionDeadlineNotFuture,
		/// The recovery header does not hash to the notebook hash authorized by governance.
		InvalidNotebookHeaderHash,
		/// The recovery header differs from the recorded failure's notebook number or tick.
		NotebookDoesNotMatchFailure,
	}

	#[pallet::hooks]
	impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
		fn on_initialize(_: BlockNumberFor<T>) -> Weight {
			T::DbWeight::get().reads_writes(1, 1)
		}

		fn on_finalize(_: BlockNumberFor<T>) {
			// According to parity, the only way to ensure that a mandatory inherent is included
			// is by checking on block finalization that the inherent set a particular storage item:
			// https://github.com/paritytech/polkadot-sdk/issues/2841#issuecomment-1876040854
			assert!(
				InherentIncluded::<T>::take(),
				"Block invalid, missing inherent `notebooks::submit`"
			);
		}
	}

	#[pallet::call]
	impl<T: Config> Pallet<T> {
		#[pallet::call_index(0)]
		#[pallet::weight((
					T::WeightInfo::submit(notebooks.len() as u32)
						.saturating_add(
							notebooks.iter()
								.map(|notebook| {
									T::WeightInfo::submit_with_account_origins(notebook.header.changed_account_origins.len() as u32)
								})
								.fold(Weight::zero(), Weight::saturating_add)
						)
						.saturating_add(
							notebooks.iter()
								.map(|notebook| {
									T::WeightInfo::submit_with_chain_transfers(notebook.header.chain_transfers.len() as u32)
								})
								.fold(Weight::zero(), Weight::saturating_add)
						)
						.saturating_add(
							notebooks.iter()
								.map(|notebook| {
									T::EventHandler::notebook_submitted_weight(&notebook.header)
								})
								.fold(Weight::zero(), Weight::saturating_add)
						),
					DispatchClass::Mandatory
				))]
		pub fn submit(
			origin: OriginFor<T>,
			notebooks: Vec<SignedNotebookHeader>,
		) -> DispatchResult {
			ensure_none(origin)?;
			info!(
				notebooks = notebooks.len(),
				is_duplicated = InherentIncluded::<T>::get(),
				"Notebook inherent submitted",
			);

			ensure!(!InherentIncluded::<T>::get(), Error::<T>::MultipleNotebookInherentsProvided);

			InherentIncluded::<T>::put(true);

			// CRITICAL NOTE: very important to only have dispatch errors that are from the assembly
			// of the notebooks, not the notebooks themselves. Otherwise, we will stall here as
			// the node doesn't know.

			// Take this value the first time. should reject a second time
			let notebook_digest = T::Digests::get()?.notebooks;

			ensure!(
				notebook_digest.notebooks.len() == notebooks.len(),
				Error::<T>::InvalidNotebookDigest
			);

			let current_tick = T::TickProvider::current_tick();
			let version_requirements = MinimumNotebookVersion::<T>::get();
			let mut notebooks = notebooks;
			notebooks.sort_by(|a, b| a.header.notebook_number.cmp(&b.header.notebook_number));

			for SignedNotebookHeader { header, signature } in notebooks {
				let notebook_number = header.notebook_number;
				let notary_id = header.notary_id;

				trace!(
					?notebook_number,
					?notary_id,
					locked = Self::is_notary_locked_at_tick(notary_id, header.tick),
					"Processing notebook",
				);

				ensure!(header.tick < current_tick, Error::<T>::InvalidNotebookSubmissionTick);
				ensure!(
					!Self::is_notary_locked_at_tick(notary_id, header.tick),
					Error::<T>::NotebookSubmittedForLockedNotary
				);
				let reprocess_notebook_number = LockedNotaryReadyForReprocess::<T>::get(notary_id);
				if let Some(reprocess_notebook_number) = reprocess_notebook_number {
					// Rejection may already have advanced past this boundary. Ordering still
					// requires the next notebook, which must be audited before recovery ends.
					ensure!(
						notebook_number >= reprocess_notebook_number,
						Error::<T>::InvalidReprocessNotebook
					);
				}

				let header_hash = header.hash();

				// Failure case(s): audit not in digest (created by node)
				let did_pass_audit = Self::check_audit_result(
					notary_id,
					notebook_number,
					header.tick,
					header_hash,
					&notebook_digest,
				)
				.inspect_err(|e| {
					warn!(?notebook_number, ?notary_id, ?e, "Notebook audit failed",);
				})?;

				// Failure cases: all based on notebooks not in order of runtime state; controllable
				// by node
				Self::verify_notebook_order(&header).inspect_err(|e| {
					warn!(
						?notebook_number,
						?notary_id,
						?e,
						"Notebook order verification failed for notary",
					);
				})?;

				// Failure case: invalid signature is not possible without bypassing audit
				ensure!(
					T::NotaryProvider::verify_signature(
						notary_id,
						// we validate signatures based on the latest tick
						header.tick,
						&header_hash,
						&signature
					),
					Error::<T>::InvalidNotebookSignature
				);

				if did_pass_audit {
					ensure!(
						header.version >= version_requirements.required_version_at(header.tick),
						Error::<T>::InvalidNotebookVersion
					);
					ensure!(header.version <= NOTEBOOK_VERSION, Error::<T>::InvalidNotebookVersion);
					T::EventHandler::notebook_submitted(&header);

					Self::process_notebook(header);
					if reprocess_notebook_number.is_some() {
						LockedNotaryReadyForReprocess::<T>::remove(notary_id);
					}
				}
				trace!(
					?notary_id,
					?notebook_number,
					did_pass_audit,
					"Notebook processing complete",
				);
			}

			<BlockNotebooks<T>>::put(notebook_digest);
			Ok(())
		}

		#[pallet::call_index(1)]
		#[pallet::weight(T::WeightInfo::unlock())]
		pub fn unlock(origin: OriginFor<T>, notary_id: NotaryId) -> DispatchResult {
			let who = ensure_signed(origin)?;
			let notary_operator = T::NotaryProvider::notary_operator_account_id(notary_id)
				.ok_or(Error::<T>::InvalidNotaryOperator)?;
			ensure!(who == notary_operator, Error::<T>::InvalidNotaryOperator);
			if let Some((notebook_number, _, _)) =
				<NotariesLockedForFailedAudit<T>>::take(notary_id)
			{
				LockedNotaryReadyForReprocess::<T>::insert(notary_id, notebook_number);
				Self::deposit_event(Event::NotebookReadyForReprocess {
					notary_id,
					notebook_number,
				});
			}
			Ok(())
		}

		/// Require a new format from a notebook tick onward. Replacing a deadline preserves the
		/// minimum already required at the time governance changes the setting.
		#[pallet::call_index(2)]
		#[pallet::weight((T::WeightInfo::schedule_minimum_notebook_version(), DispatchClass::Operational))]
		pub fn schedule_minimum_notebook_version(
			origin: OriginFor<T>,
			version: u16,
			effective_tick: Tick,
		) -> DispatchResult {
			ensure_root(origin)?;
			let current_tick = T::TickProvider::current_tick();
			ensure!(effective_tick > current_tick, Error::<T>::NotebookVersionDeadlineNotFuture);
			ensure!(version <= NOTEBOOK_VERSION, Error::<T>::InvalidMinimumNotebookVersion);

			let mut policy = MinimumNotebookVersion::<T>::get();
			let active_version = policy.required_version_at(current_tick);
			ensure!(version > active_version, Error::<T>::InvalidMinimumNotebookVersion);
			policy.minimum_version = active_version;
			policy.scheduled = Some(NotebookVersionRequirement { version, effective_tick });
			MinimumNotebookVersion::<T>::put(policy);
			Self::deposit_event(Event::MinimumNotebookVersionScheduled { version, effective_tick });
			Ok(())
		}

		/// Reject the next notebook using its original header and governance-approved hash.
		/// Root authorizes this exceptional rejection; no successful audit or financial effects
		/// are claimed. Retain only the commitments needed to audit the following notebook.
		/// A lock is optional because an author may have withheld the failed notebook entirely.
		/// Governance must verify that later notebooks remain valid without the rejected state.
		#[pallet::call_index(3)]
		#[pallet::weight((T::WeightInfo::reject_notebook(header.encoded_size() as u32), DispatchClass::Operational))]
		pub fn reject_notebook(
			origin: OriginFor<T>,
			notebook_hash: H256,
			header: Box<NotebookHeader>,
		) -> DispatchResult {
			ensure_root(origin)?;
			ensure!(header.hash() == notebook_hash, Error::<T>::InvalidNotebookHeaderHash);
			ensure!(
				header.tick < T::TickProvider::current_tick(),
				Error::<T>::InvalidNotebookSubmissionTick
			);
			Self::verify_notebook_order(&header)?;

			let notary_id = header.notary_id;
			let notebook_number = header.notebook_number;
			if let Some((failed_notebook, failed_tick, _)) =
				NotariesLockedForFailedAudit::<T>::get(notary_id)
			{
				ensure!(
					notebook_number == failed_notebook,
					Error::<T>::NotebookDoesNotMatchFailure
				);
				ensure!(header.tick == failed_tick, Error::<T>::NotebookDoesNotMatchFailure);
			}
			if let Some(reprocess_notebook) = LockedNotaryReadyForReprocess::<T>::get(notary_id) {
				ensure!(
					notebook_number >= reprocess_notebook,
					Error::<T>::InvalidReprocessNotebook
				);
			}

			LastNotebookDetailsByNotary::<T>::try_mutate(notary_id, |history| {
				if history.is_full() {
					history.pop();
				}
				history
					.try_insert(
						0,
						(
							NotaryNotebookKeyDetails {
								notebook_number,
								tick: header.tick,
								block_votes_root: header.block_votes_root,
								secret_hash: header.secret_hash,
								// A rejected notebook contributes neither votes nor a voting-key
								// reveal.
								parent_secret: None,
							},
							false,
						),
					)
					.map_err(|_| Error::<T>::InternalError)
			})?;
			NotariesLockedForFailedAudit::<T>::remove(notary_id);
			// Existing nodes discard cached audits from the failed notebook before continuing
			// beyond the new checkpoint. The first accepted successor completes reprocessing.
			LockedNotaryReadyForReprocess::<T>::insert(notary_id, notebook_number);
			Self::deposit_event(Event::NotebookRejected {
				notary_id,
				notebook_number,
				notebook_hash,
			});
			Ok(())
		}
	}
	#[pallet::inherent]
	impl<T: Config> ProvideInherent for Pallet<T> {
		type Call = Call<T>;
		type Error = NotebookInherentError;
		const INHERENT_IDENTIFIER: InherentIdentifier =
			argon_primitives::inherents::NOTEBOOKS_INHERENT_IDENTIFIER;

		fn create_inherent(data: &InherentData) -> Option<Self::Call>
		where
			InherentData: NotebookInherentData,
		{
			let notebooks = data
				.notebooks()
				.expect("Could not decode notebooks inherent data")
				.expect("Notebooks inherent data must be provided");

			Some(Call::submit { notebooks })
		}

		fn is_inherent_required(_: &InherentData) -> Result<Option<Self::Error>, Self::Error> {
			Ok(Some(NotebookInherentError::MissingInherent))
		}

		fn is_inherent(call: &Self::Call) -> bool {
			matches!(call, Call::submit { .. })
		}
	}

	#[derive(DefaultNoBound)]
	pub struct LocalchainHistoryLookup<T: Config> {
		pub last_changed_notebooks:
			BTreeMap<(NotaryId, NotebookNumber, AccountOriginUid), NotebookNumber>,
		pub account_changes_root: BTreeMap<(NotaryId, NotebookNumber), H256>,
		pub used_transfers_to_localchain: BTreeSet<TransferToLocalchainId>,
		_marker: PhantomData<T>,
	}
	impl<T: Config> LocalchainHistoryLookup<T> {
		pub fn new() -> Self {
			Default::default()
		}

		pub fn add_audit_summary(&mut self, audit_summary: NotaryNotebookAuditSummaryDecoded) {
			let notary_id = audit_summary.notary_id;
			let notebook_number = audit_summary.notebook_number;
			let details = audit_summary.details;
			for id in details.used_transfers_to_localchain.iter() {
				self.used_transfers_to_localchain.insert(*id);
			}
			self.account_changes_root
				.insert((notary_id, notebook_number), details.changed_accounts_root);
			for account_origin in details.account_changelist.iter() {
				self.last_changed_notebooks.insert(
					(notary_id, account_origin.notebook_number, account_origin.account_uid),
					notebook_number,
				);
			}
		}
	}

	impl<T: Config> NotebookHistoryLookup for LocalchainHistoryLookup<T> {
		fn get_account_changes_root(
			&self,
			notary_id: NotaryId,
			notebook_number: NotebookNumber,
		) -> Result<H256, AccountHistoryLookupError> {
			if let Some(root) = self.account_changes_root.get(&(notary_id, notebook_number)) {
				return Ok(*root);
			}
			<NotebookChangedAccountsRootByNotary<T>>::get(notary_id, notebook_number)
				.ok_or(AccountHistoryLookupError::RootNotFound)
		}

		fn get_last_changed_notebook(
			&self,
			notary_id: NotaryId,
			account_origin: AccountOrigin,
		) -> Result<NotebookNumber, AccountHistoryLookupError> {
			if let Some(notebook) = self.last_changed_notebooks.get(&(
				notary_id,
				account_origin.notebook_number,
				account_origin.account_uid,
			)) {
				return Ok(*notebook);
			}
			<AccountOriginLastChangedNotebookByNotary<T>>::get(notary_id, account_origin)
				.ok_or(AccountHistoryLookupError::LastChangeNotFound)
		}

		fn is_valid_transfer_to_localchain(
			&self,
			notary_id: NotaryId,
			transfer_id: TransferToLocalchainId,
			account_id: &AccountId32,
			amount: Balance,
			for_notebook_tick: Tick,
		) -> Result<bool, AccountHistoryLookupError> {
			if self.used_transfers_to_localchain.contains(&transfer_id) {
				return Err(AccountHistoryLookupError::InvalidTransferToLocalchain);
			}
			if T::ChainTransferLookup::is_valid_transfer_to_localchain(
				notary_id,
				transfer_id,
				account_id,
				amount,
				for_notebook_tick,
			) {
				Ok(true)
			} else {
				Err(AccountHistoryLookupError::InvalidTransferToLocalchain)
			}
		}
	}

	impl<T: Config> Pallet<T> {
		pub fn get_state(notary_id: NotaryId) -> NotaryState<NotebookVerifyError> {
			if let Some((notebook_number, at_tick, failed_audit_reason)) =
				<NotariesLockedForFailedAudit<T>>::get(notary_id)
			{
				return NotaryState::Locked { notebook_number, at_tick, failed_audit_reason };
			}
			if let Some(reprocess_notebook_number) =
				LockedNotaryReadyForReprocess::<T>::get(notary_id)
			{
				return NotaryState::Reactivated { reprocess_notebook_number };
			}

			NotaryState::Active
		}
		/// Verify the notebook order is correct compared to the block state. This can fail as it is
		/// up to the node to do this correctly
		pub(crate) fn verify_notebook_order(header: &NotebookHeader) -> Result<(), DispatchError> {
			let notebook_number = header.notebook_number;
			let notary_notebook_details = <LastNotebookDetailsByNotary<T>>::get(header.notary_id);

			if let Some((parent, _)) = notary_notebook_details.first() {
				ensure!(
					notebook_number != parent.notebook_number,
					Error::<T>::DuplicateNotebookNumber
				);
				ensure!(
					notebook_number == parent.notebook_number + 1,
					Error::<T>::MissingNotebookNumber
				);
				ensure!(parent.tick < header.tick, Error::<T>::NotebookTickAlreadyUsed);
			} else {
				ensure!(notebook_number == 1, Error::<T>::MissingNotebookNumber);
			}
			Ok(())
		}

		/// Look up the audit result in the given digest and check if the audit passed. If it did
		/// not pass, lock the notary and return false.
		///
		/// NOTE: this must ONLY fail for things that are the node's responsibility to check.
		pub(crate) fn check_audit_result(
			notary_id: NotaryId,
			notebook_number: NotebookNumber,
			tick: Tick,
			notebook_hash: H256,
			notebook_digest: &NotebookDigest,
		) -> Result<bool, DispatchError> {
			let digest = notebook_digest
				.notebooks
				.iter()
				.find(|n| {
					n.notary_id == notary_id &&
						n.notebook_number == notebook_number &&
						n.tick == tick
				})
				.ok_or(Error::<T>::InvalidNotebookDigest)?;

			if let Some(first_failure_reason) = digest.audit_first_failure.clone() {
				Self::deposit_event(Event::<T>::NotebookAuditFailure {
					notary_id,
					notebook_number,
					notebook_hash,
					first_failure_reason: first_failure_reason.clone(),
				});
				if Self::notary_failed_audit_by_id(notary_id).is_none() {
					<NotariesLockedForFailedAudit<T>>::insert(
						notary_id,
						(notebook_number, tick, first_failure_reason),
					);
				}
				return Ok(false);
			}

			Ok(true)
		}

		pub(crate) fn process_notebook(header: NotebookHeader) {
			let notary_id = header.notary_id;
			let notebook_number = header.notebook_number;

			<LastNotebookDetailsByNotary<T>>::try_mutate(notary_id, |x| {
				if x.is_full() {
					x.pop();
				}

				let voting_schedule = T::TickProvider::voting_schedule();
				// we submit notebooks for the previous tick
				let is_vote_eligible = header.tick == voting_schedule.notebook_tick();
				x.try_insert(
					0,
					(
						NotaryNotebookKeyDetails {
							block_votes_root: header.block_votes_root,
							parent_secret: header.parent_secret,
							secret_hash: header.secret_hash,
							notebook_number,
							tick: header.tick,
						},
						is_vote_eligible,
					),
				)
			})
			.expect("we've pruned this list, so should not be possible to fail");

			<NotebookChangedAccountsRootByNotary<T>>::insert(
				notary_id,
				notebook_number,
				header.changed_accounts_root,
			);

			for account_origin in header.changed_account_origins.into_iter() {
				<AccountOriginLastChangedNotebookByNotary<T>>::insert(
					notary_id,
					account_origin,
					notebook_number,
				);
			}

			Self::deposit_event(Event::NotebookSubmitted {
				notary_id,
				notebook_number: header.notebook_number,
			});
		}

		#[allow(clippy::too_many_arguments)]
		pub fn audit_notebook(
			version: u32,
			notary_id: NotaryId,
			notebook_number: NotebookNumber,
			notebook_tick: Tick,
			header_hash: H256,
			bytes: &Vec<u8>,
			raw_audit_dependency_summaries: Vec<NotaryNotebookAuditSummary>,
		) -> Result<NotaryNotebookRawVotes, NotebookVerifyError> {
			let mut history_lookup = LocalchainHistoryLookup::<T>::new();

			let mut audit_dependency_summaries: Vec<NotaryNotebookAuditSummaryDecoded> =
				raw_audit_dependency_summaries
					.into_iter()
					.map(|audit_summary| {
						audit_summary.try_into().map_err(|_| {
							warn!(
								"Notebook audit failed to decode for notary {notary_id}, notebook {notebook_number}"
							);
							NotebookVerifyError::DecodeError
						})
					})
					.collect::<Result<Vec<_>, _>>()?;

			audit_dependency_summaries.sort_by(|a, b| {
				let tick_cmp = a.tick.cmp(&b.tick);
				if tick_cmp != core::cmp::Ordering::Equal {
					return tick_cmp;
				}
				a.notebook_number.cmp(&b.notebook_number)
			});

			let notebook = Notebook::decode(&mut bytes.as_ref()).map_err(|e| {
				warn!(
					"Notebook audit failed to decode for notary {notary_id}, notebook {notebook_number}: {:?}",
					e.to_string()
				);
				NotebookVerifyError::DecodeError
			})?;

			ensure!(
				notebook.header.notebook_number == notebook_number,
				NotebookVerifyError::InvalidNotebookHeaderHash
			);
			let requested_version =
				u16::try_from(version).map_err(|_| NotebookVerifyError::InvalidNotebookVersion)?;
			ensure!(
				notebook.header.version == requested_version,
				NotebookVerifyError::InvalidNotebookVersion
			);
			let requirements = MinimumNotebookVersion::<T>::get();
			ensure!(
				requested_version >= requirements.required_version_at(notebook.header.tick),
				NotebookVerifyError::InvalidNotebookVersion
			);
			ensure!(
				requested_version <= NOTEBOOK_VERSION,
				NotebookVerifyError::InvalidNotebookVersion
			);
			ensure!(
				notebook.header.hash() == header_hash,
				NotebookVerifyError::InvalidNotebookHeaderHash
			);

			ensure!(
				T::NotaryProvider::verify_signature(
					notary_id,
					notebook_tick,
					&notebook.hash,
					&notebook.signature
				),
				NotebookVerifyError::InvalidNotarySignature
			);

			let parent_notebook_number = NotebookHeader::parent_secret_notebook_number(
				notebook_number,
				notebook.header.version,
			);
			let mut parent_secret_hash = NotebookSecretHash::zero();
			let mut parent_block_votes_root = H256::zero();
			let mut found_parent_notebook = parent_notebook_number == 0;
			let notary_notebook_details = <LastNotebookDetailsByNotary<T>>::get(notary_id);
			let mut last_notebook_processed: NotebookNumber = notary_notebook_details
				.first()
				.map(|(details, _)| details.notebook_number)
				.unwrap_or_default();
			if let Some((details, _)) = notary_notebook_details
				.iter()
				.find(|(details, _)| details.notebook_number == parent_notebook_number)
			{
				parent_secret_hash = details.secret_hash;
				parent_block_votes_root = details.block_votes_root;
				found_parent_notebook = true;
			}

			for audit_summary in audit_dependency_summaries {
				ensure!(
					audit_summary.notebook_number == last_notebook_processed + 1,
					NotebookVerifyError::CatchupNotebooksMissing
				);
				if audit_summary.notebook_number == parent_notebook_number {
					parent_secret_hash = audit_summary.details.secret_hash;
					parent_block_votes_root = audit_summary.details.block_votes_root;
					found_parent_notebook = true;
				}

				last_notebook_processed = audit_summary.notebook_number;
				history_lookup.add_audit_summary(audit_summary);
			}

			ensure!(
				notebook_number == last_notebook_processed + 1,
				NotebookVerifyError::CatchupNotebooksMissing
			);
			ensure!(found_parent_notebook, NotebookVerifyError::CatchupNotebooksMissing);

			if parent_notebook_number > 0 {
				let secret = notebook
					.header
					.parent_secret
					.ok_or(NotebookVerifyError::InvalidSecretProvided)?;
				let secret_hash = NotebookHeader::create_secret_hash(
					secret,
					parent_block_votes_root,
					parent_notebook_number,
				);
				ensure!(
					secret_hash == parent_secret_hash,
					NotebookVerifyError::InvalidSecretProvided
				);
			}

			let channel_hold_expiration_ticks =
				T::TickProvider::ticker().channel_hold_expiration_ticks;
			let notary_operator = T::NotaryProvider::notary_operator_account_id(notary_id)
				.ok_or(NotebookVerifyError::InvalidNotarySignature)?;

			notebook_verify(
				&history_lookup,
				&notebook,
				&notary_operator,
				channel_hold_expiration_ticks,
			)
			.inspect_err(|e| {
				info!(
					"Notebook audit failed for notary {notary_id}, notebook {notebook_number}: {:?}",
					e.to_string()
				);
			})?;

			let mut block_votes = BTreeMap::<(AccountId, u32), BlockVote>::new();
			for notarization in notebook.notarizations.iter() {
				for vote in notarization.block_votes.iter() {
					let key = (vote.account_id.clone(), vote.index);
					block_votes.insert(key, vote.clone());
				}
			}

			let block_votes =
				block_votes.values().map(|vote| (vote.encode(), vote.power)).collect::<Vec<_>>();
			Ok(NotaryNotebookRawVotes { notary_id, notebook_number, raw_votes: block_votes })
		}

		/// Decode the notebook submission into high level details
		pub fn decode_signed_raw_notebook_header(
			header_data: Vec<u8>,
		) -> Result<NotaryNotebookDetails<<T::Block as BlockT>::Hash>, DispatchError> {
			let header = NotebookHeader::decode(&mut header_data.as_ref())
				.map_err(|_| Error::<T>::CouldNotDecodeNotebook)?;

			let summary = NotaryNotebookAuditSummaryDetails {
				changed_accounts_root: header.changed_accounts_root,
				account_changelist: header.changed_account_origins.clone().to_vec(),
				used_transfers_to_localchain: header
					.chain_transfers
					.iter()
					.filter_map(|t| match t {
						ChainTransfer::ToLocalchain { transfer_id } => Some(*transfer_id),
						_ => None,
					})
					.collect(),
				secret_hash: header.secret_hash,
				block_votes_root: header.block_votes_root,
			};

			Ok(NotaryNotebookDetails {
				notary_id: header.notary_id,
				notebook_number: header.notebook_number,
				version: header.version as u32,
				tick: header.tick,
				header_hash: header.hash(),
				block_votes_count: header.block_votes_count,
				block_voting_power: header.block_voting_power,
				blocks_with_votes: header.blocks_with_votes.to_vec().clone(),
				raw_audit_summary: summary.encode(),
			})
		}

		pub fn latest_notebook_by_notary() -> BTreeMap<NotaryId, (NotebookNumber, Tick)> {
			<LastNotebookDetailsByNotary<T>>::iter()
				.map(|(notary_id, details)| {
					let (details, _) = details.first().expect("just iterated over this");
					(notary_id, (details.notebook_number, details.tick))
				})
				.collect()
		}

		pub fn notebooks_at_tick(
			tick: Tick,
		) -> Vec<(NotaryId, NotebookNumber, Option<NotebookSecret>)> {
			let mut notebooks = Vec::new();
			for (notary_id, details) in <LastNotebookDetailsByNotary<T>>::iter() {
				for (book, _) in details.iter() {
					if book.tick == tick {
						notebooks.push((notary_id, book.notebook_number, book.parent_secret));
					}
				}
			}
			notebooks
		}
	}

	impl<T: Config> NotebookProvider for Pallet<T> {
		type Weights = crate::weights::ProviderWeightAdapter<T>;

		fn get_eligible_tick_votes_root(
			notary_id: NotaryId,
			tick: Tick,
		) -> Option<(H256, NotebookNumber)> {
			if Self::is_notary_locked_at_tick(notary_id, tick) {
				return None;
			}

			let history = LastNotebookDetailsByNotary::<T>::get(notary_id);
			for (entry, is_eligible) in history {
				if entry.tick == tick && is_eligible {
					return Some((entry.block_votes_root, entry.notebook_number));
				}
			}
			None
		}

		fn notebooks_in_block() -> Vec<(NotaryId, NotebookNumber, Tick)> {
			BlockNotebooks::<T>::get()
				.notebooks
				.iter()
				.filter(|notebook| notebook.audit_first_failure.is_none())
				.map(|n| (n.notary_id, n.notebook_number, n.tick))
				.collect()
		}

		fn eligible_notebooks_for_vote(
			voting_schedule: &VotingSchedule,
		) -> Vec<(NotaryId, NotebookNumber, Option<NotebookSecret>)> {
			Self::notebooks_at_tick(voting_schedule.notebook_tick())
		}

		fn vote_eligible_notebook_count(voting_schedule: &VotingSchedule) -> u32 {
			let tick = voting_schedule.notebook_tick();
			T::Digests::get()
				.expect("Digests must be set")
				.notebooks
				.notebooks
				.iter()
				.filter(|notebook| notebook.tick == tick)
				.count() as u32
		}

		fn is_notary_locked_at_tick(notary_id: NotaryId, tick: Tick) -> bool {
			if let Some((_, locked_at_tick, _)) = Self::notary_failed_audit_by_id(notary_id) &&
				locked_at_tick <= tick
			{
				return true;
			}
			false
		}
	}
}

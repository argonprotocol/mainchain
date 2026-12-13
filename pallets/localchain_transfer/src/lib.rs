#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;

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
pub mod migrations;
pub mod weights;

#[frame_support::pallet]
pub mod pallet {
	use super::*;
	use argon_primitives::{
		notary::NotaryProvider,
		notebook::{ChainTransfer, NotebookHeader},
		AccountCommitmentTransfer, AccountCommitmentsProvider, AssetKind, BurnEventHandler,
		ChainTransferLookup, LocalchainTransferObserver, LocalchainTransferObserverWeightInfo,
		NotebookEventHandler, NotebookProvider, TickProvider, TransferToLocalchainId,
	};

	use frame_support::{storage::with_storage_layer, traits::IsSubType};
	use sp_core::crypto::AccountId32;
	use sp_runtime::traits::AccountIdConversion;

	use sp_core::Get;
	type TransferObserverWeights<T> =
		<<T as Config>::TransferObserver as LocalchainTransferObserver<
			<T as frame_system::Config>::AccountId,
			<T as Config>::Balance,
		>>::Weights;

	const STORAGE_VERSION: StorageVersion = StorageVersion::new(1);

	#[pallet::pallet]
	#[pallet::storage_version(STORAGE_VERSION)]
	pub struct Pallet<T>(_);

	/// Configure the pallet by specifying the parameters and types on which it depends.
	#[pallet::config]
	pub trait Config:
		polkadot_sdk::frame_system::Config<AccountId = AccountId32, Hash = H256>
	{
		/// Type representing the weight of this pallet
		type WeightInfo: WeightInfo;

		type Argon: Mutate<
			<Self as frame_system::Config>::AccountId,
			Balance = <Self as Config>::Balance,
		>;

		type Balance: AtLeast32BitUnsigned
			+ codec::FullCodec
			+ Member
			+ Copy
			+ MaybeSerializeDeserialize
			+ DecodeWithMemTracking
			+ Debug
			+ Default
			+ From<u128>
			+ Into<u128>
			+ TypeInfo
			+ MaxEncodedLen;

		type NotebookProvider: NotebookProvider;
		type NotaryProvider: NotaryProvider<Self::Block, <Self as frame_system::Config>::AccountId>;
		type TickProvider: TickProvider<Self::Block>;
		type EventHandler: BurnEventHandler<<Self as Config>::Balance>;
		/// Reports accepted transfers and their finalized or refunded outcome.
		type TransferObserver: LocalchainTransferObserver<
			Self::AccountId,
			<Self as Config>::Balance,
		>;
		#[pallet::constant]
		type PalletId: Get<PalletId>;

		/// How long a transfer should remain in storage before returning. NOTE: there is a 2 tick
		/// grace period where we will still allow a transfer
		#[pallet::constant]
		type TransferExpirationTicks: Get<Tick>;

		/// How many transfers out can be queued per block
		#[pallet::constant]
		type MaxPendingTransfersOutPerBlock: Get<u32>;
	}

	#[pallet::storage]
	pub type NextTransferId<T: Config> = StorageValue<_, TransferToLocalchainId, OptionQuery>;

	#[pallet::storage]
	pub type PendingTransfersOut<T: Config> = StorageMap<
		_,
		Blake2_128Concat,
		TransferToLocalchainId,
		QueuedTransferOut<<T as frame_system::Config>::AccountId, <T as Config>::Balance>,
		OptionQuery,
	>;

	#[pallet::storage]
	/// Expiration index for outgoing transfers keyed by `(notary_id, expiration_tick)`.
	///
	/// NOTE: Expiration processing follows notebook progression (`header.tick`) for each notary,
	/// not wall/runtime tick. If a notary stops submitting notebooks indefinitely, pending
	/// transfers for that notary remain frozen by design until a notary-switch recovery path is
	/// executed.
	pub type ExpiringTransfersOutByNotary<T: Config> = StorageDoubleMap<
		Hasher1 = Twox64Concat,
		Hasher2 = Twox64Concat,
		Key1 = NotaryId,
		Key2 = Tick,
		Value = BoundedVec<TransferToLocalchainId, T::MaxPendingTransfersOutPerBlock>,
		QueryKind = ValueQuery,
	>;

	#[pallet::event]
	#[pallet::generate_deposit(pub(super) fn deposit_event)]
	pub enum Event<T: Config> {
		/// Funds sent to a localchain
		TransferToLocalchain {
			account_id: <T as frame_system::Config>::AccountId,
			amount: <T as Config>::Balance,
			transfer_id: TransferToLocalchainId,
			notary_id: NotaryId,
			expiration_tick: Tick,
		},
		/// Transfer to localchain expired and rolled back
		TransferToLocalchainExpired {
			account_id: <T as frame_system::Config>::AccountId,
			transfer_id: TransferToLocalchainId,
			notary_id: NotaryId,
		},
		/// Transfer from Localchain to Mainchain
		TransferFromLocalchain {
			account_id: <T as frame_system::Config>::AccountId,
			amount: <T as Config>::Balance,
			notary_id: NotaryId,
		},
		/// A transfer into the mainchain failed
		TransferFromLocalchainError {
			account_id: <T as frame_system::Config>::AccountId,
			amount: <T as Config>::Balance,
			notary_id: NotaryId,
			notebook_number: NotebookNumber,
			error: DispatchError,
		},
		/// An expired transfer to localchain failed to be refunded
		TransferToLocalchainRefundError {
			account_id: <T as frame_system::Config>::AccountId,
			transfer_id: TransferToLocalchainId,
			notary_id: NotaryId,
			notebook_number: NotebookNumber,
			error: DispatchError,
		},
		/// A localchain transfer could not be cleaned up properly. Possible invalid transfer
		/// needing investigation.
		PossibleInvalidLocalchainTransferAllowed {
			transfer_id: TransferToLocalchainId,
			notary_id: NotaryId,
			notebook_number: NotebookNumber,
		},
		/// Taxation failed
		TaxationError {
			notary_id: NotaryId,
			notebook_number: NotebookNumber,
			tax: <T as Config>::Balance,
			error: DispatchError,
		},
	}

	#[pallet::error]
	pub enum Error<T> {
		MaxBlockTransfersExceeded,
		/// Insufficient balance to create this transfer
		InsufficientFunds,
		/// Insufficient balance to fulfill a mainchain transfer
		InsufficientNotarizedFunds,
		/// The transfer was already submitted in a previous block
		InvalidOrDuplicatedLocalchainTransfer,
		/// A transfer was submitted in a previous block but the expiration block has passed
		NotebookIncludesExpiredLocalchainTransfer,
		/// The notary id is not registered
		InvalidNotaryUsedForTransfer,
		/// The notary is currently locked and cannot process transfers
		NotaryLockedForTransfer,
		/// No transfer IDs are currently available
		NoAvailableTransferId,
	}

	#[pallet::genesis_config]
	#[derive(frame_support::DefaultNoBound)]
	pub struct GenesisConfig<T: Config> {
		#[serde(skip)]
		pub _phantom: PhantomData<T>,
	}

	#[pallet::genesis_build]
	impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
		fn build(&self) {}
	}

	#[pallet::call]
	impl<T: Config> Pallet<T>
	where
		<T as frame_system::Config>::AccountId: From<[u8; 32]>,
		[u8; 32]: From<<T as frame_system::Config>::AccountId>,
	{
		#[pallet::call_index(0)]
		#[pallet::weight(
			T::WeightInfo::send_to_localchain()
				.saturating_add(TransferObserverWeights::<T>::on_requested())
		)]
		pub fn send_to_localchain(
			origin: OriginFor<T>,
			#[pallet::compact] amount: <T as Config>::Balance,
			notary_id: NotaryId,
		) -> DispatchResult {
			let who = ensure_signed(origin)?;
			let current_tick = T::TickProvider::current_tick();
			ensure!(
				T::NotaryProvider::active_notaries().contains(&notary_id),
				Error::<T>::InvalidNotaryUsedForTransfer,
			);
			ensure!(
				!T::NotebookProvider::is_notary_locked_at_tick(notary_id, current_tick),
				Error::<T>::NotaryLockedForTransfer,
			);

			ensure!(!amount.is_zero(), Error::<T>::InsufficientFunds);
			ensure!(amount >= T::Argon::minimum_balance(), TokenError::BelowMinimum);
			ensure!(
				T::Argon::reducible_balance(&who, Preservation::Expendable, Fortitude::Force) >=
					amount,
				Error::<T>::InsufficientFunds,
			);

			// the nonce is incremented pre-dispatch. we want the nonce for the transaction
			let transfer_id = Pallet::<T>::next_transfer_id()?;

			let escrow = Self::notary_account_id(notary_id);
			Self::ensure_escrow_provider(&escrow);
			T::Argon::transfer(&who, &escrow, amount, Preservation::Expendable)?;

			let expiration_tick: Tick = current_tick + T::TransferExpirationTicks::get();

			PendingTransfersOut::<T>::insert(
				transfer_id,
				QueuedTransferOut { account_id: who.clone(), amount, expiration_tick, notary_id },
			);
			ExpiringTransfersOutByNotary::<T>::try_append(notary_id, expiration_tick, transfer_id)
				.map_err(|_| Error::<T>::MaxBlockTransfersExceeded)?;

			T::TransferObserver::on_requested(transfer_id);
			Self::deposit_event(Event::TransferToLocalchain {
				account_id: who,
				amount,
				transfer_id,
				notary_id,
				expiration_tick,
			});
			Ok(())
		}
	}

	impl<T: Config> NotebookEventHandler for Pallet<T> {
		fn notebook_submitted_weight(header: &NotebookHeader) -> Weight {
			let chain_transfer_count = header.chain_transfers.len() as u32;
			// A delayed notebook can expire several ticks. Charge every queued refund.
			let mut expiring_transfers = 0u32;
			let mut expiration_buckets = 0u64;
			for (tick, transfers) in
				ExpiringTransfersOutByNotary::<T>::iter_prefix(header.notary_id)
			{
				expiration_buckets.saturating_accrue(1);
				if tick < header.tick {
					expiring_transfers = expiring_transfers.saturating_add(transfers.len() as u32);
				}
			}
			T::WeightInfo::notebook_submitted_event_handler(chain_transfer_count)
				.saturating_add(T::WeightInfo::process_expired_transfers(expiring_transfers))
				.saturating_add(T::DbWeight::get().reads(expiration_buckets.saturating_add(1)))
				.saturating_add(
					TransferObserverWeights::<T>::on_settled()
						.max(TransferObserverWeights::<T>::on_transfer_in())
						.saturating_mul(u64::from(
							chain_transfer_count.saturating_add(expiring_transfers),
						)),
				)
		}

		fn notebook_submitted(header: &NotebookHeader) {
			let notary_id = header.notary_id;

			// un-spendable notary account
			let notary_pallet_account_id = Self::notary_account_id(notary_id);
			for transfer in header.chain_transfers.iter() {
				match transfer {
					ChainTransfer::ToMainchain { account_id, amount } => {
						let amount = (*amount).into();
						if let Err(e) = Self::transfer_funds_to_mainchain(
							&notary_pallet_account_id,
							account_id,
							amount,
						) {
							Self::deposit_event(Event::TransferFromLocalchainError {
								notary_id,
								notebook_number: header.notebook_number,
								account_id: account_id.clone(),
								amount,
								error: e,
							});
						} else {
							Self::deposit_event(Event::TransferFromLocalchain {
								notary_id,
								account_id: account_id.clone(),
								amount,
							});
						}
					},
					ChainTransfer::ToLocalchain { transfer_id } => {
						if let Some(transfer) = PendingTransfersOut::<T>::take(transfer_id) {
							T::TransferObserver::on_finalized(*transfer_id);
							ExpiringTransfersOutByNotary::<T>::mutate_exists(
								transfer.notary_id,
								transfer.expiration_tick,
								|maybe_expiring| {
									let Some(expiring) = maybe_expiring else {
										return;
									};
									if let Some(pos) =
										expiring.iter().position(|x| x == transfer_id)
									{
										expiring.remove(pos);
									}
									if expiring.is_empty() {
										*maybe_expiring = None;
									}
								},
							);
						} else {
							Self::deposit_event(Event::PossibleInvalidLocalchainTransferAllowed {
								transfer_id: *transfer_id,
								notebook_number: header.notebook_number,
								notary_id,
							});
						}
					},
				}
			}

			if header.tax > 0 {
				let tax: T::Balance = header.tax.into();
				let burned = T::Argon::burn_from(
					&notary_pallet_account_id,
					tax,
					Preservation::Preserve,
					Precision::BestEffort,
					Fortitude::Force,
				)
				.unwrap_or_default();
				if !burned.is_zero() {
					T::EventHandler::on_argon_burn(&burned);
				}
				if burned < tax {
					Self::deposit_event(Event::TaxationError {
						notary_id,
						notebook_number: header.notebook_number,
						tax,
						error: DispatchError::Token(TokenError::FundsUnavailable),
					});
				}
			}

			// Use notebook tick progression as the expiry boundary so delayed-but-valid notebooks
			// can still consume transfers before they are treated as stale.
			let expiring_ticks: Vec<Tick> =
				ExpiringTransfersOutByNotary::<T>::iter_key_prefix(notary_id)
					.filter(|tick| *tick < header.tick)
					.collect();

			for tick in expiring_ticks {
				let expiring = ExpiringTransfersOutByNotary::<T>::take(notary_id, tick);
				let mut retry = expiring.clone();
				retry.clear();
				for transfer_id in expiring {
					let Some(transfer) = PendingTransfersOut::<T>::get(transfer_id) else {
						continue
					};
					// The notebook handler catches refund failures. Keep the token refund and
					// entitlement restoration atomic so the original request can be retried.
					let result = with_storage_layer(|| -> DispatchResult {
						T::Argon::transfer(
							&Self::notary_account_id(transfer.notary_id),
							&transfer.account_id,
							transfer.amount,
							Preservation::Expendable,
						)?;
						T::TransferObserver::on_refunded(
							transfer_id,
							&transfer.account_id,
							transfer.amount,
						)?;
						PendingTransfersOut::<T>::remove(transfer_id);
						Ok(())
					});
					if let Err(error) = result {
						// Each retry came from this same bounded bucket, so it still fits.
						let _ = retry.try_push(transfer_id);
						Self::deposit_event(Event::TransferToLocalchainRefundError {
							account_id: transfer.account_id,
							notebook_number: header.notebook_number,
							transfer_id,
							notary_id: transfer.notary_id,
							error,
						});
					} else {
						Self::deposit_event(Event::TransferToLocalchainExpired {
							account_id: transfer.account_id,
							transfer_id,
							notary_id: transfer.notary_id,
						});
					}
				}
				if !retry.is_empty() {
					ExpiringTransfersOutByNotary::<T>::insert(notary_id, tick, retry);
				}
			}
		}
	}

	impl<T: Config> AccountCommitmentsProvider<T::AccountId, T::RuntimeCall> for Pallet<T>
	where
		T::RuntimeCall: IsSubType<Call<T>>,
	{
		type Weights = ();

		fn get_call_transfer(call: &T::RuntimeCall) -> Option<AccountCommitmentTransfer> {
			let Call::send_to_localchain { amount, .. } = call.is_sub_type()? else { return None };
			Some(AccountCommitmentTransfer {
				asset: AssetKind::Argon,
				amount: (*amount).into(),
				fee: 0,
			})
		}
	}

	impl<T: Config>
		ChainTransferLookup<<T as frame_system::Config>::AccountId, <T as Config>::Balance>
		for Pallet<T>
	{
		type Weights = crate::weights::ProviderWeightAdapter<T>;

		fn pending_transfer_to_localchain(
			id: TransferToLocalchainId,
		) -> Option<(T::AccountId, T::Balance)> {
			let transfer = PendingTransfersOut::<T>::get(id)?;
			Some((transfer.account_id, transfer.amount))
		}

		fn is_valid_transfer_to_localchain(
			notary_id: NotaryId,
			transfer_id: TransferToLocalchainId,
			account_id: &<T as frame_system::Config>::AccountId,
			microgons: <T as Config>::Balance,
			at_tick: Tick,
		) -> bool {
			let result = PendingTransfersOut::<T>::get(transfer_id);
			if let Some(transfer) = result {
				return transfer.notary_id == notary_id &&
					transfer.amount == microgons &&
					transfer.account_id == *account_id &&
					transfer.expiration_tick >= at_tick;
			}

			false
		}
	}

	impl<T: Config> Pallet<T> {
		pub fn transfer_funds_to_mainchain(
			notary_pallet_account_id: &<T as frame_system::Config>::AccountId,
			account_id: &<T as frame_system::Config>::AccountId,
			amount: <T as Config>::Balance,
		) -> DispatchResult {
			ensure!(
				T::Argon::reducible_balance(
					notary_pallet_account_id,
					Preservation::Expendable,
					Fortitude::Force,
				) >= amount,
				Error::<T>::InsufficientNotarizedFunds
			);
			// Notebook processing catches delivery errors. Keep the payment and its investment
			// accounting together so a failed callback leaves the escrow available for retry.
			with_storage_layer(|| {
				T::Argon::transfer(
					notary_pallet_account_id,
					account_id,
					amount,
					Preservation::Expendable,
				)?;
				T::TransferObserver::on_transfer_in(account_id, amount)
			})
		}

		pub fn notary_account_id(notary_id: NotaryId) -> <T as frame_system::Config>::AccountId {
			T::PalletId::get().into_sub_account_truncating(notary_id)
		}

		fn ensure_escrow_provider(account_id: &<T as frame_system::Config>::AccountId) {
			if frame_system::Pallet::<T>::providers(account_id) == 0 {
				frame_system::Pallet::<T>::inc_providers(account_id);
			}
		}

		fn next_transfer_id() -> Result<TransferToLocalchainId, Error<T>> {
			let mut next_transfer_id = NextTransferId::<T>::get().unwrap_or(1);
			if next_transfer_id == 0 {
				next_transfer_id = 1;
			}
			ensure!(
				!PendingTransfersOut::<T>::contains_key(next_transfer_id),
				Error::<T>::NoAvailableTransferId
			);
			let transfer_id = next_transfer_id;

			next_transfer_id = transfer_id.wrapping_add(1);
			if next_transfer_id == 0 {
				next_transfer_id = 1;
			}
			NextTransferId::<T>::set(Some(next_transfer_id));
			Ok(transfer_id)
		}
	}
}

#[derive(Clone, PartialEq, Eq, Encode, Decode, Debug, TypeInfo, MaxEncodedLen)]
#[codec(mel_bound(AccountId: MaxEncodedLen, Balance: MaxEncodedLen))]
pub struct QueuedTransferOut<AccountId, Balance> {
	pub account_id: AccountId,
	pub amount: Balance,
	pub expiration_tick: Tick,
	pub notary_id: NotaryId,
}

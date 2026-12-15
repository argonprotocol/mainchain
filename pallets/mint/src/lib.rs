#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;
extern crate core;

pub use pallet::*;
use pallet_prelude::*;
pub use weights::*;

#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;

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
	use alloc::collections::BTreeMap;
	use argon_primitives::{
		bitcoin::{BitcoinLockId, FissionId},
		block_seal::{BlockPayout, FrameId},
		treasury::TreasuryPositionProvider,
		AccountCommitmentsProvider, AccountCommitmentsProviderWeightInfo, ArgonCPI,
		BitcoinFissionMinting, BitcoinMintedProvider, BlockRewardAccountsProvider,
		BlockRewardsEventHandler, BurnEventHandler, PriceProvider,
	};
	use pallet_prelude::argon_primitives::{
		MiningFrameProvider, MiningFrameTransitionProvider, MiningFrameTransitionProviderWeightInfo,
	};
	use sp_runtime::FixedPointNumber;

	pub(super) const STORAGE_VERSION: StorageVersion = StorageVersion::new(4);
	pub type MintIndex = u64;

	#[pallet::pallet]
	#[pallet::storage_version(STORAGE_VERSION)]
	pub struct Pallet<T>(_);

	#[pallet::config]
	pub trait Config: polkadot_sdk::frame_system::Config {
		type WeightInfo: WeightInfo;
		type Currency: Mutate<Self::AccountId, Balance = Self::Balance>
			+ Inspect<Self::AccountId, Balance = Self::Balance>;
		type PriceProvider: PriceProvider<Self::Balance>;
		/// Resolves current group-wide commitment eligibility for payouts below target.
		type AccountCommitments: AccountCommitmentsProvider<Self::AccountId, Self::RuntimeCall>;
		type MiningFrameProvider: MiningFrameProvider + MiningFrameTransitionProvider;

		type Balance: AtLeast32BitUnsigned
			+ codec::FullCodec
			+ codec::HasCompact
			+ Copy
			+ MaybeSerializeDeserialize
			+ DecodeWithMemTracking
			+ core::fmt::Debug
			+ Default
			+ From<u128>
			+ Into<u128>
			+ TypeInfo
			+ MaxEncodedLen;

		/// The maximum number of queued mint entries a single bitcoin UTXO may accumulate.
		#[pallet::constant]
		type MaxPendingMintsPerUtxo: Get<u32>;

		/// The maximum number of queued bitcoin mints that may receive payouts in a frame.
		#[pallet::constant]
		type MaxPendingMintPayoutWindowSize: Get<u32>;

		/// Maximum combined hook weight while scanning Bitcoin mint entries below target.
		/// Eligibility includes all linked wallets, so the entry-count bound alone is insufficient.
		#[pallet::constant]
		type MaxBelowTargetBitcoinMintWeightPerBlock: Get<Weight>;

		/// The provider of reward account ids
		type BlockRewardAccountsProvider: BlockRewardAccountsProvider<Self::AccountId>;
		/// Funds and indexes mining rewards in shared Collect custody.
		type PositionProvider: TreasuryPositionProvider<Self::AccountId, Self::Balance>;

		/// The maximum number of mint histories to keep
		#[pallet::constant]
		type MaxMintHistoryToMaintain: Get<u32>;

		/// The maximum number of miners that can be paid in a frame.
		#[pallet::constant]
		type MaxPossibleMiners: Get<u32>;

		/// The maximum share of a queued bitcoin mint that may be paid in a single frame.
		#[pallet::constant]
		type BitcoinMintPayoutPercentPerFrame: Get<Percent>;
	}

	/// Bitcoin-backed mint entitlements, keyed by a monotonic index to preserve payout order among
	/// eligible entries. Each frame limits attempts, and each block limits entries scanned.
	#[pallet::storage]
	pub type PendingBitcoinMintsByIndex<T: Config> =
		StorageMap<_, Blake2_128Concat, MintIndex, PendingBitcoinMint<T>, OptionQuery>;

	/// Reverse lookup from bitcoin UTXO id to all queued mint indices for direct removal and
	/// client lookup.
	#[pallet::storage]
	pub type PendingMintIndicesByLockId<T: Config> = StorageMap<
		_,
		Blake2_128Concat,
		BitcoinLockId,
		BoundedVec<MintIndex, T::MaxPendingMintsPerUtxo>,
		ValueQuery,
	>;

	/// The next monotonic queue index to assign to a pending bitcoin mint.
	#[pallet::storage]
	pub type NextPendingBitcoinMintIndex<T: Config> = StorageValue<_, MintIndex, ValueQuery>;

	/// Oldest unpaid queue index and the current frame's scan cursor. Skipping an ineligible entry
	/// advances the scan without discarding its entitlement.
	#[pallet::storage]
	pub type PendingMintQueueState<T: Config> = StorageValue<_, MintQueueCursor, ValueQuery>;

	/// Payout attempts in the cursor's frame and the fixed tail of its current queue scan.
	/// A fixed tail lets older entitlements be revisited even while new requests keep arriving.
	#[pallet::storage]
	pub type BitcoinMintPayoutProgress<T: Config> =
		StorageValue<_, MintPayoutProgress, OptionQuery>;

	/// Bitcoin-minted Argons that have not been explicitly repaid through Fission settlement.
	#[pallet::storage]
	pub type MintedBitcoinMicrogons<T: Config> = StorageValue<_, T::Balance, ValueQuery>;

	/// The amount of argons minted per mining cohort (ie, grouped by starting frame id)
	#[pallet::storage]
	pub type MiningMintPerCohort<T: Config> = StorageValue<
		_,
		BoundedBTreeMap<FrameId, T::Balance, T::MaxMintHistoryToMaintain>,
		ValueQuery,
	>;

	#[pallet::storage]
	pub type BlockMintAction<T> =
		StorageValue<_, (BlockNumberFor<T>, MintAction<<T as Config>::Balance>), ValueQuery>;

	#[pallet::event]
	#[pallet::generate_deposit(fn deposit_event)]
	pub enum Event<T: Config> {
		/// Any bitcoins minted
		BitcoinMint {
			account_id: T::AccountId,
			fission_id: FissionId,
			lock_id: Option<BitcoinLockId>,
			amount: T::Balance,
		},
		/// ARGON expansion minted into custody and indexed for eligible mining seats.
		MiningMint {
			amount: T::Balance,
			per_miner: T::Balance,
			argon_cpi: ArgonCPI,
			liquidity: T::Balance,
		},
		/// Errors encountered while minting. Most often due to mint amount still below Existential
		/// Deposit
		MintError {
			mint_type: MintType,
			account_id: T::AccountId,
			fission_id: Option<FissionId>,
			lock_id: Option<BitcoinLockId>,
			amount: T::Balance,
			error: DispatchError,
		},
	}

	#[pallet::error]
	pub enum Error<T> {
		TooManyPendingMints,
	}

	#[pallet::hooks]
	impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T>
	where
		<T as Config>::Balance: Into<u128>,
		<T as Config>::Balance: From<u128>,
	{
		fn on_initialize(n: BlockNumberFor<T>) -> Weight {
			let mut hooks_weight = weights::block_hooks::<T>();

			let mut block_mint_action = <BlockMintAction<T>>::mutate(|(b, data)| {
				// if this is for a different block, clear it first (this can be set from other
				// pallets via event handlers)
				if *b != n {
					*b = n;
					*data = Default::default();
				}
				data.clone()
			});
			let argon_cpi = T::PriceProvider::get_argon_cpi().unwrap_or_default();
			let maximum_eligibility_weight = weights::CommitmentWeights::<T>::is_fully_committed();
			let mut bitcoin_mint = MintedBitcoinMicrogons::<T>::get();
			let mining_mint = T::Currency::total_issuance().saturating_sub(bitcoin_mint);
			let mut available_bitcoin_to_mint = mining_mint.saturating_sub(bitcoin_mint);
			let mut visited_mints = 0;
			let mut payout_attempts = 0;
			let mut eligibility_weight = Weight::zero();
			// This hook only changes balances and mint records; eligibility stays fixed until
			// dispatch.
			let mut commitment_eligibility = BTreeMap::new();
			if available_bitcoin_to_mint > T::Balance::zero() {
				hooks_weight.saturating_accrue(
					<T::MiningFrameProvider as MiningFrameTransitionProvider>::Weights::get_current_frame_id(),
				);
				let current_frame_id = T::MiningFrameProvider::get_current_frame_id();
				let next_utxo_index = NextPendingBitcoinMintIndex::<T>::get();
				let mut queue_cursor = PendingMintQueueState::<T>::get();
				let payout_limit = T::MaxPendingMintPayoutWindowSize::get();
				// An upgrade cannot reconstruct attempts already made in the current frame.
				// A missing counter therefore waits for the next frame before paying again.
				let mut payout_progress =
					BitcoinMintPayoutProgress::<T>::get().unwrap_or(MintPayoutProgress {
						attempts_in_frame: payout_limit,
						scan_end_index: next_utxo_index,
					});

				if queue_cursor.payout_cursor_frame_id != Some(current_frame_id) {
					queue_cursor.payout_cursor_frame_id = Some(current_frame_id);
					// A long ineligible prefix must not restart an unfinished scan every frame.
					// Scans stay monotonic within each frame, so no entry is paid twice.
					if !argon_cpi.is_positive() {
						queue_cursor.payout_cursor_index = queue_cursor.payout_start_index;
					} else if queue_cursor.payout_cursor_index >= payout_progress.scan_end_index {
						queue_cursor.payout_cursor_index = queue_cursor.payout_start_index;
						payout_progress.scan_end_index = next_utxo_index;
					}
					payout_progress.attempts_in_frame = 0;
				}
				if !argon_cpi.is_positive() {
					payout_progress.scan_end_index = next_utxo_index;
				}

				while queue_cursor.payout_cursor_index < payout_progress.scan_end_index {
					if visited_mints >= payout_limit {
						break
					}
					if payout_progress.attempts_in_frame >= payout_limit {
						break
					}
					if available_bitcoin_to_mint.is_zero() {
						break
					}
					if argon_cpi.is_positive() {
						let next_weight = hooks_weight
							.saturating_add(T::WeightInfo::on_initialize(
								visited_mints + 1,
								payout_attempts,
							))
							.saturating_add(eligibility_weight);
						if next_weight.any_gt(T::MaxBelowTargetBitcoinMintWeightPerBlock::get()) {
							break
						}
					}
					visited_mints += 1;
					let pending_index = queue_cursor.payout_cursor_index;

					let Some(mut mint) = PendingBitcoinMintsByIndex::<T>::get(pending_index) else {
						if pending_index == queue_cursor.payout_start_index {
							queue_cursor.payout_start_index.saturating_accrue(1);
						}
						queue_cursor.payout_cursor_index.saturating_accrue(1);
						continue;
					};

					if argon_cpi.is_positive() {
						let eligible;
						if let Some(cached) = commitment_eligibility.get(&mint.account_id) {
							eligible = *cached;
						} else {
							let check_weight = hooks_weight
								.saturating_add(T::WeightInfo::on_initialize(
									visited_mints,
									payout_attempts,
								))
								.saturating_add(eligibility_weight)
								.saturating_add(maximum_eligibility_weight);
							if check_weight
								.any_gt(T::MaxBelowTargetBitcoinMintWeightPerBlock::get())
							{
								break
							}

							let (fully_committed, lookup_weight) =
								T::AccountCommitments::is_fully_committed(&mint.account_id);
							eligibility_weight.saturating_accrue(lookup_weight);
							commitment_eligibility.insert(mint.account_id.clone(), fully_committed);
							eligible = fully_committed;
						}
						if !eligible {
							queue_cursor.payout_cursor_index.saturating_accrue(1);
							continue
						}
					}

					let amount_to_mint = mint.remaining_amount.min(mint.max_amount_per_frame);
					if available_bitcoin_to_mint < amount_to_mint {
						break;
					}
					if argon_cpi.is_positive() {
						let payout_weight = hooks_weight
							.saturating_add(T::WeightInfo::on_initialize(
								visited_mints,
								payout_attempts + 1,
							))
							.saturating_add(eligibility_weight);
						if payout_weight.any_gt(T::MaxBelowTargetBitcoinMintWeightPerBlock::get()) {
							break
						}
					}

					payout_attempts += 1;
					payout_progress.attempts_in_frame += 1;
					match T::Currency::mint_into(&mint.account_id, amount_to_mint) {
						Ok(_) => {
							available_bitcoin_to_mint.saturating_reduce(amount_to_mint);
							mint.remaining_amount.saturating_reduce(amount_to_mint);
							bitcoin_mint.saturating_accrue(amount_to_mint);
							block_mint_action.bitcoin_minted.saturating_accrue(amount_to_mint);

							Self::deposit_event(Event::<T>::BitcoinMint {
								account_id: mint.account_id.clone(),
								fission_id: mint.fission_id,
								lock_id: Some(mint.lock_id),
								amount: amount_to_mint,
							});

							if mint.remaining_amount > T::Balance::zero() {
								PendingBitcoinMintsByIndex::<T>::insert(pending_index, mint);
							} else {
								PendingBitcoinMintsByIndex::<T>::remove(pending_index);
								let mut pending_indices =
									PendingMintIndicesByLockId::<T>::take(mint.lock_id);
								pending_indices.retain(|index| *index != pending_index);
								if !pending_indices.is_empty() {
									PendingMintIndicesByLockId::<T>::insert(
										mint.lock_id,
										pending_indices,
									);
								}

								if pending_index == queue_cursor.payout_start_index {
									queue_cursor.payout_start_index.saturating_accrue(1);
								}
							}

							queue_cursor.payout_cursor_index.saturating_accrue(1);
						},
						Err(e) => {
							queue_cursor.payout_cursor_index.saturating_accrue(1);
							log::warn!(
								"Failed to mint {:?} microgons for bitcoin UTXO {:?}: {:?}",
								amount_to_mint,
								&mint.lock_id,
								e
							);
							Self::deposit_event(Event::<T>::MintError {
								mint_type: MintType::Bitcoin,
								account_id: mint.account_id.clone(),
								fission_id: Some(mint.fission_id),
								lock_id: Some(mint.lock_id),
								amount: amount_to_mint,
								error: e,
							});
						},
					};
				}

				PendingMintQueueState::<T>::put(queue_cursor);
				BitcoinMintPayoutProgress::<T>::put(payout_progress);
			}
			MintedBitcoinMicrogons::<T>::put(bitcoin_mint);
			BlockMintAction::<T>::put((n, block_mint_action));
			T::WeightInfo::on_initialize(visited_mints, payout_attempts)
				.saturating_add(hooks_weight)
				.saturating_add(eligibility_weight)
		}

		fn on_finalize(_n: BlockNumberFor<T>) {
			let Some(frame) = T::MiningFrameProvider::is_new_frame_started() else { return };
			let completed_frame = frame.saturating_sub(1);
			let cohorts = T::BlockRewardAccountsProvider::get_mint_rewards_cohorts();
			let seats: u32 = cohorts.iter().map(|(_, count)| *count).sum();
			let starting_liquidity = T::Currency::total_issuance();
			let mut argon_cpi = T::PriceProvider::get_argon_cpi().unwrap_or_default();
			let mut per_seat = T::Balance::zero();

			if let Some(ticks) = T::MiningFrameProvider::get_tick_range_for_frame(completed_frame) {
				let average_cpi = T::PriceProvider::get_average_cpi_for_ticks(ticks);
				argon_cpi = average_cpi.max(argon_cpi);
				if argon_cpi.is_negative() {
					per_seat = Self::get_microgons_to_print_per_miner(u128::from(seats));
				}
			}

			match T::PositionProvider::allocate_mining_mint(completed_frame, per_seat, seats) {
				Ok(false) => return,
				Ok(true) => {},
				Err(error) => {
					log::warn!("Failed to fund mining mint for frame {completed_frame}: {error:?}");
					per_seat = T::Balance::zero();
				},
			}

			let amount = per_seat * u128::from(seats).into();
			if !amount.is_zero() {
				MiningMintPerCohort::<T>::mutate(|history| {
					for (cohort, count) in cohorts {
						let amount = per_seat * u128::from(count).into();
						if let Some(total) = history.get_mut(&cohort) {
							total.saturating_accrue(amount);
							continue
						}

						if history.len() >= T::MaxMintHistoryToMaintain::get() as usize &&
							let Some(oldest) = history.keys().next().copied()
						{
							history.remove(&oldest);
						}
						let _ = history.try_insert(cohort, amount);
					}
				});
				Self::track_block_mint(amount);
				Self::deposit_event(Event::<T>::MiningMint {
					amount,
					per_miner: per_seat,
					argon_cpi,
					liquidity: starting_liquidity,
				});
			}
		}

		#[cfg(feature = "try-runtime")]
		fn try_state(_n: BlockNumberFor<T>) -> Result<(), sp_runtime::TryRuntimeError> {
			crate::try_state::check::<T>()
		}
	}

	#[pallet::call]
	impl<T: Config> Pallet<T> {}

	impl<T: Config> Pallet<T>
	where
		<T as Config>::Balance: Into<u128>,
		<T as Config>::Balance: From<u128>,
	{
		pub fn get_microgons_to_print_per_miner(active_miners: u128) -> T::Balance {
			if active_miners == 0 {
				return T::Balance::zero();
			}

			let microgons_to_print =
				T::PriceProvider::get_liquidity_change_needed().unwrap_or_default();
			if microgons_to_print <= 0i128 {
				return T::Balance::zero();
			}

			let per_miner = microgons_to_print as u128 / active_miners;
			per_miner.into()
		}

		pub fn get_bitcoin_mint_payout_cap(amount: T::Balance) -> T::Balance {
			T::BitcoinMintPayoutPercentPerFrame::get().mul_ceil(amount)
		}

		pub fn track_block_mint(amount: T::Balance) {
			BlockMintAction::<T>::mutate(|(b, data)| {
				let block = <frame_system::Pallet<T>>::block_number();
				if *b != block {
					*b = block;
					*data = Default::default();
				}
				data.argon_minted.saturating_accrue(amount);
			});
		}

		pub fn on_argon_burn(amount: T::Balance) {
			BlockMintAction::<T>::mutate(|(b, data)| {
				let block = <frame_system::Pallet<T>>::block_number();
				if *b != block {
					*b = block;
					*data = Default::default();
				}
				data.argon_burned.saturating_accrue(amount);
			});
			// Split unattributable burns evenly between Bitcoin- and mining-minted issuance.
			MintedBitcoinMicrogons::<T>::mutate(|mint| {
				mint.saturating_reduce(amount / 2u128.into())
			});
		}
	}

	impl<T: Config> BitcoinFissionMinting<T::AccountId, T::Balance> for Pallet<T>
	where
		<T as Config>::Balance: From<u128>,
		<T as Config>::Balance: Into<u128>,
	{
		type Weights = FissionMintingWeightAdapter<T>;

		fn request_mint(
			account_id: &T::AccountId,
			fission_id: FissionId,
			lock_id: BitcoinLockId,
			amount: T::Balance,
		) -> sp_runtime::DispatchResult {
			if amount.is_zero() {
				return Ok(());
			}

			let pending_index = NextPendingBitcoinMintIndex::<T>::get();
			PendingMintIndicesByLockId::<T>::try_mutate(lock_id, |pending_indices| {
				ensure!(
					pending_indices.len() < T::MaxPendingMintsPerUtxo::get() as usize,
					Error::<T>::TooManyPendingMints
				);
				pending_indices
					.try_push(pending_index)
					.map_err(|_| Error::<T>::TooManyPendingMints)
			})?;
			PendingBitcoinMintsByIndex::<T>::insert(
				pending_index,
				PendingBitcoinMint {
					fission_id,
					lock_id,
					account_id: account_id.clone(),
					remaining_amount: amount,
					max_amount_per_frame: Self::get_bitcoin_mint_payout_cap(amount),
				},
			);
			NextPendingBitcoinMintIndex::<T>::put(pending_index.saturating_add(1));
			Ok(())
		}

		fn record_mint_repayment(amount: T::Balance) {
			MintedBitcoinMicrogons::<T>::mutate(|mint| *mint = mint.saturating_sub(amount));
		}
	}

	impl<T: Config> BurnEventHandler<T::Balance> for Pallet<T>
	where
		<T as Config>::Balance: Into<u128>,
		<T as Config>::Balance: From<u128>,
	{
		fn on_argon_burn(microgons: &T::Balance) {
			Self::on_argon_burn(*microgons);
		}
	}

	impl<T: Config> BitcoinMintedProvider<T::Balance> for Pallet<T> {
		fn minted_bitcoin_microgons() -> T::Balance {
			MintedBitcoinMicrogons::<T>::get()
		}
	}

	#[derive(
		Debug, Clone, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, MaxEncodedLen,
	)]
	pub enum MintType {
		Bitcoin,
		Mining,
	}

	#[derive(
		Debug,
		Clone,
		Copy,
		PartialEq,
		Eq,
		Encode,
		Decode,
		DecodeWithMemTracking,
		TypeInfo,
		MaxEncodedLen,
	)]
	pub struct MintPayoutProgress {
		/// Eligible attempts in the cursor's frame, including failed currency mints.
		/// Ineligible entries and queue holes do not consume this allowance.
		pub attempts_in_frame: u32,
		/// Exclusive queue index ending the current scan. Below target this remains fixed across
		/// blocks and frames until reached, so appended requests cannot delay restarting the scan.
		pub scan_end_index: MintIndex,
	}

	#[derive(
		Debug,
		Clone,
		PartialEq,
		Eq,
		Encode,
		Default,
		Decode,
		DecodeWithMemTracking,
		TypeInfo,
		MaxEncodedLen,
	)]
	pub struct MintAction<B>
	where
		B: Codec + MaxEncodedLen,
	{
		pub argon_burned: B,
		pub argon_minted: B,
		pub bitcoin_minted: B,
	}

	#[derive(
		Debug,
		Clone,
		PartialEq,
		Eq,
		Encode,
		Default,
		Decode,
		DecodeWithMemTracking,
		TypeInfo,
		MaxEncodedLen,
	)]
	pub struct MintQueueCursor {
		/// Oldest index that may still have an unpaid entitlement.
		#[codec(compact)]
		pub payout_start_index: MintIndex,
		/// Next index to examine. Unfinished below-target scans continue across frames.
		#[codec(compact)]
		pub payout_cursor_index: MintIndex,
		pub payout_cursor_frame_id: Option<FrameId>,
	}

	#[derive(
		Debug, Clone, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, MaxEncodedLen,
	)]
	#[scale_info(skip_type_params(T))]
	pub struct PendingBitcoinMint<T: Config>
	where
		T::AccountId: Codec + MaxEncodedLen,
		T::Balance: Codec + MaxEncodedLen,
	{
		/// Owner-local Fission containing this mint position.
		#[codec(compact)]
		pub fission_id: FissionId,
		/// Source Lock backing this Fission position.
		#[codec(compact)]
		pub lock_id: BitcoinLockId,
		/// Owner of the Fission and recipient of its eventual mint.
		pub account_id: T::AccountId,
		/// Unpaid position liability remaining in the FIFO queue.
		#[codec(compact)]
		pub remaining_amount: T::Balance,
		/// Maximum amount this position may mint in one frame.
		#[codec(compact)]
		pub max_amount_per_frame: T::Balance,
	}

	impl<T: Config> BlockRewardsEventHandler<T::AccountId, T::Balance> for Pallet<T>
	where
		<T as Config>::Balance: Into<u128>,
		<T as Config>::Balance: From<u128>,
	{
		fn rewards_created(payout: &[BlockPayout<T::AccountId, T::Balance>]) {
			let mut microgons = T::Balance::zero();
			for reward in payout {
				microgons.saturating_accrue(reward.argons);
			}
			if microgons != T::Balance::zero() {
				Self::track_block_mint(microgons);
			}
		}
	}
}

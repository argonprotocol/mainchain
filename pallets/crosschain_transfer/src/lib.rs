#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub use argon_primitives::{ArgonApprovalsNonce, GatewayActivityNonce, GatewayState, SourceChain};
pub use pallet::*;
pub use weights::{prove_gateway_activity_with_providers, WeightInfo, WithProviderWeights};

use argon_ethereum_contracts::minting_gateway::{
	GATEWAY_ACTIVITY_NONCE_OFFSET, GATEWAY_ACTIVITY_NONCE_SLOT,
};
use argon_primitives::{
	treasury::BondLotId, CrosschainGatewayProvider, EthereumAccountStorageProof, Moment,
	TreasuryPoolProvider, UniswapPurchaseProvider,
};
use gateway_activity::GatewayActivityBlock;
use pallet_prelude::*;

/// Optional backing selection bounded by the Treasury provider's stored collateral limit.
pub type BondCollateralIds<T> = BoundedVec<
	BondLotId,
	<<T as Config>::TreasuryPoolProvider as TreasuryPoolProvider<
		<T as frame_system::Config>::AccountId,
	>>::MaxBondCollateralLots,
>;

mod approval_queue;
mod evm;
mod gateway_activity;
mod gateway_activity_proof;
pub use gateway_activity_proof::{GatewayActivityLogs, MAX_GATEWAY_ACTIVITY_LOG_DATA_BYTES};
pub mod migrations;
mod minting_authority;
mod transfer_out;

#[cfg(test)]
mod mock;

#[cfg(test)]
mod tests;

#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;
mod weights;
pub use transfer_out::{
	MintingAuthorityTransferReservation, PendingCollateralizationRequest, TransferOutOfArgon,
	TransferOutState,
};

pub(crate) enum CouncilMemberSource<'a, T: Config> {
	ExistingCouncil(&'a GlobalIssuanceCouncil<T>),
	VaultAccounts(BoundedVec<T::AccountId, T::MaxCouncilMembers>),
}

pub(crate) const GATEWAY_ACTIVITY_STORAGE_SLOT_COUNT: u32 = 3;
type GatewayActivityStorageSlots = ConstU32<GATEWAY_ACTIVITY_STORAGE_SLOT_COUNT>;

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
#[scale_info(skip_type_params(MaxActivityLogs))]
/// A complete locator's activity logs, authenticated by a shared account/storage proof.
pub struct GatewayActivityStorageProof<MaxActivityLogs: Get<u32>> {
	#[codec(compact)]
	pub locator_index: u64,
	/// Previous locator hash used by the contract to seed this locator's activity root.
	/// This witness is authenticated by reconstructing the proven root, not a local cursor.
	pub activity_root_seed: H256,
	pub storage_proof: EthereumAccountStorageProof<GatewayActivityStorageSlots>,
	pub activity_logs: GatewayActivityLogs<MaxActivityLogs>,
}

#[frame_support::pallet]
pub mod pallet {
	use super::*;
	use crate::weights::GatewayObserverWeights;
	use alloc::{boxed::Box, vec::Vec};
	use argon_primitives::{
		bitcoin::LiquidId,
		block_seal::{BlockSealAuthorityId, FrameId},
		ethereum::{
			EthereumBlockNumber, EthereumReceiptLogProofBatch as BaseEthereumReceiptLogProofBatch,
			EthereumReceiptLogProofBlock as BaseEthereumReceiptLogProofBlock,
			MAX_ETHEREUM_HEADER_CHAIN_LEN,
		},
		vault::BitcoinVaultProvider,
		AccountCommitmentBalances, AccountCommitmentTransfer, AccountCommitmentsProvider,
		CallTxPoolKeyProvider, CallTxValidityProvider, CollectBlockerProvider,
		CrosschainTransferProvider, EthereumVerifyProvider, GatewayTransferObserver,
		GatewayTransferObserverWeightInfo, OnNewSlot, OperationalAccountsHook, TickProvider,
		TreasuryPoolProvider,
	};
	pub use argon_primitives::{AccountTransferTotals, AssetKind};
	use frame_support::{
		dispatch::{DispatchClass, Pays},
		traits::{
			fungible::{InspectHold, Mutate, MutateHold},
			Hooks,
		},
	};
	use polkadot_sdk::{
		frame_support::traits::IsSubType,
		frame_system::{ensure_root, ensure_signed},
		sp_core::ecdsa::KeccakSignature,
		sp_crypto_hashing::blake2_256,
		sp_runtime::{transaction_validity::InvalidTransaction, BoundedBTreeMap},
	};

	const STORAGE_VERSION: StorageVersion = StorageVersion::new(6);

	pub(super) const WEI_PER_ETH: u128 = 1_000_000_000_000_000_000;

	#[pallet::pallet]
	#[pallet::storage_version(STORAGE_VERSION)]
	pub struct Pallet<T>(_);

	#[pallet::config]
	#[pallet::disable_frame_system_supertrait_check]
	pub trait Config:
		polkadot_sdk::frame_system::Config<
		AccountId = argon_primitives::AccountId,
		RuntimeEvent: From<Event<Self>>,
	>
	{
		/// Balance type used for inbound payouts and crosschain transfer accounting.
		type Balance: AtLeast32BitUnsigned
			+ Member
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

		/// Canonical Ethereum burn-accounting account representing funds moved to Ethereum.
		#[pallet::constant]
		type EthereumBurnAccount: Get<Self::AccountId>;

		/// Native Argon currency implementation
		type NativeCurrency: Mutate<Self::AccountId, Balance = Self::Balance>
			+ MutateHold<Self::AccountId, Reason = Self::RuntimeHoldReason, Balance = Self::Balance>
			+ InspectHold<Self::AccountId, Reason = Self::RuntimeHoldReason, Balance = Self::Balance>;

		/// Ownership-token currency implementation
		type OwnershipCurrency: Mutate<Self::AccountId, Balance = Self::Balance>
			+ MutateHold<Self::AccountId, Reason = Self::RuntimeHoldReason, Balance = Self::Balance>
			+ InspectHold<Self::AccountId, Reason = Self::RuntimeHoldReason, Balance = Self::Balance>
			+ Inspect<Self::AccountId, Balance = Self::Balance>;

		/// Runtime hold reason used for transfer-out minting authority tips.
		type RuntimeHoldReason: From<HoldReason>;

		/// Ethereum proof verifier for receipt and header-chain validation.
		type EthereumVerifier: EthereumVerifyProvider;

		/// Observes incoming gateway deliveries and the lifecycle of outgoing requests for both
		/// assets.
		type GatewayTransferObserver: GatewayTransferObserver<Self::AccountId, Self::Balance>;

		/// Existing operational-accounts hook for qualifying inbound Argon transfers.
		type OperationalAccountsHook: OperationalAccountsHook<Self::AccountId, Self::Balance>;

		/// Shared vault provider used to resolve local Minting Authority ownership.
		type VaultProvider: BitcoinVaultProvider<
			AccountId = Self::AccountId,
			Balance = Self::Balance,
		>;

		/// Treasury bond provider used to resolve live committed Argon bond collateral for Minting
		/// Authorities.
		type TreasuryPoolProvider: TreasuryPoolProvider<Self::AccountId, Balance = Self::Balance>;

		/// Shared price provider used to snapshot the council-managed Argonot floor.
		type PriceProvider: argon_primitives::PriceProvider<Self::Balance>;

		/// Runtime frame provider used for collect-due alignment on queued council work.
		type CurrentFrameId: Get<FrameId>;

		/// Records eligibility after delivery. Failed admission rolls back its accounting while
		/// delivered funds remain spendable and gateway activity continues.
		type UniswapPurchaseProvider: UniswapPurchaseProvider<Self::AccountId>;

		/// Runtime tick provider used for transfer age checks.
		type CurrentTick: Get<Tick>;

		/// Runtime tick provider used to convert authenticated Ethereum purchase timestamps into
		/// local tick age.
		type TickProvider: TickProvider<Self::Block>;

		/// Maximum number of ordered gateway activities that may share one receipt proof.
		#[pallet::constant]
		type MaxActivitiesPerReceiptProof: Get<u32>;

		/// Maximum number of proven receipt proofs that may be supplied in one extrinsic.
		#[pallet::constant]
		type MaxReceiptProofsPerExtrinsic: Get<u32>;

		/// Maximum activities in one complete gateway locator storage proof.
		#[pallet::constant]
		type MaxActivitiesPerGatewayProof: Get<u32>;

		/// Runtime-reserved bytes for the signer, signature, transaction extensions,
		/// extrinsic version, and outer length prefix, excluding the call itself.
		type GatewayProofExtrinsicOverheadBytes: Get<u32>;

		/// Maximum number of members the active Global Issuance Council may carry.
		#[pallet::constant]
		type MaxCouncilMembers: Get<u32>;

		/// Maximum number of contiguous queue approvals one council member may submit in one call.
		#[pallet::constant]
		type MaxQueueApprovalsPerCall: Get<u32>;

		/// Ethereum-block window added to the latest verified block when opening a
		/// transfer out.
		#[pallet::constant]
		type TransferOutValidityEthereumBlocks: Get<EthereumBlockNumber>;

		/// Maximum age, in ticks, of the verified Ethereum execution anchor used to open a
		/// transfer out.
		#[pallet::constant]
		type MaxVerifiedExecutionBlockAgeTicks: Get<Tick>;

		/// Minting authority tip rate applied to transfer-out requests in basis points.
		#[pallet::constant]
		type TransferOutMintingAuthorityTipBasisPoints: Get<u32>;

		/// Minimum normalized collateral increment accepted for one transfer unless the increment
		/// completes the remaining uncovered amount.
		#[pallet::constant]
		type MinTransferCollateralIncrement: Get<Self::Balance>;

		/// Default minimum normalized microgon value required to register a Minting Authority on
		/// one destination chain.
		#[pallet::constant]
		type DefaultMinimumMintingAuthorityMicrogonValue: Get<Self::Balance>;

		/// Maximum number of non-terminal transfer-out requests tracked for one destination chain.
		#[pallet::constant]
		type MaxPendingTransferOutsPerDestinationChain: Get<u32>;

		/// Minimum remaining frame commitment required when reading vault committed collateral
		/// capacity for council weighting and Minting Authority collateral.
		#[pallet::constant]
		type CouncilRotationFrames: Get<FrameId>;

		/// Weight implementation for pallet calls and hooks.
		type WeightInfo: WeightInfo;
	}

	#[pallet::hooks]
	impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
		fn integrity_test() {
			use argon_ethereum_contracts::minting_gateway::MAX_GATEWAY_ACTIVITIES_PER_BLOCK;

			assert!(
				MAX_GATEWAY_ACTIVITIES_PER_BLOCK <= T::MaxActivitiesPerGatewayProof::get(),
				"runtime activity capacity is below the gateway contract cap",
			);
			let maximum_log_data = u64::from(MAX_GATEWAY_ACTIVITIES_PER_BLOCK) *
				u64::from(argon_primitives::MAX_ETHEREUM_LOG_DATA_BYTES);
			assert!(
				maximum_log_data <= u64::from(MAX_GATEWAY_ACTIVITY_LOG_DATA_BYTES),
				"gateway contract cap exceeds the aggregate log-data capacity",
			);

			// Pallet/call indexes, source chain, and compact previous activity nonce.
			let call_prefix_bytes =
				<(u8, u8, SourceChain, codec::Compact<GatewayActivityNonce>)>::max_encoded_len();
			let maximum_bytes = *T::BlockLength::get().max.get(DispatchClass::Normal) as usize;
			let maximum_weight = T::BlockWeights::get()
				.get(DispatchClass::Normal)
				.max_extrinsic
				.expect("gateway proofs require a normal-extrinsic weight limit");
			let pool_weight = T::WeightInfo::provider_tx_pool_key()
				.saturating_add(T::WeightInfo::provider_validate_transaction());
			let receipt_blocks = T::MaxReceiptProofsPerExtrinsic::get();
			let receipt_activities =
				receipt_blocks.saturating_mul(T::MaxActivitiesPerReceiptProof::get());
			let storage_activities = T::MaxActivitiesPerGatewayProof::get();
			let maximum_application = weights::maximum_gateway_activity_application_weight::<T>();
			let maximum_cleanup_weight = weights::pending_transfer_cleanup::<T>(
				T::MaxPendingTransferOutsPerDestinationChain::get(),
			)
			.saturating_add(T::WeightInfo::count_expiring_transfers(1))
			.saturating_add(
				GatewayObserverWeights::<T>::on_transfer_out_refunded()
					.saturating_mul(T::MaxPendingTransferOutsPerDestinationChain::get().into()),
			);
			let storage_weight = weights::prove_gateway_activity_storage_with_providers::<T>(
				storage_activities,
				argon_primitives::MAX_ETHEREUM_HEADER_CHAIN_LEN,
				maximum_application.saturating_mul(storage_activities.into()),
				maximum_cleanup_weight,
			);
			let receipt_weight = weights::prove_gateway_activity_with_providers::<T>(
				receipt_blocks,
				receipt_activities,
				maximum_application.saturating_mul(receipt_activities.into()),
				maximum_cleanup_weight,
			);
			let proofs = [
				(
					"storage",
					GatewayActivityStorageProof::<T::MaxActivitiesPerGatewayProof>::max_encoded_len(
					),
					storage_weight,
				),
				(
					"receipt",
					GatewayActivityReceiptProofBatch::<T>::max_encoded_len(),
					receipt_weight,
				),
			];

			for (kind, proof_bytes, proof_weight) in proofs {
				assert!(
					proof_bytes
						.saturating_add(call_prefix_bytes)
						.saturating_add(T::GatewayProofExtrinsicOverheadBytes::get() as usize) <=
						maximum_bytes,
					"maximum gateway {kind} proof exceeds the normal-extrinsic byte limit",
				);
				assert!(
					proof_weight.saturating_add(pool_weight).all_lte(maximum_weight),
					"maximum gateway {kind} proof exceeds the normal-extrinsic weight limit: {} > {}",
					proof_weight.saturating_add(pool_weight).ref_time(),
					maximum_weight.ref_time(),
				);
			}
		}
	}

	#[pallet::extra_constants]
	impl<T: Config> Pallet<T> {
		/// Maximum aggregate event data carried by one storage-proof locator.
		pub fn max_gateway_activity_log_data_bytes() -> u32 {
			MAX_GATEWAY_ACTIVITY_LOG_DATA_BYTES
		}

		/// Maximum execution headers carried in one receipt proof's target-to-anchor chain.
		pub fn max_proof_execution_header_depth() -> u32 {
			MAX_ETHEREUM_HEADER_CHAIN_LEN
		}
	}

	/// Monotonic position of one council approval item in the Argon-side queue.
	pub type CouncilApprovalQueueNonce = u64;
	/// Per-sender nonce/counter of a TransferOutOfArgon used to keep otherwise identical
	/// transfer-out requests distinct.
	pub type TransferOutRequestNonce = u64;

	#[derive(
		Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen,
	)]
	/// Source-chain config accepted by this deployment.
	pub enum ChainConfig {
		/// Configuration shared by EVM-family gateway deployments such as Ethereum and Base.
		Evm {
			/// Chain id used when verifying gateway approvals and transfer signatures.
			#[codec(compact)]
			chain_id: u64,
			/// Gateway contract address for this source chain.
			gateway: H160,
			/// Argon token contract address on this source chain.
			argon_token: H160,
			/// Argonot token contract address on this source chain.
			argonot_token: H160,
		},
	}

	#[derive(
		Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, DebugNoBound, TypeInfo,
	)]
	#[scale_info(skip_type_params(T))]
	/// One inbound transfer observed on a source-chain gateway and settled to an Argon account.
	pub struct TransferToArgonActivity<T: Config> {
		/// Position of this transfer in the gateway activity stream for the source chain.
		#[codec(compact)]
		pub gateway_activity_nonce: GatewayActivityNonce,
		/// Source-chain account that sent the transfer.
		pub from: H160,
		/// Asset the recipient receives on Argon.
		pub asset: AssetKind,
		/// Recipient account on Argon.
		pub to: T::AccountId,
		/// Amount transferred for this activity.
		#[codec(compact)]
		pub amount: T::Balance,
	}

	#[derive(
		Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen,
	)]
	pub struct SwapPurchaseEvidence {
		/// Nonzero recipient-local Liquid to repay; None means an ordinary purchase.
		pub repay_liquid_id: Option<LiquidId>,
		/// SCALE-encoded owner authorization of the Ethereum sender. Invalid signatures skip
		/// Liquid repayment while preserving ordinary buy admission and delivery.
		/// At most one signature-type byte plus 65 signature bytes.
		pub repay_signature: BoundedVec<u8, ConstU32<66>>,
		pub usdc_token: H160,
		pub usdc_spent: U256,
		pub argon_bought: U256,
		pub pool_manager: H160,
		pub pool_id: H256,
		/// Native token1/token0 square-root price before the swap, scaled by 2^96.
		pub sqrt_price_before_x96: U256,
		/// Native token1/token0 square-root price after the swap, scaled by 2^96.
		pub sqrt_price_after_x96: U256,
	}

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		Copy,
		PartialEq,
		Eq,
		Debug,
		TypeInfo,
		MaxEncodedLen,
	)]
	/// Reason Argon stopped applying further gateway activities for one source chain.
	pub enum GatewaySyncPauseReason {
		/// Paused explicitly by governance or root action.
		Manual,
		/// A recognized gateway event could not be decoded into the expected payload.
		MalformedGatewayActivity,
		/// A transfer referenced a token that is not configured for this source chain.
		UnsupportedToken,
		/// A proven authority activity referenced a signer Argon does not know locally.
		MintingAuthorityNotFound,
		/// A proven authority activity did not match the authority's current lifecycle stage.
		UnexpectedMintingAuthorityState,
		/// A proven authority activity disagreed with the local authority record.
		MintingAuthorityMismatch,
		/// The relayer repayment pricing needed to absorb a proven activation is missing or
		/// invalid.
		MissingMintingAuthorityActivationRepaymentPricing,
		/// A proven activation could not reconcile the local reimbursement hold it expected to
		/// settle.
		MintingAuthorityActivationRepaymentMismatch,
		/// A proven gateway activity referenced a council snapshot Argon no longer retained.
		GlobalIssuanceCouncilNotFound,
		/// The gateway's reported circulation or collateral no longer matched Argon's expectation.
		GatewayStateDrift,
	}

	impl From<DispatchError> for GatewaySyncPauseReason {
		fn from(_: DispatchError) -> Self {
			Self::GatewayStateDrift
		}
	}

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		Copy,
		PartialEq,
		Eq,
		Debug,
		TypeInfo,
		MaxEncodedLen,
	)]
	/// Recorded stop point for a paused gateway so operators can see what landed safely and what
	/// still needs investigation.
	pub struct GatewaySyncPause {
		/// Last gateway activity nonce Argon is confident was applied correctly.
		#[codec(compact)]
		pub last_good_gateway_activity_nonce: GatewayActivityNonce,
		/// First gateway activity nonce Argon refused to advance past.
		#[codec(compact)]
		pub failed_gateway_activity_nonce: GatewayActivityNonce,
		/// Operator-facing explanation for why forward sync is blocked.
		pub reason: GatewaySyncPauseReason,
	}

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		Copy,
		PartialEq,
		Eq,
		Debug,
		TypeInfo,
		MaxEncodedLen,
	)]
	/// Lifecycle state of one locally tracked Minting Authority.
	pub enum MintingAuthorityState {
		/// Registered locally and approved by council, but not yet confirmed by proven gateway
		/// activity.
		PendingActivation,
		/// Confirmed active and able to reserve collateral for outbound transfers.
		Active,
		/// Marked for retirement and waiting for proven gateway deactivation.
		Deactivating,
	}

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		Copy,
		PartialEq,
		Eq,
		Debug,
		TypeInfo,
		MaxEncodedLen,
	)]
	#[pallet::composite_enum]
	/// Balance holds created by this pallet.
	pub enum HoldReason {
		/// Tip held from a transfer-out request until finalization or cancel resolves it.
		TransferOutMintingAuthorityTip,
		/// Estimated relayer reimbursement held until a Minting Authority activation is proven.
		MintingAuthorityActivationRepayment,
	}

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		PartialEq,
		Eq,
		DebugNoBound,
		TypeInfo,
		MaxEncodedLen,
	)]
	#[scale_info(skip_type_params(T))]
	/// One signer-weighted member record in the active Global Issuance Council snapshot.
	pub struct GlobalIssuanceCouncilMember<T: Config> {
		/// Argon account that owns the vault weight behind this seat.
		pub account_id: T::AccountId,
		/// Signer this seat uses when approving gateway updates on the destination chain.
		pub signer: H160,
		/// Voting power this member contributes to quorum on this council snapshot.
		pub weight: T::Balance,
	}

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		PartialEq,
		Eq,
		DebugNoBound,
		TypeInfo,
		MaxEncodedLen,
	)]
	#[scale_info(skip_type_params(T))]
	/// Frozen council snapshot used to verify queue approvals and outbound transfer collateral
	/// math.
	pub struct GlobalIssuanceCouncil<T: Config> {
		/// Maximum accepted transfer quote, in microgons per whole Argonot. Voting weights use
		/// the conservative market floor independently of this outstanding-transfer ceiling.
		pub epoch_microgons_per_argonot: T::Balance,
		/// Signer-keyed council membership at the moment this snapshot became canonical.
		pub members: BoundedBTreeMap<H160, GlobalIssuanceCouncilMember<T>, T::MaxCouncilMembers>,
		/// Total voting power available for quorum decisions against this snapshot.
		pub total_weight: T::Balance,
		/// Signed council format: 0 preserves existing commitments; new councils use 1.
		pub version: u8,
		/// Signed cumulative USD inflation, scaled by 10^18.
		pub inflation_percent_since_launch: i128,
	}

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		Copy,
		PartialEq,
		Eq,
		Debug,
		TypeInfo,
		MaxEncodedLen,
	)]
	/// Object being approved by the council queue.
	pub enum CouncilApprovalTargetId {
		/// Activation of the minting authority identified by this destination-chain signing key.
		MintingAuthorityActivation(H160),
		/// Deactivation of the minting authority identified by this destination-chain signing key.
		MintingAuthorityDeactivation(H160),
		/// Rotation to the council snapshot identified by this hash.
		GlobalIssuanceCouncilRotation(H256),
	}

	#[derive(
		Encode, Decode, DecodeWithMemTracking, CloneNoBound, DebugNoBound, TypeInfo, MaxEncodedLen,
	)]
	#[scale_info(skip_type_params(T))]
	/// One ordered council work item that must gather signatures before the destination-chain
	/// gateway can accept it.
	pub struct CouncilApprovalQueueEntry<T: Config> {
		/// Council snapshot whose weights and signers govern this approval item.
		pub approving_council_hash: H256,
		/// Runtime object the council is authorizing.
		pub target: CouncilApprovalTargetId,
		/// Hash of the concrete payload Ethereum will later verify for this target.
		pub target_payload_hash: H256,
		/// First frame where missing signatures should start blocking vault collect.
		#[codec(compact)]
		pub due_frame_id: FrameId,
		/// Previous approval hash in the queue chain so Ethereum can enforce ordering.
		pub previous_approval_hash: H256,
		/// Hash council members actually sign for this queue item.
		pub approval_hash: H256,
		/// Weight already accumulated from recorded signatures.
		pub approved_total_weight: T::Balance,
		/// Signatures already attached to this queue item, keyed by council signer.
		pub signatures: BoundedBTreeMap<H160, KeccakSignature, T::MaxCouncilMembers>,
	}

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		PartialEq,
		Eq,
		DebugNoBound,
		TypeInfo,
		MaxEncodedLen,
	)]
	#[scale_info(skip_type_params(T))]
	/// Argon-side view of one Minting Authority, including gateway-proven collateral and local
	/// tentative outbound reservations.
	pub struct MintingAuthority<T: Config> {
		/// Vault operator that owns this authority's backing on Argon.
		pub account_id: T::AccountId,
		/// Destination chain where this authority signs and underwrites issuance.
		pub destination_chain: SourceChain,
		/// Signer identity this authority uses on the destination chain.
		pub destination_signing_key: H160,
		/// Where this authority sits in the activation / active / retirement flow.
		pub state: MintingAuthorityState,
		/// Microgon collateral still available according to the last proven gateway state.
		pub gateway_remaining_microgon_collateral: T::Balance,
		/// Micronot collateral still available according to the last proven gateway state.
		pub gateway_remaining_micronot_collateral: T::Balance,
		/// Microgon collateral currently tentatively reserved for outbound transfers not yet
		/// proven back.
		pub pending_reserved_microgon_collateral: T::Balance,
		/// Micronot collateral currently tentatively reserved for outbound transfers not yet
		/// proven back.
		pub pending_reserved_micronot_collateral: T::Balance,
		/// Live outbound transfers this authority is tentatively backing, oldest first so newer
		/// reservations can be invalidated from the tail when the gateway settles differently than
		/// Argon expected.
		pub active_pending_transfer_ids:
			BoundedVec<H256, <T as Config>::MaxPendingTransferOutsPerDestinationChain>,
		/// Queue item that must be incorporated by the gateway before this authority can complete
		/// activation.
		pub activation_approval_queue_nonce: CouncilApprovalQueueNonce,
		/// Flat activation reimbursement quote snapshotted when this authority entered the queue.
		#[codec(compact)]
		pub activation_base_repayment_quote: T::Balance,
		/// Total signature-side activation reimbursement quote snapshotted when this authority
		/// entered the queue.
		#[codec(compact)]
		pub activation_signature_repayment_quote: T::Balance,
		/// Queue item carrying the council-approved Ethereum deactivation while the local state is
		/// already in `Deactivating`.
		pub deactivation_approval_queue_nonce: Option<CouncilApprovalQueueNonce>,
	}

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		PartialEq,
		Eq,
		DebugNoBound,
		TypeInfo,
		MaxEncodedLen,
	)]
	#[scale_info(skip_type_params(T))]
	/// Per-destination-chain pricing inputs used to repay relayers who batch Minting Authority
	/// activations onto Ethereum.
	pub struct MintingAuthorityActivationRepaymentPricing<T: Config> {
		/// Reviewed EVM gas units attributed to one activated authority in the batch payload.
		#[codec(compact)]
		pub activation_gas_cost: u128,
		/// Reviewed EVM gas units attributed to one supplied council signature in the activation
		/// tranche's shared signed updates.
		#[codec(compact)]
		pub signature_gas_cost: u128,
		/// Fallback wei paid per unit of Ethereum gas when fresh oracle pricing is unavailable.
		#[codec(compact)]
		pub estimated_wei_per_gas: u128,
		/// Fallback Argon-denominated value of one ETH, expressed in microgons, when fresh oracle
		/// pricing is unavailable.
		pub estimated_microgons_per_eth: T::Balance,
	}

	#[derive(
		Encode,
		Decode,
		DecodeWithMemTracking,
		Clone,
		PartialEq,
		Eq,
		DebugNoBound,
		TypeInfo,
		MaxEncodedLen,
	)]
	#[scale_info(skip_type_params(T))]
	/// Argon and Argonot circulation components tracked for one source chain.
	pub struct SourceChainCirculation<T: Config> {
		/// Argon-denominated circulation component.
		pub argon_circulation: T::Balance,
		/// Argonot-denominated circulation component.
		pub argonot_circulation: T::Balance,
	}

	impl<T: Config> Default for SourceChainCirculation<T> {
		fn default() -> Self {
			Self {
				argon_circulation: T::Balance::default(),
				argonot_circulation: T::Balance::default(),
			}
		}
	}

	/// One proven contiguous activity slice backed by a combined receipt proof for one execution
	/// block.
	pub type GatewayActivityReceiptProofBlock<T> =
		BaseEthereumReceiptLogProofBlock<<T as Config>::MaxActivitiesPerReceiptProof>;

	/// Ordered proof batch supplied to `prove_gateway_activity(...)`.
	pub type GatewayActivityReceiptProofBatch<T> = BaseEthereumReceiptLogProofBatch<
		<T as Config>::MaxReceiptProofsPerExtrinsic,
		<T as Config>::MaxActivitiesPerReceiptProof,
	>;

	#[pallet::storage]
	/// Config accepted for each supported source chain.
	pub type ChainConfigBySourceChain<T: Config> =
		StorageMap<_, Blake2_128Concat, SourceChain, ChainConfig, OptionQuery>;

	#[pallet::storage]
	/// Latest proven gateway activity snapshot for each source chain.
	pub type GatewayStateBySourceChain<T: Config> =
		StorageMap<_, Blake2_128Concat, SourceChain, GatewayState<T::Balance>, OptionQuery>;

	#[pallet::storage]
	/// Pause state recorded when a canonical gateway activity cannot be applied safely.
	pub type GatewaySyncPauseBySourceChain<T: Config> =
		StorageMap<_, Blake2_128Concat, SourceChain, GatewaySyncPause, OptionQuery>;

	#[pallet::storage]
	/// Cumulative inbound and outbound transfer totals for each local account.
	pub type TransferTotalsByAccount<T: Config> = StorageMap<
		_,
		Blake2_128Concat,
		T::AccountId,
		AccountTransferTotals<T::Balance>,
		ValueQuery,
	>;

	#[pallet::storage]
	/// Latest council approval queue nonce signed by this account for one destination chain.
	pub type CouncilApprovalCursorByDestinationChainAndAccountId<T: Config> = StorageDoubleMap<
		_,
		Blake2_128Concat,
		SourceChain,
		Blake2_128Concat,
		T::AccountId,
		CouncilApprovalQueueNonce,
		OptionQuery,
	>;

	#[pallet::storage]
	/// The registered council signer for each account on each destination chain.
	pub type CouncilSignerByDestinationChainAndAccountId<T: Config> = StorageDoubleMap<
		_,
		Blake2_128Concat,
		SourceChain,
		Blake2_128Concat,
		T::AccountId,
		H160,
		OptionQuery,
	>;

	#[pallet::storage]
	/// A staged council signer rotation for the next council activation on each destination chain.
	pub type PendingCouncilSignerByDestinationChainAndAccountId<T: Config> = StorageDoubleMap<
		_,
		Blake2_128Concat,
		SourceChain,
		Blake2_128Concat,
		T::AccountId,
		H160,
		OptionQuery,
	>;

	#[pallet::storage]
	/// The active Global Issuance Council hash in force for each destination chain.
	pub type ActiveGlobalIssuanceCouncilByDestinationChain<T: Config> =
		StorageMap<_, Blake2_128Concat, SourceChain, H256, OptionQuery>;

	#[pallet::storage]
	/// Latest proved gateway acceptance ceiling, in microgons per whole Argonot.
	pub type CurrentTransferOutMicrogonsPerArgonotByDestinationChain<T: Config> =
		StorageMap<_, Blake2_128Concat, SourceChain, T::Balance, OptionQuery>;

	#[pallet::storage]
	/// Previous proved gateway ceiling, retained to quote conservatively across proof-back delays.
	pub type PreviousTransferOutMicrogonsPerArgonotByDestinationChain<T: Config> =
		StorageMap<_, Blake2_128Concat, SourceChain, T::Balance, OptionQuery>;

	#[pallet::storage]
	/// Historical Global Issuance Council snapshots keyed by their signer-ordered council hash.
	pub type GlobalIssuanceCouncilByHash<T: Config> =
		StorageMap<_, Blake2_128Concat, H256, GlobalIssuanceCouncil<T>, OptionQuery>;

	#[pallet::storage]
	/// The latest queued council hash that should govern the next queue entry on each destination
	/// chain.
	pub type LatestQueuedCouncilHashByDestinationChain<T: Config> =
		StorageMap<_, Blake2_128Concat, SourceChain, H256, OptionQuery>;

	#[pallet::storage]
	/// Minimum active and queued gateway ceiling. New transfers also clamp this to the market
	/// floor.
	pub type TransferOutQuoteMicrogonsPerArgonotByDestinationChain<T: Config> =
		StorageMap<_, Blake2_128Concat, SourceChain, T::Balance, OptionQuery>;

	#[pallet::storage]
	/// Active transfer counts keyed by their quote in microgons per whole Argonot. The largest
	/// key gives the required gateway ceiling without scanning transfer records at rotation.
	pub type PendingTransferOutQuoteCountsByDestinationChain<T: Config> = StorageMap<
		_,
		Blake2_128Concat,
		SourceChain,
		BoundedBTreeMap<T::Balance, u32, T::MaxPendingTransferOutsPerDestinationChain>,
		ValueQuery,
	>;

	#[pallet::storage]
	/// The next outbound approval-queue nonce to assign on each destination chain.
	pub type NextCouncilApprovalQueueNonceByDestinationChain<T: Config> =
		StorageMap<_, Blake2_128Concat, SourceChain, CouncilApprovalQueueNonce, ValueQuery>;

	#[pallet::storage]
	/// First frame where a new council snapshot may be added to a chain's approval queue.
	pub type NextCouncilRotationFrameByDestinationChain<T: Config> =
		StorageMap<_, Blake2_128Concat, SourceChain, FrameId, OptionQuery>;

	#[pallet::storage]
	/// The ordered outbound council approval queue for each destination chain.
	pub type CouncilApprovalQueueByDestinationChainAndNonce<T: Config> = StorageDoubleMap<
		_,
		Blake2_128Concat,
		SourceChain,
		Twox64Concat,
		CouncilApprovalQueueNonce,
		CouncilApprovalQueueEntry<T>,
		OptionQuery,
	>;

	#[pallet::storage]
	/// Local Minting Authority records keyed by their destination signing key.
	pub type MintingAuthoritiesBySigner<T: Config> =
		StorageMap<_, Blake2_128Concat, H160, MintingAuthority<T>, OptionQuery>;

	#[pallet::type_value]
	pub fn DefaultMinimumMintingAuthorityValue<T: Config>() -> T::Balance {
		T::DefaultMinimumMintingAuthorityMicrogonValue::get()
	}

	#[pallet::storage]
	/// Per-chain override for the minimum normalized microgon value required to register a
	/// Minting Authority.
	pub type MinimumMintingAuthorityValueByDestinationChain<T: Config> = StorageMap<
		_,
		Blake2_128Concat,
		SourceChain,
		T::Balance,
		ValueQuery,
		DefaultMinimumMintingAuthorityValue<T>,
	>;

	#[pallet::storage]
	/// Pricing inputs used to repay relayers for Minting Authority activation batches on each
	/// destination chain.
	pub type MintingAuthorityActivationRepaymentPricingByDestinationChain<T: Config> = StorageMap<
		_,
		Blake2_128Concat,
		SourceChain,
		MintingAuthorityActivationRepaymentPricing<T>,
		OptionQuery,
	>;

	#[pallet::storage]
	/// Next outbound transfer nonce for each sending account.
	pub type NextTransferOutNonceBySendingAccountId<T: Config> =
		StorageMap<_, Blake2_128Concat, T::AccountId, TransferOutRequestNonce, ValueQuery>;

	#[pallet::storage]
	/// Outbound transfers by transfer id.
	pub type TransferOutById<T: Config> =
		StorageMap<_, Blake2_128Concat, H256, TransferOutOfArgon<T>, OptionQuery>;

	#[pallet::storage]
	/// Collateralization requests still open on each destination chain.
	pub type PendingCollateralizationRequestsByChain<T: Config> = StorageMap<
		_,
		Blake2_128Concat,
		SourceChain,
		BoundedVec<
			PendingCollateralizationRequest<T>,
			<T as Config>::MaxPendingTransferOutsPerDestinationChain,
		>,
		ValueQuery,
	>;

	#[pallet::storage]
	/// Number of non-terminal transfer-out requests on each destination chain.
	pub type NonTerminalTransferOutCountByDestinationChain<T: Config> =
		StorageMap<_, Blake2_128Concat, SourceChain, u32, ValueQuery>;

	#[pallet::storage]
	/// Pending outbound principal by destination chain.
	pub type PendingTransferOutCirculationByDestinationChain<T: Config> =
		StorageMap<_, Blake2_128Concat, SourceChain, SourceChainCirculation<T>, ValueQuery>;

	#[pallet::event]
	#[pallet::generate_deposit(pub(super) fn deposit_event)]
	pub enum Event<T: Config> {
		/// A `TransferToArgonStarted` activity was proven and settled locally.
		TransferToArgonSettled { source_chain: SourceChain, transfer: TransferToArgonActivity<T> },
		/// Root force-set the active Global Issuance Council for a destination chain.
		GlobalIssuanceCouncilForced { destination_chain: SourceChain, council_hash: H256 },
		/// A frame transition queued a new Global Issuance Council for destination-chain approval.
		GlobalIssuanceCouncilRotationQueued {
			destination_chain: SourceChain,
			council_hash: H256,
			approval_queue_nonce: CouncilApprovalQueueNonce,
		},
		/// An account registered its council signer for one destination chain.
		CouncilSignerRegistered {
			destination_chain: SourceChain,
			account_id: T::AccountId,
			signer: H160,
		},
		/// An account queued a replacement council signer for the next council update.
		CouncilSignerRotationQueued {
			destination_chain: SourceChain,
			account_id: T::AccountId,
			signer: H160,
		},
		/// An operator account registered a Minting Authority and queued it for council approval.
		MintingAuthorityRegistered {
			destination_chain: SourceChain,
			destination_signing_key: H160,
			account_id: T::AccountId,
			approval_queue_nonce: CouncilApprovalQueueNonce,
		},
		/// An operator queued the council-approved Ethereum deactivation for a Minting Authority.
		MintingAuthorityDeactivationQueued {
			destination_chain: SourceChain,
			destination_signing_key: H160,
			approval_queue_nonce: CouncilApprovalQueueNonce,
		},
		/// Root updated the minimum normalized microgon value required to register a Minting
		/// Authority on one destination chain.
		MinimumMintingAuthorityValueSet {
			destination_chain: SourceChain,
			minimum_value: T::Balance,
		},
		/// Root updated the pricing inputs used to repay relayers for activation batches on one
		/// destination chain.
		MintingAuthorityActivationRepaymentPricingSet { destination_chain: SourceChain },
		/// A council member recorded approval for a queued council update entry.
		QueueEntryApprovalRecorded {
			destination_chain: SourceChain,
			target: CouncilApprovalTargetId,
			approval_queue_nonce: CouncilApprovalQueueNonce,
		},
		/// The queued council update entry reached local quorum.
		QueueEntryApprovalReady {
			destination_chain: SourceChain,
			target: CouncilApprovalTargetId,
			approval_queue_nonce: CouncilApprovalQueueNonce,
		},
		/// A proven Ethereum activation filled the pending local activation fields.
		MintingAuthorityActivationFinalized {
			source_chain: SourceChain,
			destination_signing_key: H160,
		},
		/// A proven activation paid or released the held relayer reimbursement and made the
		/// authority usable.
		MintingAuthorityActivationCompleted {
			destination_chain: SourceChain,
			destination_signing_key: H160,
			relayer_argon_account_id: T::AccountId,
			repayment_amount: T::Balance,
		},
		/// A proven Ethereum deactivation released collateral and removed the local authority
		/// record.
		MintingAuthorityDeactivationFinalized {
			source_chain: SourceChain,
			destination_signing_key: H160,
		},
		/// Gateway proof application paused one source chain at a specific canonical activity.
		GatewaySyncPaused { source_chain: SourceChain, pause: GatewaySyncPause },
		/// Root manually unpaused one source chain.
		GatewayUnpaused { source_chain: SourceChain },
		/// The stored gateway-state snapshot advanced after a proven contiguous batch.
		GatewayStateAdvanced { source_chain: SourceChain, gateway_state: GatewayState<T::Balance> },
		/// A transfer out was opened.
		TransferOutStarted {
			destination_chain: SourceChain,
			transfer_id: H256,
			account_id: T::AccountId,
			asset: AssetKind,
			amount: T::Balance,
			minting_authority_tip: T::Balance,
		},
		/// A minting authority updated transfer collateral.
		TransferCollateralized {
			transfer_id: H256,
			destination_signing_key: H160,
			microgon_collateral: T::Balance,
			micronot_collateral: T::Balance,
		},
		/// A transfer is ready for finalization.
		TransferOutReady { transfer_id: H256 },
		/// A transfer was finalized on the source chain.
		TransferOutFinalized { source_chain: SourceChain, transfer_id: H256 },
		/// A transfer was canceled on the source chain.
		TransferOutCanceled { source_chain: SourceChain, transfer_id: H256 },
		/// A pending collateral reservation was invalidated.
		TransferCollateralInvalidated { transfer_id: H256, destination_signing_key: H160 },
		/// A Uniswap purchase was credited without operational transfer credit.
		TransferToArgonFromSwapSettled {
			source_chain: SourceChain,
			transfer: TransferToArgonActivity<T>,
			purchase: Box<SwapPurchaseEvidence>,
			purchase_tick: Tick,
		},
		/// Delivery succeeded, but purchase admission rolled back. Funds remain spendable and
		/// the gateway nonce advances without a reward or Liquid repayment commitment.
		UniswapPurchaseAdmissionFailed {
			source_chain: SourceChain,
			gateway_activity_nonce: GatewayActivityNonce,
			account: T::AccountId,
			error: DispatchError,
		},
		/// Sender authorization failed; the selection was skipped and ordinary buy rules apply.
		LiquidRepaymentUnauthorized {
			source_chain: SourceChain,
			gateway_activity_nonce: GatewayActivityNonce,
			account: T::AccountId,
			liquid_id: LiquidId,
		},
	}

	#[pallet::error]
	pub enum Error<T> {
		/// The Ethereum event topics or payload do not match `TransferToArgonStarted`.
		InvalidTransferToArgonActivity,
		/// At least one proven gateway-activity block must be supplied.
		NoGatewayProofBlocksProvided,
		/// At least one gateway activity log must be supplied with the receipt proof.
		NoGatewayActivitiesProvided,
		/// The Ethereum verifier rejected the supplied proof.
		InvalidProof,
		/// The source chain is not configured for inbound claims.
		UnsupportedSource,
		/// The gateway does not match the configured gateway address.
		UnsupportedGateway,
		/// The token is not supported under the configured gateway.
		UnsupportedToken,
		/// The caller's expected already-proven gateway activity nonce is stale or incorrect.
		UnexpectedPreviousGatewayActivityNonce,
		/// The proven gateway activity nonce is not the next contiguous nonce.
		UnexpectedGatewayActivityNonce,
		/// Source-chain configuration is missing, has zero identifiers, or changes a canonical
		/// chain/token identity.
		InvalidChainConfig,
		/// The burn account lacks enough balance for the payout.
		InsufficientLiquidity,
		/// The supplied Minting Authority signing key does not exist locally.
		MintingAuthorityNotFound,
		/// The local Minting Authority did not match the proven Ethereum activity.
		MintingAuthorityMismatch,
		/// The local Minting Authority was not in the expected lifecycle state.
		UnexpectedMintingAuthorityState,
		/// The local owner vault could not be resolved.
		UnknownOwnerVault,
		/// The supplied Minting Authority signing key is invalid.
		InvalidMintingAuthoritySigningKey,
		/// The supplied Minting Authority signing key already has a live local authority record.
		MintingAuthorityAlreadyRegistered,
		/// The provided Minting Authority signer proof did not match the recovered Ethereum
		/// signer.
		InvalidMintingAuthoritySigningKeyProof,
		/// The supplied Minting Authority collateral is invalid.
		InvalidMintingAuthorityCollateral,
		/// The active Global Issuance Council has not been seeded for this destination chain.
		GlobalIssuanceCouncilNotFound,
		/// The supplied Global Issuance Council is empty or internally inconsistent.
		InvalidGlobalIssuanceCouncil,
		/// The supplied Global Issuance Council contains the same signer more than once.
		DuplicateGlobalIssuanceCouncilSigner,
		/// The supplied Global Issuance Council contains the same account more than once.
		DuplicateGlobalIssuanceCouncilAccount,
		/// The provided council signer proof did not match the recovered Ethereum signer.
		InvalidCouncilSignerProof,
		/// The origin is not an active Global Issuance Council member for the destination chain.
		GlobalIssuanceCouncilMemberNotFound,
		/// The account has not registered a council signer for this destination chain.
		CouncilSignerNotRegistered,
		/// The Minting Authority approval queue entry does not exist.
		CouncilApprovalQueueEntryNotFound,
		/// This council member already approved the queued Minting Authority.
		CouncilApprovalAlreadyRecorded,
		/// The force-set cut point was behind already confirmed queue progress.
		InvalidForceSetAfterNonce,
		/// The force-set cut would discard a queue entry that already has local quorum.
		CannotForceSetQuorumApprovedQueueEntry,
		/// The provided council approval signature did not match the expected Ethereum signer.
		InvalidCouncilApprovalSignature,
		/// At least one council approval signature must be supplied.
		NoCouncilApprovalSignaturesProvided,
		/// The operator does not have enough remaining committed microgon collateral for this
		/// Minting Authority.
		InsufficientCommittedMicrogonCollateral,
		/// The operator does not have enough remaining committed Argonot collateral for this
		/// Minting Authority.
		InsufficientCommittedArgonotCollateral,
		/// Reserved legacy error for invalid signer-keyed deactivation signatures.
		InvalidMintingAuthorityDeactivationSignature,
		/// The council-managed Argonot floor could not be determined from current pricing.
		InvalidMicrogonsPerArgonot,
		/// The supplied Minting Authority collateral is below the configured per-chain minimum
		/// normalized microgon value.
		MintingAuthorityCollateralBelowMinimum,
		/// The configured activation repayment pricing is internally invalid.
		InvalidMintingAuthorityActivationRepaymentPricing,
		/// The configured activation repayment pricing is missing for this source chain.
		MissingMintingAuthorityActivationRepaymentPricing,
		/// The Ethereum event topics or payload do not match a supported gateway activity.
		InvalidGatewayActivity,
		/// This source chain is paused due to gateway sync misalignment and needs operator
		/// recovery.
		GatewaySyncPaused,
		/// The transfer-out amount is below the selected currency's minimum account balance.
		InvalidTransferOutAmount,
		/// The transfer-out recipient must be nonzero for the destination chain.
		InvalidTransferOutRecipient,
		/// No verifier-backed Ethereum execution block is available to anchor a transfer-out
		/// expiry window.
		MissingVerifiedExecutionBlock,
		/// The latest verifier-backed Ethereum execution block is too old to safely open a new
		/// transfer out.
		StaleVerifiedExecutionBlock,
		/// The outbound transfer record does not exist.
		TransferOutNotFound,
		/// The outbound transfer cannot accept more collateral because it is already fully
		/// covered.
		TransferOutAlreadyReady,
		/// The outbound transfer request is already expired on the latest verified Ethereum block.
		TransferOutExpired,
		/// The provided transfer collateral row is invalid for this transfer asset.
		InvalidTransferCollateral,
		/// The provided transfer collateral row did not advance the signer's local reservation.
		InvalidTransferCollateralUpdate,
		/// The transfer collateral signature did not match the authority signing key.
		InvalidTransferCollateralSignature,
		/// The authority does not have enough remaining gateway collateral for this transfer row.
		InsufficientMintingAuthorityCollateral,
		/// The collateral increment is below the configured minimum and does not complete the
		/// transfer.
		TransferCollateralIncrementTooSmall,
		/// The destination chain already tracks the maximum number of non-terminal transfer-out
		/// requests.
		TooManyPendingTransferOuts,
		/// The account already has a council signer rotation pending for this destination chain.
		CouncilSignerRotationPending,
		/// The canonical target is unavailable or cannot fit the gateway's signed 18-decimal
		/// inflation value when creating a council snapshot.
		InvalidInflationPercentSinceLaunch,
	}

	#[pallet::call]
	impl<T: Config> Pallet<T> {
		#[pallet::call_index(0)]
		#[pallet::weight(T::WeightInfo::set_chain_config())]
		pub fn set_chain_config(
			origin: OriginFor<T>,
			source_chain: SourceChain,
			config: ChainConfig,
		) -> DispatchResult {
			ensure_root(origin)?;
			match config {
				ChainConfig::Evm { chain_id, gateway, argon_token, argonot_token } => {
					ensure!(
						chain_id != 0 &&
							gateway != H160::zero() &&
							argon_token != H160::zero() &&
							argonot_token != H160::zero(),
						Error::<T>::InvalidChainConfig,
					);

					if let Some(previous_config) = ChainConfigBySourceChain::<T>::get(source_chain)
					{
						match previous_config {
							ChainConfig::Evm {
								chain_id: prev_chain_id,
								gateway: previous_gateway,
								argon_token: prev_argon_token,
								argonot_token: prev_argonot_token,
							} => {
								ensure!(
									chain_id == prev_chain_id &&
										argon_token == prev_argon_token &&
										argonot_token == prev_argonot_token,
									Error::<T>::InvalidChainConfig,
								);
								if gateway != previous_gateway {
									GatewayStateBySourceChain::<T>::mutate_exists(
										source_chain,
										|state| {
											if let Some(state) = state {
												state.last_synced_source_block_time = None;
											}
										},
									);
								}
							},
						}
					}
				},
			};

			Self::ensure_burn_account_unreapable(&Self::burn_account(source_chain));
			ChainConfigBySourceChain::<T>::insert(source_chain, config);
			Ok(())
		}

		#[pallet::call_index(1)]
		#[pallet::weight(T::WeightInfo::force_set_global_issuance_council())]
		pub fn force_set_global_issuance_council(
			origin: OriginFor<T>,
			destination_chain: SourceChain,
			#[pallet::compact] after_nonce: CouncilApprovalQueueNonce,
			member_account_ids: BoundedVec<T::AccountId, T::MaxCouncilMembers>,
		) -> DispatchResult {
			ensure_root(origin)?;
			ensure!(!member_account_ids.is_empty(), Error::<T>::InvalidGlobalIssuanceCouncil);
			let last_synced_nonce = GatewayStateBySourceChain::<T>::get(destination_chain)
				.map_or(0, |state| state.argon_approvals_nonce);
			ensure!(after_nonce >= last_synced_nonce, Error::<T>::InvalidForceSetAfterNonce);

			let council = Self::build_global_issuance_council(
				destination_chain,
				CouncilMemberSource::VaultAccounts(member_account_ids),
			)?;
			let epoch_microgons_per_argonot = council.epoch_microgons_per_argonot;
			let council_hash = Self::hash_global_issuance_council(&council);
			let previous_council =
				ActiveGlobalIssuanceCouncilByDestinationChain::<T>::get(destination_chain)
					.and_then(GlobalIssuanceCouncilByHash::<T>::get);

			Self::activate_global_issuance_council_signers(destination_chain, &council);

			let previous_council_for_cursor_reset =
				if after_nonce == last_synced_nonce { previous_council.as_ref() } else { None };
			Self::reset_council_approval_cursor(
				destination_chain,
				after_nonce,
				previous_council_for_cursor_reset,
				&council,
			)?;
			GlobalIssuanceCouncilByHash::<T>::insert(council_hash, council);
			let prunable_council_hash =
				ActiveGlobalIssuanceCouncilByDestinationChain::<T>::get(destination_chain);
			ActiveGlobalIssuanceCouncilByDestinationChain::<T>::insert(
				destination_chain,
				council_hash,
			);
			if CurrentTransferOutMicrogonsPerArgonotByDestinationChain::<T>::get(destination_chain)
				.filter(|rate| *rate != T::Balance::default())
				.is_none()
			{
				// Force-sets repair council membership. Only proved gateway rotations advance the
				// live transfer-out floor once one has already been established.
				CurrentTransferOutMicrogonsPerArgonotByDestinationChain::<T>::insert(
					destination_chain,
					epoch_microgons_per_argonot,
				);
			}
			Self::rebase_unresolved_queue_entries(destination_chain, after_nonce, council_hash)?;
			Self::refresh_destination_chain_queue_tracking(destination_chain)?;
			NextCouncilRotationFrameByDestinationChain::<T>::insert(
				destination_chain,
				T::CurrentFrameId::get().saturating_add(T::CouncilRotationFrames::get()),
			);
			if let Some(prunable_council_hash) = prunable_council_hash {
				Self::prune_global_issuance_council_if_unreferenced(
					destination_chain,
					prunable_council_hash,
				);
			}
			Self::deposit_event(Event::GlobalIssuanceCouncilForced {
				destination_chain,
				council_hash,
			});
			Ok(())
		}

		#[pallet::call_index(2)]
		#[pallet::weight(T::WeightInfo::pause_gateway())]
		pub fn pause_gateway(
			origin: OriginFor<T>,
			source_chain: SourceChain,
		) -> DispatchResultWithPostInfo {
			ensure_root(origin)?;

			let last_good_gateway_activity_nonce =
				GatewayStateBySourceChain::<T>::get(source_chain)
					.map_or(0, |state| state.gateway_activity_nonce);
			Self::pause_source_chain(
				source_chain,
				last_good_gateway_activity_nonce,
				last_good_gateway_activity_nonce.saturating_add(1),
				GatewaySyncPauseReason::Manual,
			);

			Ok(Pays::No.into())
		}

		#[pallet::call_index(3)]
		#[pallet::weight(T::WeightInfo::unpause_gateway())]
		pub fn unpause_gateway(origin: OriginFor<T>, source_chain: SourceChain) -> DispatchResult {
			ensure_root(origin)?;

			if GatewaySyncPauseBySourceChain::<T>::take(source_chain).is_some() {
				Self::deposit_event(Event::GatewayUnpaused { source_chain });
			}

			Ok(())
		}

		#[pallet::call_index(4)]
		#[pallet::weight(T::DbWeight::get().writes(1))]
		pub fn set_minimum_minting_authority_value(
			origin: OriginFor<T>,
			destination_chain: SourceChain,
			#[pallet::compact] minimum_value: T::Balance,
		) -> DispatchResult {
			ensure_root(origin)?;
			MinimumMintingAuthorityValueByDestinationChain::<T>::insert(
				destination_chain,
				minimum_value,
			);
			Self::deposit_event(Event::MinimumMintingAuthorityValueSet {
				destination_chain,
				minimum_value,
			});
			Ok(())
		}

		#[pallet::call_index(5)]
		#[pallet::weight(T::DbWeight::get().writes(1))]
		pub fn set_minting_authority_activation_repayment_pricing(
			origin: OriginFor<T>,
			destination_chain: SourceChain,
			pricing: MintingAuthorityActivationRepaymentPricing<T>,
		) -> DispatchResult {
			ensure_root(origin)?;
			ensure!(
				pricing.activation_gas_cost > 0 &&
					pricing.signature_gas_cost > 0 &&
					pricing.estimated_wei_per_gas > 0 &&
					pricing.estimated_microgons_per_eth > T::Balance::default(),
				Error::<T>::InvalidMintingAuthorityActivationRepaymentPricing,
			);
			ensure!(
				ChainConfigBySourceChain::<T>::contains_key(destination_chain),
				Error::<T>::UnsupportedSource,
			);
			MintingAuthorityActivationRepaymentPricingByDestinationChain::<T>::insert(
				destination_chain,
				pricing,
			);
			Self::deposit_event(Event::MintingAuthorityActivationRepaymentPricingSet {
				destination_chain,
			});
			Ok(())
		}

		#[pallet::call_index(6)]
		#[pallet::weight(T::WeightInfo::register_council_signer())]
		pub fn register_council_signer(
			origin: OriginFor<T>,
			destination_chain: SourceChain,
			signing_key: H160,
			signature: KeccakSignature,
		) -> DispatchResult {
			let account_id = ensure_signed(origin)?;
			T::VaultProvider::get_vault_id(&account_id).ok_or(Error::<T>::UnknownOwnerVault)?;

			ensure!(
				Self::recover_evm_personal_signer(
					&Self::council_signer_registration_message(destination_chain, &account_id),
					&signature,
				) == Some(signing_key),
				Error::<T>::InvalidCouncilSignerProof,
			);
			if CouncilSignerByDestinationChainAndAccountId::<T>::contains_key(
				destination_chain,
				&account_id,
			) {
				ensure!(
					!PendingCouncilSignerByDestinationChainAndAccountId::<T>::contains_key(
						destination_chain,
						&account_id,
					),
					Error::<T>::CouncilSignerRotationPending,
				);
				if let Some(active_council_hash) =
					ActiveGlobalIssuanceCouncilByDestinationChain::<T>::get(destination_chain)
				{
					let active_council = GlobalIssuanceCouncilByHash::<T>::get(active_council_hash)
						.ok_or(Error::<T>::GlobalIssuanceCouncilNotFound)?;
					if active_council.members.values().any(|member| member.account_id == account_id)
					{
						for member in active_council.members.values() {
							if member.account_id == account_id {
								continue;
							}
							let effective_signer =
								PendingCouncilSignerByDestinationChainAndAccountId::<T>::get(
									destination_chain,
									&member.account_id,
								)
								.unwrap_or(member.signer);
							ensure!(
								signing_key != effective_signer,
								Error::<T>::DuplicateGlobalIssuanceCouncilSigner,
							);
						}
					}
				}
				PendingCouncilSignerByDestinationChainAndAccountId::<T>::insert(
					destination_chain,
					&account_id,
					signing_key,
				);
				Self::deposit_event(Event::CouncilSignerRotationQueued {
					destination_chain,
					account_id,
					signer: signing_key,
				});
			} else {
				CouncilSignerByDestinationChainAndAccountId::<T>::insert(
					destination_chain,
					&account_id,
					signing_key,
				);
				Self::deposit_event(Event::CouncilSignerRegistered {
					destination_chain,
					account_id,
					signer: signing_key,
				});
			}
			Ok(())
		}

		#[pallet::call_index(7)]
		#[pallet::weight(T::WeightInfo::approve_queue_entries(signatures.len().max(1) as u32))]
		pub fn approve_queue_entries(
			origin: OriginFor<T>,
			destination_chain: SourceChain,
			signatures: BoundedVec<KeccakSignature, T::MaxQueueApprovalsPerCall>,
		) -> DispatchResultWithPostInfo {
			let council_member_account_id = ensure_signed(origin)?;
			ensure!(!signatures.is_empty(), Error::<T>::NoCouncilApprovalSignaturesProvided,);
			Self::ensure_source_chain_not_paused(destination_chain)?;
			let mut approval_queue_nonce = Self::next_council_approval_queue_nonce_for_account(
				destination_chain,
				&council_member_account_id,
			)
			.ok_or(Error::<T>::GlobalIssuanceCouncilMemberNotFound)?;

			for signature in signatures {
				let mut approval_became_ready = false;
				let mut approved_target = None;

				CouncilApprovalQueueByDestinationChainAndNonce::<T>::try_mutate(
					destination_chain,
					approval_queue_nonce,
					|entry| -> DispatchResult {
						let entry =
							entry.as_mut().ok_or(Error::<T>::CouncilApprovalQueueEntryNotFound)?;
						let approving_council =
							GlobalIssuanceCouncilByHash::<T>::get(entry.approving_council_hash)
								.ok_or(Error::<T>::GlobalIssuanceCouncilNotFound)?;
						let council_member = approving_council
							.members
							.values()
							.find(|member| member.account_id == council_member_account_id)
							.cloned()
							.ok_or(Error::<T>::GlobalIssuanceCouncilMemberNotFound)?;
						approved_target = Some(entry.target);

						let recovered_signer =
							Self::recover_evm_message_signer(entry.approval_hash, &signature)
								.ok_or(Error::<T>::InvalidCouncilApprovalSignature)?;
						ensure!(
							recovered_signer == council_member.signer,
							Error::<T>::InvalidCouncilApprovalSignature,
						);

						ensure!(
							!entry.signatures.contains_key(&council_member.signer),
							Error::<T>::CouncilApprovalAlreadyRecorded,
						);

						let was_ready =
							Self::global_issuance_council_has_quorum(&approving_council, entry);
						let _ = entry
							.signatures
							.try_insert(council_member.signer, signature)
							.map_err(|_| Error::<T>::InvalidGlobalIssuanceCouncil)?;
						entry.approved_total_weight =
							entry.approved_total_weight.saturating_add(council_member.weight);
						approval_became_ready = !was_ready &&
							Self::global_issuance_council_has_quorum(&approving_council, entry);
						Ok(())
					},
				)?;
				CouncilApprovalCursorByDestinationChainAndAccountId::<T>::insert(
					destination_chain,
					&council_member_account_id,
					approval_queue_nonce,
				);

				let approved_target =
					approved_target.ok_or(Error::<T>::CouncilApprovalQueueEntryNotFound)?;
				Self::deposit_event(Event::QueueEntryApprovalRecorded {
					destination_chain,
					target: approved_target,
					approval_queue_nonce,
				});
				if approval_became_ready {
					Self::deposit_event(Event::QueueEntryApprovalReady {
						destination_chain,
						target: approved_target,
						approval_queue_nonce,
					});
				}
				approval_queue_nonce = approval_queue_nonce.saturating_add(1);
			}
			Ok(Pays::No.into())
		}

		#[pallet::call_index(8)]
		#[pallet::weight(weights::gateway_receipt_proof_weight::<T>(*source_chain, proof_batch))]
		pub fn prove_gateway_activity(
			origin: OriginFor<T>,
			source_chain: SourceChain,
			#[pallet::compact] previous_gateway_activity_nonce: GatewayActivityNonce,
			proof_batch: GatewayActivityReceiptProofBatch<T>,
		) -> DispatchResultWithPostInfo {
			let _ = ensure_signed(origin)?;
			let current_gateway_state =
				Self::ensure_gateway_sync_ready(source_chain, previous_gateway_activity_nonce)?;
			ensure!(!proof_batch.blocks.is_empty(), Error::<T>::NoGatewayProofBlocksProvided);
			ensure!(
				proof_batch.blocks.iter().all(|block| !block.receipt_logs.is_empty()),
				Error::<T>::NoGatewayActivitiesProvided,
			);
			T::EthereumVerifier::verify_receipt_logs(&proof_batch)
				.map_err(|_| Error::<T>::InvalidProof)?;
			let chain_config = ChainConfigBySourceChain::<T>::get(source_chain)
				.ok_or(Error::<T>::UnsupportedSource)?;
			let declared_weight =
				weights::gateway_receipt_proof_weight::<T>(source_chain, &proof_batch);
			let blocks = proof_batch.blocks.into_iter().map(|block| GatewayActivityBlock {
				block_number: block.target_block_number,
				activities: block
					.receipt_logs
					.into_iter()
					.map(|log| Self::decode_evm_gateway_activity(&chain_config, &log.event_log))
					.collect(),
			});
			Self::apply_gateway_activity_blocks(
				source_chain,
				current_gateway_state,
				blocks,
				None,
				declared_weight,
			)
		}

		/// Register a gateway signer. Optional ARGON lot IDs select the operator's preferred
		/// backing; otherwise Treasury chooses it. All authorities share the operator's lot limit.
		#[pallet::call_index(9)]
		#[pallet::weight(T::WeightInfo::register_minting_authority())]
		pub fn register_minting_authority(
			origin: OriginFor<T>,
			destination_chain: SourceChain,
			destination_signing_key: H160,
			signature: KeccakSignature,
			#[pallet::compact] microgon_collateral: T::Balance,
			#[pallet::compact] micronot_collateral: T::Balance,
			bond_lot_ids: Option<BondCollateralIds<T>>,
		) -> DispatchResult {
			let vault_operator_account_id = ensure_signed(origin)?;
			Self::do_register_minting_authority(
				vault_operator_account_id,
				destination_chain,
				destination_signing_key,
				signature,
				microgon_collateral,
				micronot_collateral,
				bond_lot_ids.as_ref().map(|ids| ids.as_slice()),
			)
		}

		#[pallet::call_index(10)]
		#[pallet::weight(T::WeightInfo::deactivate_minting_authority())]
		pub fn deactivate_minting_authority(
			origin: OriginFor<T>,
			destination_signing_key: H160,
		) -> DispatchResultWithPostInfo {
			let account_id = ensure_signed(origin)?;
			Self::do_deactivate_minting_authority(account_id, destination_signing_key)
		}

		#[pallet::call_index(11)]
		#[pallet::weight(T::WeightInfo::transfer_out())]
		pub fn transfer_out(
			origin: OriginFor<T>,
			destination_chain: SourceChain,
			asset: AssetKind,
			destination_account: H160,
			#[pallet::compact] amount: T::Balance,
		) -> DispatchResult {
			let account_id = ensure_signed(origin)?;
			Self::ensure_source_chain_not_paused(destination_chain)?;
			Self::do_transfer_out(account_id, destination_chain, asset, destination_account, amount)
		}

		#[pallet::call_index(12)]
		#[pallet::weight(T::WeightInfo::collateralize_transfer())]
		pub fn collateralize_transfer(
			origin: OriginFor<T>,
			transfer_id: H256,
			signature: KeccakSignature,
			#[pallet::compact] microgon_collateral: T::Balance,
			#[pallet::compact] micronot_collateral: T::Balance,
		) -> DispatchResultWithPostInfo {
			let account_id = ensure_signed(origin)?;
			Self::do_collateralize_transfer(
				account_id,
				transfer_id,
				signature,
				microgon_collateral,
				micronot_collateral,
			)?;
			Ok(Pays::No.into())
		}

		/// Authenticate a complete gateway locator and settle its unconsumed activities.
		/// Including the gateway's current nonce also records the proven block time once all
		/// activity through that nonce has been applied.
		#[pallet::call_index(13)]
		#[pallet::weight(weights::gateway_storage_proof_weight::<T>(*source_chain, proof))]
		pub fn prove_gateway_activity_storage(
			origin: OriginFor<T>,
			source_chain: SourceChain,
			#[pallet::compact] previous_gateway_activity_nonce: GatewayActivityNonce,
			proof: GatewayActivityStorageProof<T::MaxActivitiesPerGatewayProof>,
		) -> DispatchResultWithPostInfo {
			let _ = ensure_signed(origin)?;
			ensure!(!proof.activity_logs.is_empty(), Error::<T>::NoGatewayActivitiesProvided);
			let current_gateway_state =
				Self::ensure_gateway_sync_ready(source_chain, previous_gateway_activity_nonce)?;
			let chain_config = ChainConfigBySourceChain::<T>::get(source_chain)
				.ok_or(Error::<T>::InvalidChainConfig)?;
			let ChainConfig::Evm { gateway, .. } = &chain_config;
			let block_time =
				T::EthereumVerifier::verify_account_storage_proof(*gateway, &proof.storage_proof)
					.map_err(|_| Error::<T>::InvalidProof)?
					.timestamp_millis;
			let proven_nonce = if let Some(slot) = proof.storage_proof.slots.get(2) {
				ensure!(
					slot.slot == H256::from(GATEWAY_ACTIVITY_NONCE_SLOT.0),
					Error::<T>::InvalidProof
				);
				let start = 32 - GATEWAY_ACTIVITY_NONCE_OFFSET - 8;
				Some(u64::from_be_bytes(
					slot.value.0[start..start + 8]
						.try_into()
						.map_err(|_| Error::<T>::InvalidProof)?,
				))
			} else {
				None
			};

			let declared_weight = weights::gateway_storage_proof_weight::<T>(source_chain, &proof);
			let block = Self::validate_gateway_activity_locator(
				&chain_config,
				previous_gateway_activity_nonce,
				&proof,
			)?;
			Self::apply_gateway_activity_blocks(
				source_chain,
				current_gateway_state,
				[block],
				proven_nonce.map(|nonce| (nonce, block_time)),
				declared_weight,
			)
		}
	}

	impl<T: Config> Pallet<T> {
		fn apply_gateway_activity_blocks(
			source_chain: SourceChain,
			previous_gateway_state: GatewayState<T::Balance>,
			blocks: impl IntoIterator<Item = GatewayActivityBlock<T>>,
			proven_head: Option<(GatewayActivityNonce, Moment)>,
			declared_weight: Weight,
		) -> DispatchResultWithPostInfo {
			let mut expected_nonce = previous_gateway_state.gateway_activity_nonce;
			let mut latest_gateway_state = None;
			let mut cleanup_operations = 0u32;
			for block in blocks {
				let outcome =
					Self::apply_gateway_activity_block(source_chain, expected_nonce, block)?;
				cleanup_operations =
					cleanup_operations.saturating_add(outcome.transfer_cleanup_operations);
				if let Some(state) = outcome.latest_gateway_state {
					expected_nonce = state.gateway_activity_nonce;
					latest_gateway_state = Some(state);
				}
				if let Some(pause) = outcome.pause {
					Self::pause_source_chain(
						source_chain,
						pause.last_good_gateway_activity_nonce,
						pause.failed_gateway_activity_nonce,
						pause.reason,
					);
					break;
				}
			}

			let Some(mut gateway_state) = latest_gateway_state else {
				return Ok(Pays::No.into());
			};
			let paused = GatewaySyncPauseBySourceChain::<T>::contains_key(source_chain);
			gateway_state.last_synced_source_block_time =
				previous_gateway_state.last_synced_source_block_time;
			if let Some((nonce, block_time)) = proven_head &&
				nonce == gateway_state.gateway_activity_nonce &&
				!paused
			{
				gateway_state.last_synced_source_block_time = Some(
					gateway_state.last_synced_source_block_time.unwrap_or_default().max(block_time),
				);
			}

			if gateway_state.argon_approvals_nonce > previous_gateway_state.argon_approvals_nonce {
				let last_local_queue_nonce =
					NextCouncilApprovalQueueNonceByDestinationChain::<T>::get(source_chain);
				let previous_retained_queue_nonce =
					previous_gateway_state.argon_approvals_nonce.min(last_local_queue_nonce);
				let retained_queue_nonce =
					gateway_state.argon_approvals_nonce.min(last_local_queue_nonce);
				for queue_nonce in previous_retained_queue_nonce.max(1)..retained_queue_nonce {
					CouncilApprovalQueueByDestinationChainAndNonce::<T>::remove(
						source_chain,
						queue_nonce,
					);
				}
			}

			GatewayStateBySourceChain::<T>::insert(source_chain, gateway_state.clone());
			if gateway_state.gateway_activity_nonce != previous_gateway_state.gateway_activity_nonce
			{
				let approval_slots = Self::refresh_destination_chain_queue_tracking(source_chain)?;
				cleanup_operations = cleanup_operations.saturating_add(approval_slots);
			}
			Self::deposit_event(Event::GatewayStateAdvanced { source_chain, gateway_state });
			if paused {
				// Rolled-back work still consumed resources, so a pause retains the full allowance.
				return Ok(Pays::No.into())
			}

			let reserved_cleanup = weights::pending_transfer_cleanup::<T>(
				T::MaxPendingTransferOutsPerDestinationChain::get(),
			);
			let used_cleanup = weights::pending_transfer_cleanup::<T>(cleanup_operations);
			let unused_cleanup = reserved_cleanup.saturating_sub(used_cleanup);
			Ok((Some(declared_weight.saturating_sub(unused_cleanup)), Pays::No).into())
		}

		fn ensure_gateway_sync_ready(
			source_chain: SourceChain,
			previous_gateway_activity_nonce: GatewayActivityNonce,
		) -> Result<GatewayState<T::Balance>, DispatchError> {
			Self::ensure_source_chain_not_paused(source_chain)?;
			let state = GatewayStateBySourceChain::<T>::get(source_chain).unwrap_or_default();
			ensure!(
				previous_gateway_activity_nonce == state.gateway_activity_nonce,
				Error::<T>::UnexpectedPreviousGatewayActivityNonce,
			);
			Ok(state)
		}

		pub fn burn_account(source_chain: SourceChain) -> T::AccountId {
			match source_chain {
				SourceChain::Ethereum => T::EthereumBurnAccount::get(),
			}
		}

		pub(crate) fn pending_transfer_out_circulation(
			source_chain: SourceChain,
		) -> SourceChainCirculation<T> {
			PendingTransferOutCirculationByDestinationChain::<T>::get(source_chain)
		}

		pub(crate) fn ensure_source_chain_not_paused(source_chain: SourceChain) -> DispatchResult {
			ensure!(
				!GatewaySyncPauseBySourceChain::<T>::contains_key(source_chain),
				Error::<T>::GatewaySyncPaused,
			);
			Ok(())
		}

		pub(crate) fn pause_source_chain(
			source_chain: SourceChain,
			last_good_gateway_activity_nonce: GatewayActivityNonce,
			failed_gateway_activity_nonce: GatewayActivityNonce,
			reason: GatewaySyncPauseReason,
		) {
			let pause = GatewaySyncPause {
				last_good_gateway_activity_nonce,
				failed_gateway_activity_nonce,
				reason,
			};
			GatewaySyncPauseBySourceChain::<T>::insert(source_chain, pause);
			Self::deposit_event(Event::GatewaySyncPaused { source_chain, pause });
		}

		pub(crate) fn mint_to<C: Mutate<T::AccountId, Balance = T::Balance> + 'static>(
			source_chain: SourceChain,
			amount: T::Balance,
			to: &T::AccountId,
		) -> DispatchResult {
			let burn_account = Self::burn_account(source_chain);
			if amount == 0u128.into() {
				return Ok(());
			}
			ensure!(
				C::reducible_balance(&burn_account, Preservation::Expendable, Fortitude::Force,) >=
					amount,
				Error::<T>::InsufficientLiquidity,
			);

			let _ = C::burn_from(
				&burn_account,
				amount,
				Preservation::Expendable,
				Precision::Exact,
				Fortitude::Force,
			)?;
			C::mint_into(to, amount)?;
			Ok(())
		}

		fn ensure_burn_account_unreapable(account_id: &T::AccountId) {
			let providers = frame_system::Pallet::<T>::providers(account_id);
			for _ in providers..2 {
				frame_system::Pallet::<T>::inc_providers(account_id);
			}
		}

		pub(crate) fn record_transfer_in(
			account_id: &T::AccountId,
			asset: AssetKind,
			amount: T::Balance,
		) {
			if amount == T::Balance::default() {
				return;
			}

			TransferTotalsByAccount::<T>::mutate(account_id, |totals| match asset {
				AssetKind::Argon => {
					totals.microgons_in.saturating_accrue(amount);
					totals.argon_transfers_in_count.saturating_accrue(1);
				},
				AssetKind::Argonot => {
					totals.micronots_in.saturating_accrue(amount);
					totals.argonot_transfers_in_count.saturating_accrue(1);
				},
			});
		}

		pub(crate) fn record_transfer_out(
			account_id: &T::AccountId,
			asset: AssetKind,
			amount: T::Balance,
		) {
			if amount == T::Balance::default() {
				return;
			}

			TransferTotalsByAccount::<T>::mutate(account_id, |totals| match asset {
				AssetKind::Argon => {
					totals.microgons_out.saturating_accrue(amount);
					totals.argon_transfers_out_count.saturating_accrue(1);
				},
				AssetKind::Argonot => {
					totals.micronots_out.saturating_accrue(amount);
					totals.argonot_transfers_out_count.saturating_accrue(1);
				},
			});
		}
	}

	impl<T: Config> CrosschainGatewayProvider<T::Balance> for Pallet<T> {
		type Weights = weights::ProviderWeightAdapter<T>;

		fn last_state_by_chain(source_chain: SourceChain) -> Option<GatewayState<T::Balance>> {
			GatewayStateBySourceChain::<T>::get(source_chain)
		}
	}

	impl<T: Config> AccountCommitmentsProvider<T::AccountId, T::RuntimeCall> for Pallet<T>
	where
		T::RuntimeCall: IsSubType<Call<T>>,
	{
		type Weights = weights::ProviderWeightAdapter<T>;

		fn get_call_transfer(call: &T::RuntimeCall) -> Option<AccountCommitmentTransfer> {
			let Call::transfer_out { asset, amount, .. } = call.is_sub_type()? else { return None };
			Some(AccountCommitmentTransfer {
				asset: *asset,
				amount: (*amount).into(),
				fee: Self::transfer_out_tip(*amount).into(),
			})
		}

		fn exempt_wallet_balances(
			accounts: &[T::AccountId],
		) -> Result<AccountCommitmentBalances, DispatchError> {
			let reason = HoldReason::TransferOutMintingAuthorityTip.into();
			let mut funds = AccountCommitmentBalances::default();
			for account in accounts {
				funds.microgons.ensure_add_assign(
					T::NativeCurrency::balance_on_hold(&reason, account).into(),
				)?;
				funds.micronots.ensure_add_assign(
					T::OwnershipCurrency::balance_on_hold(&reason, account).into(),
				)?;
			}
			Ok(funds)
		}
	}

	impl<T: Config> CrosschainTransferProvider<T::AccountId> for Pallet<T> {
		type Weights = weights::ProviderWeightAdapter<T>;
		type Balance = T::Balance;

		fn is_crosschain_activated() -> bool {
			ChainConfigBySourceChain::<T>::contains_key(SourceChain::Ethereum) &&
				!GatewaySyncPauseBySourceChain::<T>::contains_key(SourceChain::Ethereum)
		}

		fn account_transfer_totals(
			account_id: &T::AccountId,
		) -> AccountTransferTotals<Self::Balance> {
			TransferTotalsByAccount::<T>::get(account_id)
		}

		fn pending_transfer_out_ids() -> impl Iterator<Item = H256> {
			TransferOutById::<T>::iter_keys()
		}

		fn pending_transfer_out(
			id: H256,
		) -> Option<(T::AccountId, AssetKind, Self::Balance, Self::Balance)> {
			let transfer = TransferOutById::<T>::get(id)?;
			Some((
				transfer.argon_account_id,
				transfer.asset,
				transfer.amount,
				transfer.minting_authority_tip,
			))
		}
	}

	impl<T: Config> OnNewSlot<T::AccountId> for Pallet<T> {
		type Key = BlockSealAuthorityId;

		fn on_frame_start(frame_id: FrameId) {
			if let Err(error) =
				Self::schedule_global_issuance_council_rotation(SourceChain::Ethereum, frame_id)
			{
				log::error!("Failed to schedule Global Issuance Council rotation: {error:?}");
			}
		}

		fn on_frame_start_weight(_frame_id: FrameId) -> Weight {
			weights::scheduled_council_rotation_with_price_provider::<T>()
		}
	}

	type RuntimeCallOf<T> = <T as frame_system::Config>::RuntimeCall;

	impl<T: Config> CallTxPoolKeyProvider<RuntimeCallOf<T>, T::AccountId> for Pallet<T>
	where
		RuntimeCallOf<T>: IsSubType<Call<T>>,
	{
		type Weights = crate::weights::ProviderWeightAdapter<T>;

		fn key_for(call: &RuntimeCallOf<T>, _signer: Option<&T::AccountId>) -> Option<Vec<u8>> {
			let call = <RuntimeCallOf<T> as IsSubType<Call<T>>>::is_sub_type(call)?;

			match call {
				Call::prove_gateway_activity {
					source_chain,
					previous_gateway_activity_nonce,
					proof_batch,
				} => Some(
					(
						b"crosschain_transfer:prove".as_slice(),
						source_chain,
						previous_gateway_activity_nonce,
						proof_batch.using_encoded(blake2_256),
					)
						.using_encoded(blake2_256)
						.to_vec(),
				),
				Call::prove_gateway_activity_storage {
					source_chain,
					previous_gateway_activity_nonce,
					proof,
				} => Some(
					(
						b"crosschain_transfer:prove-storage".as_slice(),
						source_chain,
						previous_gateway_activity_nonce,
						proof.using_encoded(blake2_256),
					)
						.using_encoded(blake2_256)
						.to_vec(),
				),
				_ => None,
			}
		}
	}

	impl<T: Config> CallTxValidityProvider<RuntimeCallOf<T>, T::AccountId> for Pallet<T>
	where
		RuntimeCallOf<T>: IsSubType<Call<T>>,
	{
		type Weights = crate::weights::ProviderWeightAdapter<T>;

		fn validate(
			call: &RuntimeCallOf<T>,
			_signer: Option<&T::AccountId>,
		) -> Result<(), TransactionValidityError> {
			let Some(call) = <RuntimeCallOf<T> as IsSubType<Call<T>>>::is_sub_type(call) else {
				return Ok(());
			};

			if let Call::prove_gateway_activity {
				source_chain,
				previous_gateway_activity_nonce,
				..
			} |
			Call::prove_gateway_activity_storage {
				source_chain,
				previous_gateway_activity_nonce,
				..
			} = call
			{
				if GatewaySyncPauseBySourceChain::<T>::contains_key(source_chain) {
					return Err(TransactionValidityError::Invalid(InvalidTransaction::Stale));
				}

				let current_nonce = GatewayStateBySourceChain::<T>::get(source_chain)
					.map(|state| state.gateway_activity_nonce)
					.unwrap_or_default();

				if previous_gateway_activity_nonce < &current_nonce {
					return Err(TransactionValidityError::Invalid(InvalidTransaction::Stale));
				}
			}

			Ok(())
		}
	}

	impl<T: Config> CollectBlockerProvider<T::AccountId> for Pallet<T> {
		type Weights = super::weights::ProviderWeightAdapter<T>;

		fn has_overdue_collect_blocker(account_id: &T::AccountId) -> bool {
			let Some(next_due_nonce) = Self::next_council_approval_queue_nonce_for_account(
				SourceChain::Ethereum,
				account_id,
			) else {
				return false;
			};
			let Some(entry) = CouncilApprovalQueueByDestinationChainAndNonce::<T>::get(
				SourceChain::Ethereum,
				next_due_nonce,
			) else {
				return false;
			};

			entry.due_frame_id <= T::CurrentFrameId::get()
		}
	}
}

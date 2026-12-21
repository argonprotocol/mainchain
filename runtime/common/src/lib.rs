#![cfg_attr(not(feature = "std"), no_std)]
// `construct_runtime!` does a lot of recursion and requires us to increase the limit to 256.
#![recursion_limit = "256"]
extern crate alloc;

pub use argon_call_access;

pub mod apis;
#[cfg(feature = "runtime-benchmarks")]
pub mod benchmarking;
mod call_access;
pub mod call_authorization;
mod call_filters;
pub mod config;
mod deal_with_fees;
mod fee_control;
#[cfg(feature = "try-runtime")]
pub mod try_state;

pub mod prelude {
	pub use crate::{
		argon_call_access::{CallStructure, CallTraversal, InspectionError},
		config::*,
	};
	pub use alloc::{borrow::Cow, boxed::Box, collections::BTreeMap, vec, vec::Vec};
	pub use argon_primitives::{
		account_security::ApprovalSignature,
		apis::*,
		bitcoin::*,
		block_seal::*,
		digests::*,
		notary::*,
		note::*,
		notebook::*,
		prelude::*,
		providers::{OnNewSlot, *},
		tick::Ticker,
		Balance, BlockHash, BlockVotingKey, HashOutput, Nonce, Signature, VotingKey,
	};

	pub use frame_support::{
		construct_runtime, derive_impl,
		dispatch::*,
		genesis_builder_helper::{build_state, get_preset},
		pallet_prelude::*,
		parameter_types,
		traits::{
			fungible,
			fungible::{
				hold::{Inspect, Mutate},
				Balanced, Dust, Inspect as InspectT, Mutate as MutateT, Unbalanced,
			},
			fungibles,
			fungibles::{metadata, roles},
			tokens::{
				DepositConsequence, Fortitude, Precision, Preservation, Provenance,
				WithdrawConsequence,
			},
			ConstBool, ConstU128, ConstU16, ConstU32, ConstU64, ConstU8, Contains, Currency,
			Everything, Imbalance, InsideBoth, InstanceFilter, KeyOwnerProofSystem, OnUnbalanced,
			Randomness, SortedMembers, StorageInfo, StorageMapShim, TransformOrigin,
		},
		weights::{
			constants::{
				BlockExecutionWeight, ExtrinsicBaseWeight, RocksDbWeight,
				WEIGHT_REF_TIME_PER_SECOND,
			},
			IdentityFee, Weight, WeightToFee, WeightToFeeCoefficient, WeightToFeeCoefficients,
			WeightToFeePolynomial,
		},
		PalletId, StorageValue,
	};
	pub use frame_system::{limits::BlockWeights as BlockWeightsT, pallet_prelude::*, EnsureRoot};
	pub use pallet_account_security::{
		AccountCallFilter, AuthorizationContext, AuthorizationInspection, CallRequirement,
		Error as AccountSecurityError, WeightInfo as AccountSecurityWeightInfo,
	};
	pub use pallet_bitcoin_locks::BitcoinVerifier;
	pub use pallet_block_rewards::GrowthPath;
	pub use pallet_fee_control::WeightInfo as FeeControlWeightInfo;
	pub use pallet_notebook::NotebookVerifyError;
	pub use pallet_tx_pause::RuntimeCallNameOf;

	pub use sp_api::{decl_runtime_apis, impl_runtime_apis};
	pub use sp_arithmetic::{FixedU128, Perbill, Percent};
	pub use sp_consensus_grandpa::{AuthorityId as GrandpaId, AuthorityList, AuthorityWeight};
	pub use sp_core::{Get, OpaqueMetadata, H256, U256};
	pub use sp_runtime::{
		generic, impl_tx_ext_default,
		traits::{
			BlakeTwo256, Block as BlockT, DispatchInfoOf, DispatchOriginOf, Dispatchable,
			Header as HeaderT, NumberFor, PostDispatchInfoOf, Saturating, TransactionExtension,
			UniqueSaturatedInto,
		},
		ApplyExtrinsicResult, Digest, DigestItem, KeyTypeId, MultiAddress,
	};
	pub use sp_version::RuntimeVersion;
}

#[macro_export]
#[cfg(feature = "runtime-benchmarks")]
macro_rules! use_unless_benchmark {
	($prod:ty, $bench:ty) => {
		$bench
	};
}

#[macro_export]
#[cfg(not(feature = "runtime-benchmarks"))]
macro_rules! use_unless_benchmark {
	($prod:ty, $bench:ty) => {
		$prod
	};
}

#[macro_export]
macro_rules! inject_runtime_vars {
	() => {
		use frame_metadata_hash_extension::CheckMetadataHash;
		use frame_support::traits::InstanceFilter;
		use frame_system::{
			AuthorizeCall, Call as SystemCall, CheckGenesis, CheckMortality, CheckNonZeroSender, CheckNonce,
			CheckSpecVersion, CheckTxVersion, CheckWeight, WeightReclaim,
		};
		use pallet_account_commitments::{tx_extension::CheckAccountCommitments, transactional_call};
		use pallet_account_security::{ApprovalPayloadProvider, CheckAccountSecurity};
		use pallet_bitcoin_utxos::Call as BitcoinUtxosCall;
		use pallet_block_seal::Call as BlockSealCall;
		use pallet_fee_control::CheckFeeWrapper;
		use pallet_notebook::Call as NotebookCall;
		use pallet_timestamp::Call as TimestampCall;
		use pallet_transaction_payment::ChargeTransactionPayment;
		use sp_runtime::{
			traits::ValidateUnsigned,
			transaction_validity::{TransactionSource, TransactionValidity, TransactionValidityError},
		};

		// To learn more about runtime versioning, see:
		// https://docs.substrate.io/main-docs/build/upgrade#runtime-versioning
		#[sp_version::runtime_version]
		pub const VERSION: RuntimeVersion = RuntimeVersion {
			spec_name: Cow::Borrowed("argon"),
			impl_name: Cow::Borrowed("argon"),
			authoring_version: 1,
			// The version of the runtime specification. A full node will not attempt to use its
			// native   runtime in substitute for the on-chain Wasm runtime unless all of
			// `spec_name`,   `spec_version`, and `authoring_version` are the same between Wasm and
			// native. This value is set to 100 to notify Polkadot-JS App (https://polkadot.js.org/apps) to use
			//   the compatible custom types.
			spec_version: 165,
			impl_version: 10,
			apis: RUNTIME_API_VERSIONS,
			transaction_version: 8,
			system_version: 1,
		};
		parameter_types! {
			pub const Version: RuntimeVersion = VERSION;
		}

		/// The version information used to identify this runtime when compiled natively.
		#[cfg(feature = "std")]
		pub fn native_version() -> NativeVersion {
			NativeVersion { runtime_version: VERSION, can_author_with: Default::default() }
		}

		/// The address format for describing accounts.
		pub type Address = sp_runtime::MultiAddress<AccountId, ()>;
		/// Block header type as expected by this runtime.
		pub type Header = generic::Header<BlockNumber, BlockHash>;
		/// Block type as expected by this runtime.
		pub type Block = generic::Block<Header, UncheckedExtrinsic>;
		/// The `TransactionExtension` to the basic transaction logic.
		pub type NativeTxExtension = (
			AuthorizeCall<Runtime>,
			CheckNonZeroSender<Runtime>,
			CheckSpecVersion<Runtime>,
			CheckTxVersion<Runtime>,
			CheckGenesis<Runtime>,
			CheckMortality<Runtime>,
			CheckNonce<Runtime>,
			CheckWeight<Runtime>,
			CheckAccountSecurity<Runtime>,
			CheckFeeWrapper<Runtime, ChargeTransactionPayment<Runtime>>,
			CheckMetadataHash<Runtime>,
			WeightReclaim<Runtime>,
		);

		transactional_call!(TransactionalCall, RuntimeCall, AccountCommitments);
		pub type TxExtension = CheckAccountCommitments<RuntimeCall, NativeTxExtension>;

		pallet_account_commitments::forward_commitment_extension!(
			[Extension, Origin], RuntimeCall, TransactionalCall, |call| &call.0
		);

		// Utility requires a direct System-call conversion for its RuntimeCall type.
		impl From<SystemCall<Runtime>> for TransactionalCall {
			fn from(call: SystemCall<Runtime>) -> Self {
				RuntimeCall::from(call).into()
			}
		}

		// These four pallets implement ProvideInherent. FRAME constructs their block calls
		// directly from pallet calls, so they need conversions into the extrinsic call type.
		// Ordinary transactions enter through RuntimeCall and use its general conversion.
		impl From<TimestampCall<Runtime>> for TransactionalCall {
			fn from(call: TimestampCall<Runtime>) -> Self {
				RuntimeCall::from(call).into()
			}
		}

		impl From<BitcoinUtxosCall<Runtime>> for TransactionalCall {
			fn from(call: BitcoinUtxosCall<Runtime>) -> Self {
				RuntimeCall::from(call).into()
			}
		}

		impl From<BlockSealCall<Runtime>> for TransactionalCall {
			fn from(call: BlockSealCall<Runtime>) -> Self {
				RuntimeCall::from(call).into()
			}
		}

		impl From<NotebookCall<Runtime>> for TransactionalCall {
			fn from(call: NotebookCall<Runtime>) -> Self {
				RuntimeCall::from(call).into()
			}
		}

		impl InstanceFilter<TransactionalCall> for ProxyType {
			fn filter(&self, call: &TransactionalCall) -> bool {
				<Self as InstanceFilter<RuntimeCall>>::filter(self, &call.0)
			}

			fn is_superset(&self, other: &Self) -> bool {
				<Self as InstanceFilter<RuntimeCall>>::is_superset(self, other)
			}
		}

		pub struct TransactionalUnsignedValidator;
		impl ValidateUnsigned for TransactionalUnsignedValidator {
			type Call = TransactionalCall;
			fn validate_unsigned(
				source: TransactionSource,
				call: &Self::Call,
			) -> TransactionValidity {
				<Runtime as ValidateUnsigned>::validate_unsigned(source, &call.0)
			}

			fn pre_dispatch(
				call: &Self::Call,
			) -> Result<(), TransactionValidityError> {
				<Runtime as ValidateUnsigned>::pre_dispatch(&call.0)
			}
		}

		parameter_types! {
			/// Registered vault wallets, including operators with no existing commitment record.
			pub RegisteredOperatorVaults: Vec<AccountId> =
				pallet_operational_accounts::OperationalAccounts::<Runtime>::iter_values()
					.map(|operator| operator.vault_account)
					.collect();
		}

		/// Enroll operator groups and refund their unsigned outbound requests.
		type Migrations =
			(pallet_account_security::migrations::MigrateToV2<Runtime>,
			 pallet_account_commitments::migrations::MigrateToV2<Runtime, RegisteredOperatorVaults>,
			 pallet_crosschain_transfer::migrations::MigrateToV6<Runtime, RegisteredOperatorVaults, AccountSecurity>);

		/// Unchecked extrinsic type as expected by this runtime.
		pub type UncheckedExtrinsic =
			generic::UncheckedExtrinsic<Address, TransactionalCall, Signature, TxExtension>;
		/// The payload being signed in transactions.
		pub type SignedPayload = generic::SignedPayload<TransactionalCall, TxExtension>;

		/// Detached security proofs use the same native signing format as wallet transactions.
		/// Their replay bounds live in the call, not the submitter's nonce, era or fee fields.
		pub struct AccountSecuritySigningPayload;

		impl ApprovalPayloadProvider<RuntimeCall> for AccountSecuritySigningPayload {
			fn signing_payload(
				call: RuntimeCall,
				with_metadata_hash: bool,
			) -> Result<Vec<u8>, TransactionValidityError> {
				let extra: NativeTxExtension = (
					AuthorizeCall::<Runtime>::new(),
					CheckNonZeroSender::<Runtime>::new(),
					CheckSpecVersion::<Runtime>::new(),
					CheckTxVersion::<Runtime>::new(),
					CheckGenesis::<Runtime>::new(),
					CheckMortality::<Runtime>::from(generic::Era::Immortal),
					CheckNonce::<Runtime>::from(0),
					CheckWeight::<Runtime>::new(),
					CheckAccountSecurity::<Runtime>::new(),
					CheckFeeWrapper::from(ChargeTransactionPayment::<Runtime>::from(0)),
					CheckMetadataHash::<Runtime>::new(with_metadata_hash),
					WeightReclaim::<Runtime>::new(),
				);
				SignedPayload::new(TransactionalCall::from(call), extra.into())
					.map(|payload| payload.using_encoded(|bytes| bytes.to_vec()))
			}
		}
		/// Executive: handles dispatch to the various modules.
		pub type Executive = frame_executive::Executive<
			Runtime,
			Block,
			frame_system::ChainContext<Runtime>,
			TransactionalUnsignedValidator,
			AllPalletsWithSystem,
			Migrations,
		>;
		#[cfg(test)]
		use pallet_mining_slot::WeightInfo as _;

		#[cfg(test)]
		#[test]
		fn mining_batch_and_activation_fit_initialization_budget() {
			use argon_primitives::SlotEvents;
			use frame_support::traits::Hooks;
			use pallet_mining_slot::{
				Config as MiningSlotConfig, FrameRewardTicksRemaining, NextCohortSize, NextFrameId,
			};
			use sp_runtime::BuildStorage;

			type MiningWeights = <Runtime as MiningSlotConfig>::WeightInfo;
			type OperationalAccountWeights =
				<<Runtime as MiningSlotConfig>::OperationalAccountsHook as
					OperationalAccountsHook<AccountId, Balance>>::Weights;
			let bids = <<Runtime as MiningSlotConfig>::MaxBidsPerBlock as Get<u32>>::get();
			let seats = <Runtime as MiningSlotConfig>::MaxCohortSize::get();
			assert!(MiningWeights::provider_get_mint_rewards_cohorts().ref_time() > 0);
			assert!(MiningWeights::provider_get_mining_seat_changes().ref_time() > 0);
			let live = MiningWeights::live_auction(seats);
			assert!(live.ref_time() > 0, "live auction must have measured weights");
			let settlement = MiningWeights::settle_bids(bids, seats).max(live);
			assert!(settlement.ref_time() > 0, "settlement must have measured weights");
			let nonactivating =
				settlement.saturating_add(MiningWeights::on_finalize_grandpa_rotation());
			// Activation waits for all reveals and delayed settlement. Empty finalization
			// is covered by bookkeeping, so it does not also reserve heavy auction clearing.
			assert!(MiningWeights::settle_bids(0, seats).is_zero());
			let activation = MiningWeights::start_new_frame(seats)
				.saturating_add(MiningWeights::on_finalize_frame_adjustments())
				.saturating_add(
					<OperationalAccountWeights as OperationalAccountsHookWeightInfo>::mining_seat_won()
						.saturating_mul(seats.into()),
				);
			// Other pallets' frame callbacks reserve their own weights separately.
			let mining = MiningWeights::auction_bookkeeping(1)
				.saturating_add(MiningWeights::on_finalize_record_block_author())
				.saturating_add(nonactivating.max(activation));
			assert!(
				mining.all_lte($crate::config::AVERAGE_ON_INITIALIZE_RATIO * $crate::config::MAXIMUM_BLOCK_WEIGHT),
				"maximum mining batch and activation exceed the initialization allowance: {mining:?}"
			);

			let mut ext = sp_io::TestExternalities::new(
				RuntimeGenesisConfig::default().build_storage().unwrap(),
			);
			ext.execute_with(|| {
				System::set_block_number(10);
				NextFrameId::<Runtime>::put(2);
				NextCohortSize::<Runtime>::put(seats);
				FrameRewardTicksRemaining::<Runtime>::put(0);

				let reserved = MiningSlot::on_initialize(10);
				assert_eq!(MiningSlot::get_newly_started_frame(), Some(2));
				let callbacks = <Runtime as MiningSlotConfig>::SlotEvents::on_frame_start_weight(2);
				assert!(
					reserved.saturating_sub(callbacks).all_lte(
						$crate::config::AVERAGE_ON_INITIALIZE_RATIO * $crate::config::MAXIMUM_BLOCK_WEIGHT
					),
					"activation hook reserves concurrent auction clearing: {reserved:?}"
				);
			});
		}
	};
}

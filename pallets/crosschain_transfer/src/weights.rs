use argon_ethereum_contracts::minting_gateway::MAX_MINTING_AUTHORIZATIONS_PER_TRANSFER;
use argon_primitives::{
	vault::{BitcoinVaultProvider, BitcoinVaultProviderWeightInfo},
	AccountCommitmentsProviderWeightInfo, CallTxPoolKeyProviderWeightInfo,
	CallTxValidityProviderWeightInfo, CollectBlockerProviderWeightInfo,
	CrosschainGatewayProviderWeightInfo, CrosschainTransferProviderWeightInfo,
	EthereumVerifyProvider, EthereumVerifyProviderWeightInfo, GatewayTransferObserver,
	GatewayTransferObserverWeightInfo, OperationalAccountsHook, OperationalAccountsHookWeightInfo,
	PriceProvider, PriceProviderWeightInfo, TickProvider, TickProviderWeightInfo,
	TreasuryPoolProvider, TreasuryPoolProviderWeightInfo, UniswapPurchaseProvider,
	UniswapPurchaseProviderWeightInfo,
};
use core::marker::PhantomData;
use pallet_prelude::*;
use polkadot_sdk::frame_support::traits::IsSubType;

use super::{
	Config, GatewayActivityReceiptProofBatch, GatewayActivityStorageProof, Pallet, SourceChain,
};

pub(crate) type GatewayObserverWeights<T> =
	<<T as Config>::GatewayTransferObserver as GatewayTransferObserver<
		<T as frame_system::Config>::AccountId,
		<T as Config>::Balance,
	>>::Weights;

pub trait WeightInfo {
	/// Full pending-record scans used to count expiry callbacks before dispatch.
	fn count_expiring_transfers(scans: u32) -> Weight;
	/// One request refund with maximum shared-authority reservation lists.
	fn refund_transfer_with_shared_authorities() -> Weight;
	/// One request refund with maximum distinct authority storage keys.
	fn refund_transfer_with_distinct_authorities() -> Weight;
	fn provider_last_state_by_chain() -> Weight;
	fn set_chain_config() -> Weight;
	fn force_set_global_issuance_council() -> Weight;
	fn register_council_signer() -> Weight;
	fn pause_gateway() -> Weight;
	fn unpause_gateway() -> Weight;
	fn register_minting_authority() -> Weight;
	fn deactivate_minting_authority() -> Weight;
	fn approve_queue_entries(approvals: u32) -> Weight;
	fn prove_gateway_activity(activities: u32) -> Weight;
	fn prove_gateway_activity_storage(activities: u32) -> Weight;
	fn prove_gateway_purchase(activities: u32) -> Weight;
	fn prove_gateway_purchase_storage(activities: u32) -> Weight;
	fn schedule_global_issuance_council_rotation() -> Weight;
	fn activate_global_issuance_council_signers() -> Weight;
	fn transfer_out() -> Weight;
	fn collateralize_transfer() -> Weight;
	fn provider_is_crosschain_activated() -> Weight;
	fn provider_account_uniswap_argon_transfers_in_amount() -> Weight;
	fn provider_has_overdue_collect_blocker() -> Weight;
	fn provider_tx_pool_key() -> Weight;
	fn provider_validate_transaction() -> Weight;
}

type EthereumVerifyProviderWeights<T> =
	<<T as Config>::EthereumVerifier as EthereumVerifyProvider>::Weights;
type TreasuryPoolProviderWeights<T> =
	<<T as Config>::TreasuryPoolProvider as TreasuryPoolProvider<
		<T as frame_system::Config>::AccountId,
	>>::Weights;
type TickProviderWeights<T> =
	<<T as Config>::TickProvider as TickProvider<<T as frame_system::Config>::Block>>::Weights;
type VaultProviderWeights<T> = <<T as Config>::VaultProvider as BitcoinVaultProvider>::Weights;
type PriceProviderWeights<T> =
	<<T as Config>::PriceProvider as PriceProvider<<T as Config>::Balance>>::Weights;
type UniswapPurchaseWeights<T> =
	<<T as Config>::UniswapPurchaseProvider as UniswapPurchaseProvider<
		<T as frame_system::Config>::AccountId,
	>>::Weights;

pub struct WithProviderWeights<
	T,
	Base,
	EthereumVerifyWeight = EthereumVerifyProviderWeights<T>,
	TreasuryPoolWeight = TreasuryPoolProviderWeights<T>,
	TickProviderWeight = TickProviderWeights<T>,
	VaultProviderWeight = VaultProviderWeights<T>,
	PriceProviderWeight = PriceProviderWeights<T>,
>(
	PhantomData<(
		T,
		Base,
		EthereumVerifyWeight,
		TreasuryPoolWeight,
		TickProviderWeight,
		VaultProviderWeight,
		PriceProviderWeight,
	)>,
);
impl<
		T,
		Base,
		EthereumVerifyWeight,
		TreasuryPoolWeight,
		TickProviderWeight,
		VaultProviderWeight,
		PriceProviderWeight,
	> WeightInfo
	for WithProviderWeights<
		T,
		Base,
		EthereumVerifyWeight,
		TreasuryPoolWeight,
		TickProviderWeight,
		VaultProviderWeight,
		PriceProviderWeight,
	>
where
	T: Config,
	Base: WeightInfo,
	EthereumVerifyWeight: EthereumVerifyProviderWeightInfo,
	TreasuryPoolWeight: TreasuryPoolProviderWeightInfo,
	TickProviderWeight: TickProviderWeightInfo,
	VaultProviderWeight: BitcoinVaultProviderWeightInfo,
	PriceProviderWeight: PriceProviderWeightInfo,
{
	fn count_expiring_transfers(scans: u32) -> Weight {
		Base::count_expiring_transfers(scans)
	}
	fn refund_transfer_with_shared_authorities() -> Weight {
		Base::refund_transfer_with_shared_authorities()
	}
	fn refund_transfer_with_distinct_authorities() -> Weight {
		Base::refund_transfer_with_distinct_authorities()
	}

	fn provider_last_state_by_chain() -> Weight {
		Base::provider_last_state_by_chain()
	}

	fn set_chain_config() -> Weight {
		Base::set_chain_config()
	}

	fn force_set_global_issuance_council() -> Weight {
		Base::force_set_global_issuance_council()
			.saturating_add(PriceProviderWeight::get_lowest_microgons_per_argonot())
			.saturating_add(PriceProviderWeight::get_redemption_prices())
			.saturating_add(T::DbWeight::get().reads(1))
	}

	fn register_council_signer() -> Weight {
		Base::register_council_signer()
	}

	fn pause_gateway() -> Weight {
		Base::pause_gateway()
	}

	fn unpause_gateway() -> Weight {
		Base::unpause_gateway()
	}

	fn register_minting_authority() -> Weight {
		Base::register_minting_authority()
			.saturating_add(PriceProviderWeight::get_lowest_microgons_per_argonot())
			.saturating_add(PriceProviderWeight::get_ethereum_prices())
			.saturating_add(TreasuryPoolWeight::encumber_bond_microgons())
			.saturating_add(VaultProviderWeight::encumber_argonots())
	}

	fn deactivate_minting_authority() -> Weight {
		Base::deactivate_minting_authority()
	}

	fn approve_queue_entries(approvals: u32) -> Weight {
		Base::approve_queue_entries(approvals.max(1))
	}

	fn prove_gateway_activity(activities: u32) -> Weight {
		Base::prove_gateway_activity(activities).max(Base::prove_gateway_purchase(activities))
	}

	fn prove_gateway_activity_storage(activities: u32) -> Weight {
		Base::prove_gateway_activity_storage(activities)
			.max(Base::prove_gateway_purchase_storage(activities))
	}

	fn prove_gateway_purchase(activities: u32) -> Weight {
		Base::prove_gateway_purchase(activities)
	}
	fn prove_gateway_purchase_storage(activities: u32) -> Weight {
		Base::prove_gateway_purchase_storage(activities)
	}

	fn schedule_global_issuance_council_rotation() -> Weight {
		Base::schedule_global_issuance_council_rotation()
	}

	fn activate_global_issuance_council_signers() -> Weight {
		Base::activate_global_issuance_council_signers()
	}

	fn transfer_out() -> Weight {
		Base::transfer_out()
			.saturating_add(GatewayObserverWeights::<T>::on_transfer_out_requested())
			.saturating_add(PriceProviderWeight::get_lowest_microgons_per_argonot())
			.saturating_add(EthereumVerifyWeight::latest_execution_block_number())
			.saturating_add(EthereumVerifyWeight::latest_execution_block_timestamp())
			.saturating_add(TickProviderWeight::ticker())
	}

	fn collateralize_transfer() -> Weight {
		Base::collateralize_transfer()
	}

	fn provider_is_crosschain_activated() -> Weight {
		Base::provider_is_crosschain_activated()
	}

	fn provider_account_uniswap_argon_transfers_in_amount() -> Weight {
		Base::provider_account_uniswap_argon_transfers_in_amount()
	}

	fn provider_has_overdue_collect_blocker() -> Weight {
		Base::provider_has_overdue_collect_blocker()
	}

	fn provider_tx_pool_key() -> Weight {
		Base::provider_tx_pool_key()
	}

	fn provider_validate_transaction() -> Weight {
		Base::provider_validate_transaction()
	}
}

pub struct ProviderWeightAdapter<T>(PhantomData<T>);

impl<T: Config> AccountCommitmentsProviderWeightInfo for ProviderWeightAdapter<T> {
	fn exempt_wallet_balances(accounts: u32) -> Weight {
		T::DbWeight::get().reads(u64::from(accounts).saturating_mul(2))
	}
}
impl<T: Config> CrosschainGatewayProviderWeightInfo for ProviderWeightAdapter<T> {
	fn last_state_by_chain() -> Weight {
		T::WeightInfo::provider_last_state_by_chain()
	}
}

impl<T: Config> CallTxPoolKeyProviderWeightInfo<T::RuntimeCall> for ProviderWeightAdapter<T>
where
	T::RuntimeCall: IsSubType<crate::Call<T>>,
{
	fn key_for(call: &T::RuntimeCall) -> Weight {
		if matches!(
			<T::RuntimeCall as IsSubType<crate::Call<T>>>::is_sub_type(call),
			Some(
				crate::Call::prove_gateway_activity { .. } |
					crate::Call::prove_gateway_activity_storage { .. }
			)
		) {
			return T::WeightInfo::provider_tx_pool_key();
		}

		Weight::zero()
	}
}

impl<T: Config> CallTxValidityProviderWeightInfo<T::RuntimeCall> for ProviderWeightAdapter<T>
where
	T::RuntimeCall: IsSubType<crate::Call<T>>,
{
	fn validate(call: &T::RuntimeCall) -> Weight {
		if matches!(
			<T::RuntimeCall as IsSubType<crate::Call<T>>>::is_sub_type(call),
			Some(
				crate::Call::prove_gateway_activity { .. } |
					crate::Call::prove_gateway_activity_storage { .. }
			)
		) {
			return T::WeightInfo::provider_validate_transaction();
		}

		Weight::zero()
	}
}

impl<T: Config> CrosschainTransferProviderWeightInfo for ProviderWeightAdapter<T> {
	fn pending_transfer_out() -> Weight {
		// Collateralization reads and decodes the same bounded transfer record before updating it.
		T::WeightInfo::collateralize_transfer()
	}

	fn is_crosschain_activated() -> Weight {
		T::WeightInfo::provider_is_crosschain_activated()
	}

	fn account_transfer_totals() -> Weight {
		T::WeightInfo::provider_account_uniswap_argon_transfers_in_amount()
	}
}

impl<T: Config> CollectBlockerProviderWeightInfo for ProviderWeightAdapter<T> {
	fn has_overdue_collect_blocker() -> Weight {
		T::WeightInfo::provider_has_overdue_collect_blocker()
	}
}

impl WeightInfo for () {
	fn count_expiring_transfers(_: u32) -> Weight {
		Weight::zero()
	}
	fn refund_transfer_with_shared_authorities() -> Weight {
		Weight::zero()
	}
	fn refund_transfer_with_distinct_authorities() -> Weight {
		Weight::zero()
	}

	fn provider_last_state_by_chain() -> Weight {
		Weight::zero()
	}
	fn provider_tx_pool_key() -> Weight {
		Weight::zero()
	}

	fn provider_validate_transaction() -> Weight {
		Weight::zero()
	}
	fn set_chain_config() -> Weight {
		Weight::zero()
	}

	fn force_set_global_issuance_council() -> Weight {
		Weight::zero()
	}

	fn register_council_signer() -> Weight {
		Weight::zero()
	}

	fn pause_gateway() -> Weight {
		Weight::zero()
	}

	fn unpause_gateway() -> Weight {
		Weight::zero()
	}

	fn register_minting_authority() -> Weight {
		Weight::zero()
	}

	fn deactivate_minting_authority() -> Weight {
		Weight::zero()
	}

	fn approve_queue_entries(_approvals: u32) -> Weight {
		Weight::zero()
	}

	fn prove_gateway_activity(_activities: u32) -> Weight {
		Weight::zero()
	}

	fn prove_gateway_activity_storage(_activities: u32) -> Weight {
		Weight::zero()
	}

	fn prove_gateway_purchase(_: u32) -> Weight {
		Weight::zero()
	}
	fn prove_gateway_purchase_storage(_: u32) -> Weight {
		Weight::zero()
	}

	fn schedule_global_issuance_council_rotation() -> Weight {
		Weight::zero()
	}

	fn activate_global_issuance_council_signers() -> Weight {
		Weight::zero()
	}

	fn transfer_out() -> Weight {
		Weight::zero()
	}

	fn collateralize_transfer() -> Weight {
		Weight::zero()
	}

	fn provider_is_crosschain_activated() -> Weight {
		Weight::zero()
	}

	fn provider_account_uniswap_argon_transfers_in_amount() -> Weight {
		Weight::zero()
	}

	fn provider_has_overdue_collect_blocker() -> Weight {
		Weight::zero()
	}
}

pub fn scheduled_council_rotation_with_price_provider<T: Config>() -> Weight {
	T::WeightInfo::schedule_global_issuance_council_rotation()
		.saturating_add(PriceProviderWeights::<T>::get_lowest_microgons_per_argonot())
		// This bound includes the canonical target-price read captured with the rotation.
		.saturating_add(PriceProviderWeights::<T>::get_redemption_prices())
		.saturating_add(T::DbWeight::get().reads(1))
}

/// Declared receipt-proof weight, shared by admission and post-dispatch reclamation.
pub(crate) fn gateway_receipt_proof_weight<T: Config>(
	source_chain: SourceChain,
	proof: &GatewayActivityReceiptProofBatch<T>,
) -> Weight {
	let proof_blocks = proof.blocks.len() as u32;
	let activities = proof.blocks.iter().map(|block| block.receipt_logs.len() as u32).sum();
	let application_weight = gateway_activity_application_weight::<T>(
		proof
			.blocks
			.iter()
			.flat_map(|block| block.receipt_logs.iter().map(|log| &log.event_log)),
	);
	let through_block = proof
		.blocks
		.iter()
		.map(|block| block.target_block_number)
		.max()
		.unwrap_or_default();
	let cleanup_weight = gateway_transfer_cleanup_weight::<T>(source_chain, through_block);
	prove_gateway_activity_with_providers::<T>(
		proof_blocks,
		activities,
		application_weight,
		cleanup_weight,
	)
}

/// Declared storage-proof weight before its authenticated activities change pending transfers.
pub(crate) fn gateway_storage_proof_weight<T: Config>(
	source_chain: SourceChain,
	proof: &GatewayActivityStorageProof<T::MaxActivitiesPerGatewayProof>,
) -> Weight {
	let through_block = proof
		.storage_proof
		.slots
		.first()
		.map(|slot| Pallet::<T>::decode_gateway_activity_locator_range_slot(slot.value).0)
		.unwrap_or_default();
	let cleanup_weight = gateway_transfer_cleanup_weight::<T>(source_chain, through_block);
	let application_weight = gateway_activity_application_weight::<T>(proof.activity_logs.iter());
	prove_gateway_activity_storage_with_providers::<T>(
		proof.activity_logs.len() as u32,
		proof.storage_proof.execution_block_proof.target_to_anchor_header_chain.len() as u32,
		application_weight,
		cleanup_weight,
	)
}

pub fn prove_gateway_activity_with_providers<T: Config>(
	proof_blocks: u32,
	activities: u32,
	application_weight: Weight,
	cleanup_weight: Weight,
) -> Weight {
	let extra_activities = activities.saturating_sub(proof_blocks);

	T::WeightInfo::prove_gateway_activity(activities)
		.max(T::WeightInfo::prove_gateway_purchase(activities))
		.saturating_add(cleanup_weight)
		.saturating_add(application_weight)
		.saturating_add(
			<<T::EthereumVerifier as EthereumVerifyProvider>::Weights as
				EthereumVerifyProviderWeightInfo>::verify_receipt_logs(
				proof_blocks,
				extra_activities,
			),
		)
		// The next rotation cannot be queued until proof-back applies the current one, so a proof
		// batch can activate at most one council.
		.saturating_add(
			T::WeightInfo::activate_global_issuance_council_signers(),
		)
}

pub fn prove_gateway_activity_storage_with_providers<T: Config>(
	activities: u32,
	headers: u32,
	application_weight: Weight,
	cleanup_weight: Weight,
) -> Weight {
	T::WeightInfo::prove_gateway_activity_storage(activities)
		.max(T::WeightInfo::prove_gateway_purchase_storage(activities))
		.saturating_add(cleanup_weight)
		.saturating_add(application_weight)
		.saturating_add(EthereumVerifyProviderWeights::<T>::verify_account_storage_proof(
			crate::GATEWAY_ACTIVITY_STORAGE_SLOT_COUNT,
			headers,
		))
		// A locator can activate at most one queued council, just like a receipt batch.
		.saturating_add(T::WeightInfo::activate_global_issuance_council_signers())
}

/// Conservative owner-work units cover completed requests, reservation removals, and
/// authority/council settlements, and approval-queue slots read while refreshing the quote.
/// One maximum-size request bounds each unit. At the queue limit, or above it, retain the
/// entire owner allowance reserved before dispatch.
pub(crate) fn pending_transfer_cleanup<T: Config>(operations: u32) -> Weight {
	let units = operations.min(T::MaxPendingTransferOutsPerDestinationChain::get());
	T::WeightInfo::refund_transfer_with_shared_authorities()
		.max(T::WeightInfo::refund_transfer_with_distinct_authorities())
		.saturating_mul(units.into())
}

/// A proof can finalize, cancel or expire pending requests. Cover the owner's maximum cleanup
/// once per proof; event callbacks are added with their activities, and expiry callbacks here.
/// The proof benchmark covers execution scans; this adds the separate weight lookup.
pub(crate) fn gateway_transfer_cleanup_weight<T: Config>(
	source_chain: SourceChain,
	through_block: u64,
) -> Weight {
	let expired = Pallet::<T>::count_expiring_transfers(source_chain, through_block);
	let lookup = T::WeightInfo::count_expiring_transfers(1);
	// Cover both maximum authority-list decoding and maximum distinct storage writes.
	let refunds =
		pending_transfer_cleanup::<T>(T::MaxPendingTransferOutsPerDestinationChain::get());
	lookup.saturating_add(refunds).saturating_add(
		GatewayObserverWeights::<T>::on_transfer_out_refunded().saturating_mul(expired.into()),
	)
}

/// Provider work implied by the event payload. Incoming transfers do not settle authority
/// collateral; finalizations visit the collateral rows actually carried by their event.
pub(crate) fn gateway_activity_application_weight<'a, T: Config>(
	logs: impl IntoIterator<Item = &'a argon_primitives::EthereumLog>,
) -> Weight {
	use alloy_primitives::B256;
	use alloy_sol_types::SolEvent;
	use argon_ethereum_contracts::minting_gateway::{
		decode_transfer_out_of_argon_finalized, MintingAuthorityActivated,
		MintingAuthorityDeactivated, TransferOutOfArgonCanceled, TransferOutOfArgonFinalized,
		TransferToArgonFromSwapStarted, TransferToArgonStarted,
	};

	let mut weight = Weight::zero();
	for log in logs {
		let Some(topic) = log.topics.first() else { continue };
		if topic.0 == TransferToArgonFromSwapStarted::SIGNATURE_HASH.0 {
			weight.saturating_accrue(GatewayObserverWeights::<T>::on_transfer_in());
			weight.saturating_accrue(UniswapPurchaseWeights::<T>::record_transferred_purchase());
			weight.saturating_accrue(TickProviderWeights::<T>::ticker());
			continue;
		}

		if topic.0 == TransferOutOfArgonFinalized::SIGNATURE_HASH.0 {
			let rows = decode_transfer_out_of_argon_finalized(
				log.topics.iter().map(|topic| B256::from(topic.0)),
				&log.data,
			)
			.map_or(0, |event| event.mintingCollateral.len() as u64);
			weight.saturating_accrue(gateway_collateral_weight::<T>(rows, false));
		} else if topic.0 == TransferOutOfArgonCanceled::SIGNATURE_HASH.0 {
			weight.saturating_accrue(GatewayObserverWeights::<T>::on_transfer_out_refunded());
		} else if topic.0 == MintingAuthorityDeactivated::SIGNATURE_HASH.0 {
			weight.saturating_accrue(gateway_collateral_weight::<T>(1, true));
		} else if topic.0 == TransferToArgonStarted::SIGNATURE_HASH.0 {
			weight.saturating_accrue(GatewayObserverWeights::<T>::on_transfer_in());
			weight.saturating_accrue(<T::OperationalAccountsHook as OperationalAccountsHook<
				T::AccountId,
				T::Balance,
			>>::Weights::account_uniswap_argon_transfers_in_updated());
		} else if topic.0 == MintingAuthorityActivated::SIGNATURE_HASH.0 {
			weight.saturating_accrue(PriceProviderWeights::<T>::get_ethereum_prices());
		}
	}
	weight
}

/// Conservative per-activity bound used by the runtime's existing proof-capacity check.
pub(crate) fn maximum_gateway_activity_application_weight<T: Config>() -> Weight {
	let purchase = UniswapPurchaseWeights::<T>::record_transferred_purchase()
		.saturating_add(TickProviderWeights::<T>::ticker());
	let collateral =
		gateway_collateral_weight::<T>(MAX_MINTING_AUTHORIZATIONS_PER_TRANSFER.into(), false)
			.max(gateway_collateral_weight::<T>(1, true));
	let incoming_transfer = <T::OperationalAccountsHook as OperationalAccountsHook<
		T::AccountId,
		T::Balance,
	>>::Weights::account_uniswap_argon_transfers_in_updated();
	let activation = PriceProviderWeights::<T>::get_ethereum_prices();

	purchase
		.max(incoming_transfer)
		.saturating_add(GatewayObserverWeights::<T>::on_transfer_in())
		.max(collateral)
		.max(GatewayObserverWeights::<T>::on_transfer_out_refunded())
		.max(activation)
}

fn gateway_collateral_weight<T: Config>(authorities: u64, deactivation: bool) -> Weight {
	let burn = TreasuryPoolProviderWeights::<T>::burn_encumbered_bond_microgons()
		.saturating_add(VaultProviderWeights::<T>::burn_encumbered_argonots());
	let release = TreasuryPoolProviderWeights::<T>::release_encumbered_bond_microgons()
		.saturating_add(VaultProviderWeights::<T>::release_encumbered_argonots());
	if deactivation {
		// Deactivation may consume some collateral and return the rest.
		burn.saturating_add(release)
	} else {
		// Only a local finalization releases collateral and notifies the withdrawal observer.
		// External consumption burns collateral and has no local withdrawal to settle.
		burn.saturating_mul(authorities).max(
			release
				.saturating_mul(authorities)
				.saturating_add(GatewayObserverWeights::<T>::on_transfer_out_finalized()),
		)
	}
}

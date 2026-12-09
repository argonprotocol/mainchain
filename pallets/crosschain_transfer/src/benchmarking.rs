extern crate alloc;

use super::*;
#[allow(unused_imports)]
use crate::Pallet as CrosschainTransferPallet;
use alloc::vec::Vec;
use alloy_primitives::{Address as AlloyAddress, B256};
use alloy_sol_types::SolEvent;
use argon_ethereum_contracts::minting_gateway::{
	self as ethereum_contracts, TransferToArgonStarted,
};
use argon_primitives::{
	ethereum::{
		EthereumCombinedReceiptProof, EthereumExecutionBlockProof, EthereumReceiptProofReceipt,
		MAX_ETHEREUM_COMBINED_RECEIPT_PROOF_NODES, MAX_ETHEREUM_EXECUTION_HEADER_RLP_BYTES,
		MAX_ETHEREUM_HEADER_CHAIN_LEN, MAX_ETHEREUM_LOG_DATA_BYTES, MAX_ETHEREUM_LOG_TOPICS,
		MAX_ETHEREUM_RECEIPT_PROOF_NODE_REFS,
	},
	vault::{Vault, VaultTerms},
	CallTxPoolKeyProvider, CallTxValidityProvider, CrosschainTransferProvider,
	EthereumAccountStorageProof, EthereumLog, EthereumReceiptLog, EthereumStorageSlotProof,
	TreasuryPoolProvider, VaultId,
};
use pallet_prelude::benchmarking::{
	reset_benchmark_bitcoin_vault_provider_state, reset_benchmark_mining_clock,
	reset_benchmark_price_provider_state, set_benchmark_bitcoin_vault_provider_state,
	set_benchmark_mining_clock, set_benchmark_price_provider_state,
	BenchmarkBitcoinVaultProviderState, BenchmarkMiningClock, BenchmarkPriceProviderState,
};
use polkadot_sdk::{
	frame_benchmarking::v2::*,
	frame_support::{storage::with_storage_layer, traits::fungible::Mutate, BoundedBTreeMap},
	frame_system::RawOrigin,
	sp_arithmetic::FixedU128,
	sp_core::ecdsa::KeccakSignature,
};

const BENCHMARK_DESTINATION_CHAIN: SourceChain = SourceChain::Ethereum;
const PROVE_GATEWAY_ACTIVITY_STORAGE_BENCH_RANGE_END: u32 = 128;

#[benchmarks(
	where
		T::AccountId: From<[u8; 32]> + Ord,
		[u8; 32]: From<T::AccountId>,
		T::NativeCurrency: Mutate<T::AccountId, Balance = T::Balance>
		, T::RuntimeCall: From<Call<T>> + frame_support::traits::IsSubType<Call<T>>
)]
mod benchmarks {
	use super::*;
	use argon_primitives::CollectBlockerProvider;

	#[benchmark]
	fn provider_last_state_by_chain() {
		GatewayStateBySourceChain::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			GatewayState::<T::Balance> {
				last_synced_source_block_time: Some(u64::MAX),
				gateway_activity_nonce: u64::MAX,
				argon_approvals_nonce: u64::MAX,
				argon_circulation: u128::MAX.into(),
				argonot_circulation: u128::MAX.into(),
			},
		);
		#[block]
		{
			assert!(Pallet::<T>::last_state_by_chain(core::hint::black_box(
				BENCHMARK_DESTINATION_CHAIN
			))
			.is_some());
		}
	}

	#[benchmark]
	fn provider_tx_pool_key() {
		use argon_primitives::{
			MAX_ETHEREUM_RECEIPTS_PER_PROOF, MAX_ETHEREUM_RECEIPT_PROOF_NODE_BYTES,
		};

		let header = argon_primitives::EthereumExecutionHeader {
			rlp: vec![0xff; MAX_ETHEREUM_EXECUTION_HEADER_RLP_BYTES as usize].try_into().unwrap(),
		};
		let log = EthereumReceiptLog {
			transaction_index: u64::MAX,
			event_log: EthereumLog {
				address: H160::repeat_byte(1),
				topics: vec![H256::repeat_byte(2); MAX_ETHEREUM_LOG_TOPICS as usize]
					.try_into()
					.unwrap(),
				data: vec![0xff; MAX_ETHEREUM_LOG_DATA_BYTES as usize].try_into().unwrap(),
			},
		};
		let block = GatewayActivityReceiptProofBlock::<T> {
			target_block_number: u64::MAX,
			receipt_proof: EthereumCombinedReceiptProof {
				nodes: vec![
					vec![0xff; MAX_ETHEREUM_RECEIPT_PROOF_NODE_BYTES as usize]
						.try_into()
						.unwrap();
					MAX_ETHEREUM_COMBINED_RECEIPT_PROOF_NODES as usize
				]
				.try_into()
				.unwrap(),
				receipts: vec![
					EthereumReceiptProofReceipt {
						transaction_index: u64::MAX,
						node_indexes: vec![u16::MAX; MAX_ETHEREUM_RECEIPT_PROOF_NODE_REFS as usize]
							.try_into()
							.unwrap(),
					};
					MAX_ETHEREUM_RECEIPTS_PER_PROOF as usize
				]
				.try_into()
				.unwrap(),
			},
			receipt_logs: vec![log; T::MaxActivitiesPerReceiptProof::get() as usize]
				.try_into()
				.unwrap(),
		};
		let proof_batch = GatewayActivityReceiptProofBatch::<T> {
			execution_block_proof: EthereumExecutionBlockProof {
				anchor_block_hash: H256::repeat_byte(3),
				target_to_anchor_header_chain: vec![header; MAX_ETHEREUM_HEADER_CHAIN_LEN as usize]
					.try_into()
					.unwrap(),
			},
			blocks: vec![block; T::MaxReceiptProofsPerExtrinsic::get() as usize]
				.try_into()
				.unwrap(),
		};
		// Both calls hash their entire payload. The maximum receipt batch is larger than
		// a storage proof at the contract activity cap, so it bounds either pool-key path.
		assert!(
			proof_batch.encoded_size() >=
				GatewayActivityStorageProof::<T::MaxActivitiesPerGatewayProof>::max_encoded_len(
				)
		);
		let call = T::RuntimeCall::from(Call::<T>::prove_gateway_activity {
			source_chain: SourceChain::Ethereum,
			previous_gateway_activity_nonce: 0,
			proof_batch,
		});

		#[block]
		{
			let key = <Pallet<T> as CallTxPoolKeyProvider<T::RuntimeCall, T::AccountId>>::key_for(
				core::hint::black_box(&call),
				None,
			)
			.expect("gateway proof has a pool key");
			assert_eq!(key.len(), 32);
		}
	}
	#[benchmark]
	fn provider_validate_transaction() {
		GatewaySyncPauseBySourceChain::<T>::remove(SourceChain::Ethereum);
		GatewayStateBySourceChain::<T>::insert(
			SourceChain::Ethereum,
			GatewayState::<T::Balance> {
				last_synced_source_block_time: None,
				gateway_activity_nonce: 1,
				argon_approvals_nonce: u64::MAX,
				argon_circulation: u128::MAX.into(),
				argonot_circulation: u128::MAX.into(),
			},
		);
		let call = T::RuntimeCall::from(Call::<T>::prove_gateway_activity {
			source_chain: SourceChain::Ethereum,
			previous_gateway_activity_nonce: 1,
			proof_batch: GatewayActivityReceiptProofBatch::<T> {
				execution_block_proof: argon_primitives::ethereum::EthereumExecutionBlockProof {
					anchor_block_hash: H256::zero(),
					target_to_anchor_header_chain: BoundedVec::default(),
				},
				blocks: BoundedVec::default(),
			},
		});

		#[block]
		{
			<Pallet<T> as CallTxValidityProvider<T::RuntimeCall, T::AccountId>>::validate(
				core::hint::black_box(&call),
				None,
			)
			.expect("nonce is current and gateway is not paused");
		}
	}

	#[benchmark]
	fn set_chain_config() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		ChainConfigBySourceChain::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			benchmark_chain_config(0x20),
		);

		GatewayStateBySourceChain::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			GatewayState::<T::Balance> {
				last_synced_source_block_time: Some(100),
				..Default::default()
			},
		);

		#[extrinsic_call]
		set_chain_config(
			RawOrigin::Root,
			BENCHMARK_DESTINATION_CHAIN,
			benchmark_chain_config(0x21),
		);

		assert_eq!(
			ChainConfigBySourceChain::<T>::get(BENCHMARK_DESTINATION_CHAIN),
			Some(benchmark_chain_config(0x21)),
		);
		assert_eq!(
			GatewayStateBySourceChain::<T>::get(BENCHMARK_DESTINATION_CHAIN)
				.unwrap()
				.last_synced_source_block_time,
			None
		);
		Ok(())
	}

	#[benchmark]
	fn force_set_global_issuance_council() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		seed_pending_transfer_quote_counts::<T>(
			T::MaxPendingTransferOutsPerDestinationChain::get(),
		)?;
		let caller: T::AccountId = account("council-member", 0, 0);
		let council_signer = benchmark_signer(1);
		let authority_signer = benchmark_signer(2);

		seed_benchmark_vault::<T>(&caller, 1, 50_000u128);
		seed_chain_config::<T>(0x21);
		CouncilSignerByDestinationChainAndAccountId::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			&caller,
			council_signer,
		);
		let active_council_hash =
			seed_active_council::<T>(&caller, council_signer, 50_000u128.into())?;
		let mut queued_rotation_council =
			GlobalIssuanceCouncilByHash::<T>::get(active_council_hash)
				.ok_or(BenchmarkError::Stop("active benchmark council missing"))?;
		queued_rotation_council.epoch_microgons_per_argonot =
			(2 * argon_primitives::MICROGONS_PER_ARGON).into();
		let queued_rotation_hash =
			Pallet::<T>::hash_global_issuance_council(&queued_rotation_council);
		GlobalIssuanceCouncilByHash::<T>::insert(queued_rotation_hash, queued_rotation_council);

		let rotation_entry = CouncilApprovalQueueEntry::<T> {
			approving_council_hash: active_council_hash,
			target: CouncilApprovalTargetId::GlobalIssuanceCouncilRotation(queued_rotation_hash),
			target_payload_hash: H256::repeat_byte(0x21),
			due_frame_id: 10,
			previous_approval_hash: H256::zero(),
			approval_hash: H256::repeat_byte(0x22),
			approved_total_weight: T::Balance::default(),
			signatures: BoundedBTreeMap::new(),
		};
		CouncilApprovalQueueByDestinationChainAndNonce::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			1,
			rotation_entry,
		);

		let mut activation_entry = benchmark_activation_queue_entry::<T>(
			queued_rotation_hash,
			2,
			H256::repeat_byte(0x22),
			authority_signer,
		)?;
		activation_entry.approval_hash = Pallet::<T>::hash_council_approval_queue_entry(
			BENCHMARK_DESTINATION_CHAIN,
			2,
			&activation_entry,
		)
		.map_err(|_| BenchmarkError::Stop("failed to hash benchmark activation queue entry"))?;
		CouncilApprovalQueueByDestinationChainAndNonce::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			2,
			activation_entry,
		);
		NextCouncilApprovalQueueNonceByDestinationChain::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			2,
		);
		Pallet::<T>::refresh_destination_chain_queue_tracking(BENCHMARK_DESTINATION_CHAIN)
			.map_err(|_| BenchmarkError::Stop("failed to refresh benchmark queue tracking"))?;
		MintingAuthoritiesBySigner::<T>::insert(
			authority_signer,
			MintingAuthority::<T> {
				account_id: caller.clone(),
				destination_chain: BENCHMARK_DESTINATION_CHAIN,
				destination_signing_key: authority_signer,
				state: MintingAuthorityState::PendingActivation,
				gateway_remaining_microgon_collateral: T::Balance::default(),
				gateway_remaining_micronot_collateral: T::Balance::default(),
				pending_reserved_microgon_collateral: T::Balance::default(),
				pending_reserved_micronot_collateral: T::Balance::default(),
				active_pending_transfer_ids: BoundedVec::default(),
				activation_approval_queue_nonce: 2,
				activation_base_repayment_quote: T::Balance::default(),
				activation_signature_repayment_quote: T::Balance::default(),
				deactivation_approval_queue_nonce: None,
			},
		);
		let members = vec![caller.clone()]
			.try_into()
			.map_err(|_| BenchmarkError::Stop("single council member exceeded benchmark bound"))?;

		#[extrinsic_call]
		force_set_global_issuance_council(RawOrigin::Root, BENCHMARK_DESTINATION_CHAIN, 0, members);

		let rebased_entry = CouncilApprovalQueueByDestinationChainAndNonce::<T>::get(
			BENCHMARK_DESTINATION_CHAIN,
			1,
		)
		.ok_or(BenchmarkError::Stop("rebased benchmark activation missing"))?;
		assert_eq!(
			rebased_entry.target,
			CouncilApprovalTargetId::MintingAuthorityActivation(authority_signer),
		);
		assert_eq!(
			rebased_entry.approving_council_hash,
			ActiveGlobalIssuanceCouncilByDestinationChain::<T>::get(BENCHMARK_DESTINATION_CHAIN,)
				.ok_or(BenchmarkError::Stop("active benchmark council missing after force set"))?,
		);
		assert!(CouncilApprovalQueueByDestinationChainAndNonce::<T>::get(
			BENCHMARK_DESTINATION_CHAIN,
			2,
		)
		.is_none());
		assert_eq!(
			NextCouncilApprovalQueueNonceByDestinationChain::<T>::get(BENCHMARK_DESTINATION_CHAIN,),
			1,
		);
		assert_eq!(
			MintingAuthoritiesBySigner::<T>::get(authority_signer)
				.ok_or(BenchmarkError::Stop("benchmark authority missing after force set"))?
				.activation_approval_queue_nonce,
			1,
		);
		assert!(GlobalIssuanceCouncilByHash::<T>::get(queued_rotation_hash).is_none());
		Ok(())
	}

	#[benchmark]
	fn pause_gateway() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		GatewayStateBySourceChain::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			GatewayState::<T::Balance> {
				last_synced_source_block_time: None,
				gateway_activity_nonce: 7,
				argon_approvals_nonce: 0,
				argon_circulation: T::Balance::default(),
				argonot_circulation: T::Balance::default(),
			},
		);

		#[extrinsic_call]
		pause_gateway(RawOrigin::Root, BENCHMARK_DESTINATION_CHAIN);

		assert!(GatewaySyncPauseBySourceChain::<T>::contains_key(BENCHMARK_DESTINATION_CHAIN),);
		Ok(())
	}

	#[benchmark]
	fn unpause_gateway() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		GatewaySyncPauseBySourceChain::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			GatewaySyncPause {
				last_good_gateway_activity_nonce: 1,
				failed_gateway_activity_nonce: 2,
				reason: GatewaySyncPauseReason::Manual,
			},
		);

		#[extrinsic_call]
		unpause_gateway(RawOrigin::Root, BENCHMARK_DESTINATION_CHAIN);

		assert!(!GatewaySyncPauseBySourceChain::<T>::contains_key(BENCHMARK_DESTINATION_CHAIN),);
		Ok(())
	}

	#[benchmark]
	fn register_council_signer() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		let (active_council, _) = benchmark_max_council_signer_rotation::<T>()?;
		let active_member = active_council
			.members
			.values()
			.next()
			.ok_or(BenchmarkError::Stop("benchmark active council missing member"))?;
		let caller = active_member.account_id.clone();
		let signer = benchmark_signer(2);

		seed_benchmark_vault::<T>(&caller, 2, 50_000u128);
		PendingCouncilSignerByDestinationChainAndAccountId::<T>::remove(
			BENCHMARK_DESTINATION_CHAIN,
			&caller,
		);
		let active_council_hash = Pallet::<T>::hash_global_issuance_council(&active_council);
		GlobalIssuanceCouncilByHash::<T>::insert(active_council_hash, active_council);
		ActiveGlobalIssuanceCouncilByDestinationChain::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			active_council_hash,
		);
		let signature = benchmark_council_signer_registration_signature::<T>(signer, &caller);

		#[extrinsic_call]
		register_council_signer(
			RawOrigin::Signed(caller.clone()),
			BENCHMARK_DESTINATION_CHAIN,
			signer,
			signature,
		);

		assert_eq!(
			PendingCouncilSignerByDestinationChainAndAccountId::<T>::get(
				BENCHMARK_DESTINATION_CHAIN,
				&caller,
			),
			Some(signer),
		);
		Ok(())
	}

	#[benchmark]
	fn register_minting_authority() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		let caller: T::AccountId = whitelisted_caller();
		let authority_signer = benchmark_signer(4);

		seed_chain_config::<T>(0x21);
		seed_activation_repayment_pricing::<T>();
		seed_benchmark_vault::<T>(&caller, 3, 50_000u128);
		let council_signer = benchmark_signer(3);
		let _ = seed_active_council::<T>(&caller, council_signer, 50_000u128.into())?;
		T::NativeCurrency::mint_into(&caller, 1_000_000_000u128.into())
			.map_err(|_| BenchmarkError::Stop("failed to fund benchmark authority operator"))?;
		let signature =
			benchmark_minting_authority_registration_signature::<T>(authority_signer, &caller);

		#[extrinsic_call]
		register_minting_authority(
			RawOrigin::Signed(caller.clone()),
			BENCHMARK_DESTINATION_CHAIN,
			authority_signer,
			signature,
			20_000u128.into(),
			T::Balance::default(),
			Some((0..u64::from(<T::TreasuryPoolProvider as TreasuryPoolProvider<T::AccountId>>::MaxBondCollateralLots::get())).collect::<Vec<_>>().try_into().unwrap()),
		);

		assert!(MintingAuthoritiesBySigner::<T>::contains_key(authority_signer));
		Ok(())
	}

	#[benchmark]
	fn approve_queue_entries(a: Linear<1, 32>) -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		let caller: T::AccountId = whitelisted_caller();
		let council_signer = benchmark_signer(5);

		seed_chain_config::<T>(0x21);
		seed_benchmark_vault::<T>(&caller, 4, 50_000u128);
		let council_hash = seed_active_council::<T>(&caller, council_signer, 50_000u128.into())?;
		CouncilApprovalCursorByDestinationChainAndAccountId::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			&caller,
			0,
		);

		let mut previous_approval_hash = H256::zero();
		let mut signatures = Vec::with_capacity(a as usize);
		for queue_nonce in 1..=a {
			let queue_nonce = queue_nonce as CouncilApprovalQueueNonce;
			let target_signer = H160::repeat_byte(queue_nonce as u8);
			let mut entry = benchmark_activation_queue_entry::<T>(
				council_hash,
				queue_nonce,
				previous_approval_hash,
				target_signer,
			)?;
			entry.approval_hash = Pallet::<T>::hash_council_approval_queue_entry(
				BENCHMARK_DESTINATION_CHAIN,
				queue_nonce,
				&entry,
			)
			.map_err(|_| BenchmarkError::Stop("failed to hash benchmark approval entry"))?;
			previous_approval_hash = entry.approval_hash;
			signatures.push(benchmark_evm_message_signature(entry.approval_hash, council_signer));
			CouncilApprovalQueueByDestinationChainAndNonce::<T>::insert(
				BENCHMARK_DESTINATION_CHAIN,
				queue_nonce,
				entry,
			);
		}
		let signatures = signatures.try_into().map_err(|_| {
			BenchmarkError::Stop("benchmark approval signatures exceeded runtime bound")
		})?;

		#[extrinsic_call]
		approve_queue_entries(
			RawOrigin::Signed(caller.clone()),
			BENCHMARK_DESTINATION_CHAIN,
			signatures,
		);

		assert_eq!(
			CouncilApprovalCursorByDestinationChainAndAccountId::<T>::get(
				BENCHMARK_DESTINATION_CHAIN,
				&caller,
			),
			Some(a.into()),
		);
		Ok(())
	}

	#[benchmark]
	fn prove_gateway_activity(a: Linear<1, 96>) -> Result<(), BenchmarkError> {
		assert_eq!(
			T::MaxReceiptProofsPerExtrinsic::get() * T::MaxActivitiesPerReceiptProof::get(),
			96
		);
		reset_crosschain_benchmark_state();
		let caller: T::AccountId = whitelisted_caller();
		let incoming_amount = 1_000_000_000u128;
		let initial_circulation = incoming_amount * u128::from(a);
		seed_gateway_activity_transfers::<T>(a.saturating_add(1), initial_circulation)?;

		let logs = (0..a)
			.map(|index| {
				let recipient: T::AccountId = account("crosschain-transfer-recipient", index, 0);
				EthereumReceiptLog {
					transaction_index: 0,
					event_log: transfer_to_argon_started_log(
						h160(0x21),
						h160(0x11),
						h160(0x31),
						incoming_amount,
						<[u8; 32]>::from(recipient),
						u64::from(index) + 1,
						0,
						initial_circulation - incoming_amount * u128::from(index + 1),
						0,
					),
				}
			})
			.collect::<Vec<_>>();
		// Spread the activities across as many blocks as the proof permits. A sparse batch
		// still scans the full pending queue once per source block before the final expiry.
		let block_count = a.min(T::MaxReceiptProofsPerExtrinsic::get());
		let proof_blocks = (0..block_count)
			.map(|index| {
				let first = (index * a / block_count) as usize;
				let end = ((index + 1) * a / block_count) as usize;
				GatewayActivityReceiptProofBlock::<T> {
					target_block_number: end as u64,
					receipt_proof: dummy_receipt_proof(),
					receipt_logs: logs[first..end].to_vec().try_into().expect("bounded chunk"),
				}
			})
			.collect::<Vec<_>>();
		let proof_batch = GatewayActivityReceiptProofBatch::<T> {
			execution_block_proof: dummy_execution_block_proof(),
			blocks: proof_blocks.try_into().map_err(|_| {
				BenchmarkError::Stop("benchmark proof blocks exceeded pallet bound")
			})?,
		};
		#[extrinsic_call]
		prove_gateway_activity(
			RawOrigin::Signed(caller),
			BENCHMARK_DESTINATION_CHAIN,
			0,
			proof_batch,
		);

		assert_eq!(
			GatewayStateBySourceChain::<T>::get(BENCHMARK_DESTINATION_CHAIN)
				.expect("gateway state should be written")
				.gateway_activity_nonce,
			u64::from(a)
		);
		assert_eq!(
			TransferOutById::<T>::iter().count(),
			T::MaxPendingTransferOutsPerDestinationChain::get() as usize,
		);
		Ok(())
	}

	#[benchmark]
	fn prove_gateway_activity_storage(
		a: Linear<1, PROVE_GATEWAY_ACTIVITY_STORAGE_BENCH_RANGE_END>,
	) -> Result<(), BenchmarkError> {
		assert_eq!(
			T::MaxActivitiesPerGatewayProof::get(),
			PROVE_GATEWAY_ACTIVITY_STORAGE_BENCH_RANGE_END,
			"storage benchmark range must cover the runtime activity bound",
		);
		reset_crosschain_benchmark_state();
		let caller: T::AccountId = whitelisted_caller();
		let incoming_amount = 1_000_000_000u128;
		let initial_argon_circulation = incoming_amount.saturating_mul(u128::from(a));
		seed_gateway_activity_transfers::<T>(a.saturating_add(1), initial_argon_circulation)?;

		let activity_logs: BoundedVec<EthereumLog, T::MaxActivitiesPerGatewayProof> = (0..a)
			.map(|index| {
				let recipient: T::AccountId = account("crosschain-transfer-recipient", index, 0);
				transfer_to_argon_started_log(
					h160(0x21),
					h160(0x11),
					h160(0x31),
					incoming_amount,
					<[u8; 32]>::from(recipient),
					u64::from(index).saturating_add(1),
					0,
					initial_argon_circulation.saturating_sub(
						incoming_amount.saturating_mul(u128::from(index).saturating_add(1)),
					),
					0,
				)
			})
			.collect::<Vec<_>>()
			.try_into()
			.map_err(|_| BenchmarkError::Stop("benchmark activities exceeded pallet bound"))?;
		let chain_config = benchmark_chain_config(0x21);
		let activity_root_seed = H256::repeat_byte(0x42);
		let mut activity_root = B256::from(activity_root_seed.0);
		for activity_log in &activity_logs {
			let decoded_activity =
				Pallet::<T>::decode_evm_gateway_activity(&chain_config, activity_log)
					.map_err(|_| BenchmarkError::Stop("failed to decode benchmark activity"))?;
			activity_root = ethereum_contracts::append_activity_root(
				activity_root,
				B256::from(decoded_activity.leaf_hash(&chain_config).0),
			);
		}
		let locator_index = 1;
		let (range_slot, root_slot) = Pallet::<T>::gateway_activity_locator_slots(locator_index);
		let proof = GatewayActivityStorageProof::<T::MaxActivitiesPerGatewayProof> {
			locator_index,
			activity_root_seed,
			storage_proof: EthereumAccountStorageProof {
				execution_block_proof: argon_primitives::EthereumExecutionBlockProof {
					anchor_block_hash: H256::repeat_byte(1),
					target_to_anchor_header_chain: Default::default(),
				},
				account_proof: BoundedVec::default(),
				storage_proof: BoundedVec::default(),
				slots: vec![
					EthereumStorageSlotProof {
						slot: range_slot,
						value: Pallet::<T>::gateway_activity_locator_range_slot_value(
							u64::from(a),
							1,
							u64::from(a),
						),
						node_indexes: BoundedVec::default(),
					},
					EthereumStorageSlotProof {
						slot: root_slot,
						value: H256::from_slice(activity_root.as_slice()),
						node_indexes: BoundedVec::default(),
					},
					EthereumStorageSlotProof {
						slot: H256::zero(),
						value: H256::from_slice(
							&(alloy_primitives::U256::from(a) << 160usize).to_be_bytes::<32>(),
						),
						node_indexes: BoundedVec::default(),
					},
				]
				.try_into()
				.map_err(|_| BenchmarkError::Stop("benchmark slots exceeded proof bound"))?,
			},
			activity_logs: activity_logs
				.try_into()
				.map_err(|_| BenchmarkError::Stop("benchmark log data exceeded byte budget"))?,
		};

		#[extrinsic_call]
		prove_gateway_activity_storage(
			RawOrigin::Signed(caller),
			BENCHMARK_DESTINATION_CHAIN,
			0,
			proof,
		);

		assert_eq!(
			GatewayStateBySourceChain::<T>::get(BENCHMARK_DESTINATION_CHAIN)
				.expect("gateway state should be written")
				.gateway_activity_nonce,
			u64::from(a),
		);
		assert_eq!(
			TransferOutById::<T>::iter().count(),
			T::MaxPendingTransferOutsPerDestinationChain::get() as usize,
		);
		assert_eq!(
			NonTerminalTransferOutCountByDestinationChain::<T>::get(BENCHMARK_DESTINATION_CHAIN),
			T::MaxPendingTransferOutsPerDestinationChain::get(),
		);
		Ok(())
	}

	#[benchmark]
	fn prove_gateway_purchase(a: Linear<1, 96>) -> Result<(), BenchmarkError> {
		assert_eq!(
			T::MaxReceiptProofsPerExtrinsic::get() * T::MaxActivitiesPerReceiptProof::get(),
			96
		);
		reset_crosschain_benchmark_state();
		let caller: T::AccountId = whitelisted_caller();
		let incoming_amount = 1_000_000_000u128;
		let initial_circulation = incoming_amount * u128::from(a);
		seed_gateway_activity_transfers::<T>(a.saturating_add(1), initial_circulation)?;

		let logs = (0..a)
			.map(|index| {
				let recipient: T::AccountId = account("crosschain-transfer-recipient", index, 0);
				EthereumReceiptLog {
					transaction_index: 0,
					event_log: purchase_activity_log(transfer_to_argon_started_log(
						h160(0x21),
						h160(0x11),
						h160(0x31),
						incoming_amount,
						<[u8; 32]>::from(recipient),
						u64::from(index) + 1,
						0,
						initial_circulation - incoming_amount * u128::from(index + 1),
						0,
					)),
				}
			})
			.collect::<Vec<_>>();
		// Spread the activities across as many blocks as the proof permits. A sparse batch
		// still scans the full pending queue once per source block before the final expiry.
		let block_count = a.min(T::MaxReceiptProofsPerExtrinsic::get());
		let proof_blocks = (0..block_count)
			.map(|index| {
				let first = (index * a / block_count) as usize;
				let end = ((index + 1) * a / block_count) as usize;
				GatewayActivityReceiptProofBlock::<T> {
					target_block_number: end as u64,
					receipt_proof: dummy_receipt_proof(),
					receipt_logs: logs[first..end].to_vec().try_into().expect("bounded chunk"),
				}
			})
			.collect::<Vec<_>>();
		let proof_batch = GatewayActivityReceiptProofBatch::<T> {
			execution_block_proof: dummy_execution_block_proof(),
			blocks: proof_blocks.try_into().map_err(|_| {
				BenchmarkError::Stop("benchmark proof blocks exceeded pallet bound")
			})?,
		};
		#[extrinsic_call]
		prove_gateway_activity(
			RawOrigin::Signed(caller),
			BENCHMARK_DESTINATION_CHAIN,
			0,
			proof_batch,
		);

		assert_eq!(
			GatewayStateBySourceChain::<T>::get(BENCHMARK_DESTINATION_CHAIN)
				.expect("gateway state should be written")
				.gateway_activity_nonce,
			u64::from(a)
		);
		assert_eq!(
			TransferOutById::<T>::iter().count(),
			T::MaxPendingTransferOutsPerDestinationChain::get() as usize,
		);
		Ok(())
	}

	#[benchmark]
	fn prove_gateway_purchase_storage(
		a: Linear<1, PROVE_GATEWAY_ACTIVITY_STORAGE_BENCH_RANGE_END>,
	) -> Result<(), BenchmarkError> {
		assert_eq!(
			T::MaxActivitiesPerGatewayProof::get(),
			PROVE_GATEWAY_ACTIVITY_STORAGE_BENCH_RANGE_END,
			"storage benchmark range must cover the runtime activity bound",
		);
		reset_crosschain_benchmark_state();
		let caller: T::AccountId = whitelisted_caller();
		let incoming_amount = 1_000_000_000u128;
		let initial_argon_circulation = incoming_amount.saturating_mul(u128::from(a));
		seed_gateway_activity_transfers::<T>(a.saturating_add(1), initial_argon_circulation)?;

		let activity_logs: BoundedVec<EthereumLog, T::MaxActivitiesPerGatewayProof> = (0..a)
			.map(|index| {
				let recipient: T::AccountId = account("crosschain-transfer-recipient", index, 0);
				purchase_activity_log(transfer_to_argon_started_log(
					h160(0x21),
					h160(0x11),
					h160(0x31),
					incoming_amount,
					<[u8; 32]>::from(recipient),
					u64::from(index).saturating_add(1),
					0,
					initial_argon_circulation.saturating_sub(
						incoming_amount.saturating_mul(u128::from(index).saturating_add(1)),
					),
					0,
				))
			})
			.collect::<Vec<_>>()
			.try_into()
			.map_err(|_| BenchmarkError::Stop("benchmark activities exceeded pallet bound"))?;
		let chain_config = benchmark_chain_config(0x21);
		let activity_root_seed = H256::repeat_byte(0x42);
		let mut activity_root = B256::from(activity_root_seed.0);
		for activity_log in &activity_logs {
			let decoded_activity =
				Pallet::<T>::decode_evm_gateway_activity(&chain_config, activity_log)
					.map_err(|_| BenchmarkError::Stop("failed to decode benchmark activity"))?;
			activity_root = ethereum_contracts::append_activity_root(
				activity_root,
				B256::from(decoded_activity.leaf_hash(&chain_config).0),
			);
		}
		let locator_index = 1;
		let (range_slot, root_slot) = Pallet::<T>::gateway_activity_locator_slots(locator_index);
		let proof = GatewayActivityStorageProof::<T::MaxActivitiesPerGatewayProof> {
			locator_index,
			activity_root_seed,
			storage_proof: EthereumAccountStorageProof {
				execution_block_proof: argon_primitives::EthereumExecutionBlockProof {
					anchor_block_hash: H256::repeat_byte(1),
					target_to_anchor_header_chain: Default::default(),
				},
				account_proof: BoundedVec::default(),
				storage_proof: BoundedVec::default(),
				slots: vec![
					EthereumStorageSlotProof {
						slot: range_slot,
						value: Pallet::<T>::gateway_activity_locator_range_slot_value(
							u64::from(a),
							1,
							u64::from(a),
						),
						node_indexes: BoundedVec::default(),
					},
					EthereumStorageSlotProof {
						slot: root_slot,
						value: H256::from_slice(activity_root.as_slice()),
						node_indexes: BoundedVec::default(),
					},
					EthereumStorageSlotProof {
						slot: H256::zero(),
						value: H256::from_slice(
							&(alloy_primitives::U256::from(a) << 160usize).to_be_bytes::<32>(),
						),
						node_indexes: BoundedVec::default(),
					},
				]
				.try_into()
				.map_err(|_| BenchmarkError::Stop("benchmark slots exceeded proof bound"))?,
			},
			activity_logs: activity_logs
				.try_into()
				.map_err(|_| BenchmarkError::Stop("benchmark log data exceeded byte budget"))?,
		};

		#[extrinsic_call]
		prove_gateway_activity_storage(
			RawOrigin::Signed(caller),
			BENCHMARK_DESTINATION_CHAIN,
			0,
			proof,
		);

		assert_eq!(
			GatewayStateBySourceChain::<T>::get(BENCHMARK_DESTINATION_CHAIN)
				.expect("gateway state should be written")
				.gateway_activity_nonce,
			u64::from(a),
		);
		assert_eq!(
			TransferOutById::<T>::iter().count(),
			T::MaxPendingTransferOutsPerDestinationChain::get() as usize,
		);
		assert_eq!(
			NonTerminalTransferOutCountByDestinationChain::<T>::get(BENCHMARK_DESTINATION_CHAIN),
			T::MaxPendingTransferOutsPerDestinationChain::get(),
		);
		Ok(())
	}

	#[benchmark]
	fn schedule_global_issuance_council_rotation() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		seed_pending_transfer_quote_counts::<T>(
			T::MaxPendingTransferOutsPerDestinationChain::get(),
		)?;
		seed_chain_config::<T>(0x21);
		let (active_council, _) = benchmark_max_council_signer_rotation::<T>()?;
		let active_council_hash = Pallet::<T>::hash_global_issuance_council(&active_council);
		CurrentTransferOutMicrogonsPerArgonotByDestinationChain::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			active_council.epoch_microgons_per_argonot,
		);
		GlobalIssuanceCouncilByHash::<T>::insert(active_council_hash, active_council);
		ActiveGlobalIssuanceCouncilByDestinationChain::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			active_council_hash,
		);
		NextCouncilRotationFrameByDestinationChain::<T>::insert(BENCHMARK_DESTINATION_CHAIN, 1);

		#[block]
		{
			Pallet::<T>::schedule_global_issuance_council_rotation(BENCHMARK_DESTINATION_CHAIN, 1)
				.map_err(|_| {
					BenchmarkError::Stop("failed to schedule benchmark council rotation")
				})?;
		}

		assert_eq!(
			NextCouncilApprovalQueueNonceByDestinationChain::<T>::get(BENCHMARK_DESTINATION_CHAIN,),
			1,
		);
		Ok(())
	}

	#[benchmark]
	fn activate_global_issuance_council_signers() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		let (_, council) = benchmark_max_council_signer_rotation::<T>()?;

		#[block]
		{
			Pallet::<T>::activate_global_issuance_council_signers(
				BENCHMARK_DESTINATION_CHAIN,
				&council,
			);
		}

		Ok(())
	}

	#[benchmark]
	fn transfer_out() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		let council_account: T::AccountId = account("transfer-council", 0, 0);
		let caller: T::AccountId = whitelisted_caller();

		seed_chain_config::<T>(0x21);
		seed_benchmark_vault::<T>(&council_account, 5, 50_000u128);
		let _ = seed_active_council::<T>(&council_account, benchmark_signer(6), 50_000u128.into())?;
		T::NativeCurrency::mint_into(&caller, 1_000_000u128.into())
			.map_err(|_| BenchmarkError::Stop("failed to fund benchmark transfer sender"))?;
		let pending = T::MaxPendingTransferOutsPerDestinationChain::get().saturating_sub(1);
		seed_pending_transfer_quote_counts::<T>(pending)?;
		NonTerminalTransferOutCountByDestinationChain::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			pending,
		);

		#[extrinsic_call]
		transfer_out(
			RawOrigin::Signed(caller.clone()),
			BENCHMARK_DESTINATION_CHAIN,
			AssetKind::Argon,
			h160(0x44),
			20_000u128.into(),
		);

		assert_eq!(
			NonTerminalTransferOutCountByDestinationChain::<T>::get(BENCHMARK_DESTINATION_CHAIN),
			pending + 1,
		);
		Ok(())
	}

	#[benchmark]
	fn collateralize_transfer() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		let council_account: T::AccountId = account("collateral-council", 0, 0);
		let authority_account: T::AccountId = whitelisted_caller();
		let user: T::AccountId = account("collateral-user", 0, 0);
		let authority_signer = benchmark_signer(8);

		seed_chain_config::<T>(0x21);
		seed_benchmark_vault::<T>(&council_account, 6, 50_000u128);
		let _ = seed_active_council::<T>(&council_account, benchmark_signer(7), 50_000u128.into())?;
		seed_active_minting_authority::<T>(
			authority_account.clone(),
			authority_signer,
			1,
			30_000u128.into(),
		)?;
		T::NativeCurrency::mint_into(&user, 1_000_000u128.into())
			.map_err(|_| BenchmarkError::Stop("failed to fund benchmark transfer sender"))?;
		Pallet::<T>::do_transfer_out(
			user,
			BENCHMARK_DESTINATION_CHAIN,
			AssetKind::Argon,
			h160(0x45),
			20_000u128.into(),
		)
		.map_err(|_| BenchmarkError::Stop("failed to seed benchmark transfer"))?;
		let transfer_id = TransferOutById::<T>::iter_keys()
			.next()
			.ok_or(BenchmarkError::Stop("benchmark transfer id missing"))?;
		let signature = benchmark_transfer_collateral_signature::<T>(
			authority_signer,
			transfer_id,
			20_000u128.into(),
			T::Balance::default(),
		)?;

		#[extrinsic_call]
		collateralize_transfer(
			RawOrigin::Signed(authority_account),
			transfer_id,
			signature,
			20_000u128.into(),
			T::Balance::default(),
		);

		assert_eq!(
			TransferOutById::<T>::get(transfer_id)
				.ok_or(BenchmarkError::Stop("benchmark transfer missing after collateralize"))?
				.state,
			crate::transfer_out::TransferOutState::Ready,
		);
		Ok(())
	}

	#[benchmark]
	fn deactivate_minting_authority() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		let caller: T::AccountId = whitelisted_caller();
		let authority_signer = benchmark_signer(10);

		seed_chain_config::<T>(0x21);
		seed_benchmark_vault::<T>(&caller, 7, 50_000u128);
		seed_active_council::<T>(&caller, benchmark_signer(9), 50_000u128.into())?;
		seed_active_minting_authority::<T>(caller.clone(), authority_signer, 1, 20_000u128.into())?;

		#[extrinsic_call]
		deactivate_minting_authority(RawOrigin::Signed(caller.clone()), authority_signer);

		assert_eq!(
			MintingAuthoritiesBySigner::<T>::get(authority_signer)
				.ok_or(BenchmarkError::Stop("authority missing after deactivation"))?
				.state,
			MintingAuthorityState::Deactivating,
		);
		Ok(())
	}

	#[benchmark(extra)]
	fn refund_transfer_with_shared_authorities() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		seed_gateway_activity_transfers::<T>(1, T::NativeCurrency::minimum_balance().into())?;

		let id = TransferOutById::<T>::iter_keys()
			.last()
			.ok_or(BenchmarkError::Stop("missing cleanup request"))?;
		let mut cleanup_operations = 0;

		#[block]
		{
			cleanup_operations += with_storage_layer(|| {
				Pallet::<T>::cancel_transfer_out_from_gateway(BENCHMARK_DESTINATION_CHAIN, id)
			})
			.map_err(|_| BenchmarkError::Stop("shared-authority expiry failed"))?;
		}

		assert_eq!(cleanup_operations, 1);
		let remaining = T::MaxPendingTransferOutsPerDestinationChain::get() - 1;
		assert_eq!(TransferOutById::<T>::iter().count(), remaining as usize);
		let increment: u128 = T::MinTransferCollateralIncrement::get().into();
		let reserved = T::Balance::from(increment * u128::from(remaining));
		assert!(MintingAuthoritiesBySigner::<T>::iter_values().all(|authority| {
			authority.active_pending_transfer_ids.len() == remaining as usize &&
				authority.pending_reserved_micronot_collateral == reserved
		}));
		Ok(())
	}

	#[benchmark(extra)]
	fn refund_transfer_with_distinct_authorities() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		seed_gateway_activity_transfers::<T>(1, T::NativeCurrency::minimum_balance().into())?;
		for signer in MintingAuthoritiesBySigner::<T>::iter_keys().collect::<Vec<_>>() {
			MintingAuthoritiesBySigner::<T>::remove(signer);
		}

		// There is no global authority cap. Each request may reserve a disjoint set, which
		// maximizes distinct storage keys rather than repeated reads of shared authority rows.
		for (transfer_index, (id, mut transfer)) in
			TransferOutById::<T>::iter().collect::<Vec<_>>().into_iter().enumerate()
		{
			let mut collateral = BoundedBTreeMap::new();
			for (authority_index, reservation) in
				transfer.minting_authority_collateral_by_signer.values().enumerate()
			{
				let index =
					transfer_index as u32 * T::MaxCouncilMembers::get() + authority_index as u32;
				let mut signer = [0x81u8; 20];
				signer[16..].copy_from_slice(&index.to_be_bytes());
				let signer = H160::from(signer);
				let owner: T::AccountId = account("distinct-expiry-authority", index, 0);
				seed_active_minting_authority::<T>(
					owner,
					signer,
					1,
					reservation.microgon_collateral,
				)?;
				MintingAuthoritiesBySigner::<T>::mutate(signer, |entry| {
					let authority = entry.as_mut().unwrap();
					authority.gateway_remaining_micronot_collateral =
						reservation.micronot_collateral;
					authority.pending_reserved_microgon_collateral =
						reservation.microgon_collateral;
					authority.pending_reserved_micronot_collateral =
						reservation.micronot_collateral;
					authority.active_pending_transfer_ids.try_push(id).unwrap();
				});
				collateral.try_insert(signer, reservation.clone()).unwrap();
			}
			transfer.minting_authority_collateral_by_signer = collateral;
			TransferOutById::<T>::insert(id, transfer);
		}

		assert_eq!(
			MintingAuthoritiesBySigner::<T>::iter_values()
				.filter(|authority| authority.pending_reserved_micronot_collateral !=
					T::Balance::default())
				.count(),
			(T::MaxPendingTransferOutsPerDestinationChain::get() * T::MaxCouncilMembers::get())
				as usize,
		);

		let id = TransferOutById::<T>::iter_keys()
			.last()
			.ok_or(BenchmarkError::Stop("missing cleanup request"))?;
		let mut cleanup_operations = 0;

		#[block]
		{
			cleanup_operations += with_storage_layer(|| {
				Pallet::<T>::cancel_transfer_out_from_gateway(BENCHMARK_DESTINATION_CHAIN, id)
			})
			.map_err(|_| BenchmarkError::Stop("distinct-authority expiry failed"))?;
		}

		assert_eq!(cleanup_operations, 1);
		assert_eq!(
			TransferOutById::<T>::iter().count(),
			(T::MaxPendingTransferOutsPerDestinationChain::get() - 1) as usize
		);
		assert_eq!(
			MintingAuthoritiesBySigner::<T>::iter_values()
				.filter(|authority| authority.active_pending_transfer_ids.is_empty() &&
					authority.pending_reserved_micronot_collateral == T::Balance::default())
				.count(),
			T::MaxCouncilMembers::get() as usize
		);
		Ok(())
	}

	#[benchmark]
	fn count_expiring_transfers(
		n: Linear<1, { T::MaxReceiptProofsPerExtrinsic::get() + 1 }>,
	) -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		seed_gateway_activity_transfers::<T>(1, T::NativeCurrency::minimum_balance().into())?;

		let mut count = 0;
		#[block]
		{
			for _ in 0..n {
				count += Pallet::<T>::count_expiring_transfers(BENCHMARK_DESTINATION_CHAIN, 1);
			}
		}

		assert_eq!(count, n * T::MaxPendingTransferOutsPerDestinationChain::get());
		Ok(())
	}

	#[benchmark]
	fn provider_is_crosschain_activated() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		seed_chain_config::<T>(0x21);

		#[block]
		{
			assert!(
				<CrosschainTransferPallet<T> as CrosschainTransferProvider<T::AccountId>>::is_crosschain_activated()
			);
		}

		Ok(())
	}

	#[benchmark]
	fn provider_account_uniswap_argon_transfers_in_amount() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		let account_id: T::AccountId = account("crosschain-transfer-account", 0, 0);
		TransferTotalsByAccount::<T>::insert(
			&account_id,
			AccountTransferTotals {
				microgons_in: T::Balance::from(1u128),
				argon_transfers_in_count: 1,
				..Default::default()
			},
		);

		#[block]
		{
			assert!(
				<CrosschainTransferPallet<T> as CrosschainTransferProvider<T::AccountId>>::account_transfer_totals(&account_id).microgons_in > 0u128.into()
			);
		}

		Ok(())
	}

	#[benchmark]
	fn provider_has_overdue_collect_blocker() -> Result<(), BenchmarkError> {
		reset_crosschain_benchmark_state();
		let caller: T::AccountId = account("overdue-council-member", 0, 0);
		seed_chain_config::<T>(0x21);
		let council_hash =
			seed_active_council::<T>(&caller, benchmark_signer(11), 50_000u128.into())?;
		CouncilApprovalCursorByDestinationChainAndAccountId::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			&caller,
			0,
		);
		let mut entry = benchmark_activation_queue_entry::<T>(
			council_hash,
			1,
			H256::zero(),
			H160::repeat_byte(12),
		)?;
		entry.due_frame_id = 1;
		CouncilApprovalQueueByDestinationChainAndNonce::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			1,
			entry,
		);
		set_benchmark_mining_clock(BenchmarkMiningClock {
			current_frame_id: 1,
			current_tick: 1,
			did_start_new_frame: true,
		});

		#[block]
		{
			assert!(
				<CrosschainTransferPallet<T> as CollectBlockerProvider<T::AccountId>>::has_overdue_collect_blocker(&caller)
			);
		}

		Ok(())
	}

	fn benchmark_max_council_signer_rotation<T: Config>(
	) -> Result<(GlobalIssuanceCouncil<T>, GlobalIssuanceCouncil<T>), BenchmarkError>
	where
		T::AccountId: From<[u8; 32]> + Ord,
	{
		let mut active_members = BoundedBTreeMap::new();
		let mut next_members = BoundedBTreeMap::new();
		let weight: T::Balance = 1u128.into();

		for member_index in 0..T::MaxCouncilMembers::get() {
			let account_id: T::AccountId = account("council-signer-rotation", member_index, 0);
			let mut current_signer_bytes = [0u8; 20];
			current_signer_bytes[16..]
				.copy_from_slice(&member_index.saturating_add(1).to_be_bytes());
			let current_signer = H160::from_slice(&current_signer_bytes);
			let mut next_signer_bytes = [0u8; 20];
			next_signer_bytes[16..]
				.copy_from_slice(&member_index.saturating_add(1_001).to_be_bytes());
			let next_signer = H160::from_slice(&next_signer_bytes);

			CouncilSignerByDestinationChainAndAccountId::<T>::insert(
				BENCHMARK_DESTINATION_CHAIN,
				&account_id,
				current_signer,
			);
			PendingCouncilSignerByDestinationChainAndAccountId::<T>::insert(
				BENCHMARK_DESTINATION_CHAIN,
				&account_id,
				next_signer,
			);
			active_members
				.try_insert(
					current_signer,
					GlobalIssuanceCouncilMember::<T> {
						account_id: account_id.clone(),
						signer: current_signer,
						weight,
					},
				)
				.map_err(|_| {
					BenchmarkError::Stop("benchmark active council exceeded runtime bound")
				})?;
			next_members
				.try_insert(
					next_signer,
					GlobalIssuanceCouncilMember::<T> { account_id, signer: next_signer, weight },
				)
				.map_err(|_| {
					BenchmarkError::Stop("benchmark next council exceeded runtime bound")
				})?;
		}

		let total_weight: T::Balance = u128::from(T::MaxCouncilMembers::get()).into();
		let epoch_microgons_per_argonot = argon_primitives::MICROGONS_PER_ARGON.into();
		Ok((
			GlobalIssuanceCouncil::<T> {
				version: 1,
				inflation_percent_since_launch: 0,
				epoch_microgons_per_argonot,
				members: active_members,
				total_weight,
			},
			GlobalIssuanceCouncil::<T> {
				version: 1,
				inflation_percent_since_launch: 0,
				epoch_microgons_per_argonot,
				members: next_members,
				total_weight,
			},
		))
	}

	impl_benchmark_test_suite!(
		CrosschainTransferPallet,
		crate::mock::new_test_ext(),
		crate::mock::Test
	);
}

fn seed_gateway_activity_transfers<T: Config>(
	last_activity_block: u32,
	initial_argon_circulation: u128,
) -> Result<(), BenchmarkError>
where
	T::AccountId: From<[u8; 32]> + Ord,
	[u8; 32]: From<T::AccountId>,
{
	let council_account: T::AccountId = account("prove-gateway-council", 0, 0);
	let burn_account = CrosschainTransferPallet::<T>::burn_account(BENCHMARK_DESTINATION_CHAIN);
	let max_transfers = T::MaxPendingTransferOutsPerDestinationChain::get();
	let increment: u128 = T::MinTransferCollateralIncrement::get().into();
	let attached_collateral_u128 = increment * u128::from(T::MaxCouncilMembers::get());
	let transfer_amount_u128 = attached_collateral_u128 * 2;
	let transfer_amount: T::Balance = transfer_amount_u128.into();
	let authority_collateral: T::Balance =
		increment.saturating_mul(u128::from(max_transfers)).into();

	seed_chain_config::<T>(0x21);
	seed_benchmark_vault::<T>(&council_account, 8, 50_000u128);
	let _ = seed_active_council::<T>(&council_account, benchmark_signer(7), 50_000u128.into())?;
	T::NativeCurrency::mint_into(&burn_account, initial_argon_circulation.into())
		.map_err(|_| BenchmarkError::Stop("failed to fund benchmark burn account"))?;

	// Keep the queue alive until its expiry block. ARGONOT refunds also exercise Ownership
	// account storage, in addition to the System accounts used by ARGON refunds.
	for transfer_index in 0..max_transfers {
		let quote: T::Balance = argon_primitives::MICROGONS_PER_ARGON
			.saturating_sub(u128::from(transfer_index))
			.into();
		TransferOutQuoteMicrogonsPerArgonotByDestinationChain::<T>::insert(
			BENCHMARK_DESTINATION_CHAIN,
			quote,
		);
		let user: T::AccountId = account("prove-gateway-expired-user", transfer_index, 0);
		T::NativeCurrency::mint_into(&user, transfer_amount_u128.saturating_add(100_000).into())
			.map_err(|_| BenchmarkError::Stop("failed to fund benchmark expired transfer user"))?;
		T::OwnershipCurrency::mint_into(&user, transfer_amount_u128.saturating_add(100_000).into())
			.map_err(|_| BenchmarkError::Stop("failed to fund benchmark ARGONOT transfer"))?;
		Pallet::<T>::do_transfer_out(
			user.clone(),
			BENCHMARK_DESTINATION_CHAIN,
			AssetKind::Argonot,
			h160(0x45),
			transfer_amount,
		)
		.map_err(|_| BenchmarkError::Stop("failed to seed benchmark expired transfer"))?;
	}
	// Every request can reserve collateral from every authority. Fill both dimensions so
	// proof execution measures the complete expiry refund, including repeated authority updates.
	let ids = TransferOutById::<T>::iter_keys().collect::<Vec<_>>();
	let first = *ids.first().ok_or(BenchmarkError::Stop("missing expiry request"))?;
	for index in 0..T::MaxCouncilMembers::get() {
		let owner: T::AccountId = account("expiry-authority", index, 0);
		let mut signer = [0x80u8; 20];
		signer[16..].copy_from_slice(&index.to_be_bytes());
		let signer = H160::from(signer);
		seed_active_minting_authority::<T>(owner.clone(), signer, 1, T::Balance::default())?;
		MintingAuthoritiesBySigner::<T>::mutate(signer, |entry| {
			entry.as_mut().unwrap().gateway_remaining_micronot_collateral = authority_collateral;
		});
		let signature = benchmark_transfer_collateral_signature::<T>(
			signer,
			first,
			T::Balance::default(),
			increment.into(),
		)?;
		Pallet::<T>::do_collateralize_transfer(
			owner,
			first,
			signature,
			T::Balance::default(),
			increment.into(),
		)
		.map_err(|_| BenchmarkError::Stop("failed to seed full expiry collateral"))?;
	}
	let collateral = TransferOutById::<T>::get(first)
		.ok_or(BenchmarkError::Stop("missing collateralized expiry request"))?
		.minting_authority_collateral_by_signer;
	for (signer, mut authority) in MintingAuthoritiesBySigner::<T>::iter().collect::<Vec<_>>() {
		authority.pending_reserved_micronot_collateral = authority_collateral;
		authority.active_pending_transfer_ids = ids
			.clone()
			.try_into()
			.map_err(|_| BenchmarkError::Stop("expiry request list exceeded authority bound"))?;
		MintingAuthoritiesBySigner::<T>::insert(signer, authority);
	}
	for id in ids {
		TransferOutById::<T>::mutate(id, |entry| {
			let transfer = entry.as_mut().unwrap();
			transfer.minting_authority_collateral_by_signer = collateral.clone();
			transfer.total_attached_collateral = attached_collateral_u128.into();
			transfer.valid_until_ethereum_block = u64::from(last_activity_block.saturating_sub(1));
		});
	}
	PendingCollateralizationRequestsByChain::<T>::mutate(BENCHMARK_DESTINATION_CHAIN, |requests| {
		for request in requests {
			request.remaining_collateral = attached_collateral_u128.into();
			let tip: u128 = Pallet::<T>::transfer_out_tip(transfer_amount).into();
			request.remaining_minting_authority_tip = (tip / 2).into();
		}
	});

	Ok(())
}

fn reset_crosschain_benchmark_state() {
	reset_benchmark_mining_clock();
	reset_benchmark_bitcoin_vault_provider_state();
	reset_benchmark_price_provider_state();
	set_benchmark_price_provider_state(BenchmarkPriceProviderState::default());
	set_benchmark_mining_clock(BenchmarkMiningClock::default());
}

fn seed_pending_transfer_quote_counts<T: Config>(count: u32) -> Result<(), BenchmarkError> {
	let mut quotes = BoundedBTreeMap::new();
	for index in 0..count {
		quotes
			.try_insert(T::Balance::from(u128::from(index) + 1), 1)
			.map_err(|_| BenchmarkError::Stop("benchmark quote count exceeded runtime bound"))?;
	}
	PendingTransferOutQuoteCountsByDestinationChain::<T>::insert(
		BENCHMARK_DESTINATION_CHAIN,
		quotes,
	);
	Ok(())
}

fn benchmark_chain_config(gateway_byte: u8) -> ChainConfig {
	ChainConfig::Evm {
		chain_id: 1,
		gateway: h160(gateway_byte),
		argon_token: h160(0x31),
		argonot_token: h160(0x32),
	}
}

fn benchmark_vault_terms<T: Config>() -> VaultTerms<T::Balance> {
	VaultTerms { bitcoin_annual_percent_rate: FixedU128::one(), bitcoin_base_fee: 1u128.into() }
}

fn seed_benchmark_vault<T: Config>(operator: &T::AccountId, vault_id: VaultId, securitization: u128)
where
	T::AccountId: Ord + Into<[u8; 32]>,
{
	let mut state = BenchmarkBitcoinVaultProviderState::<T::AccountId, T::Balance>::default();
	state.vaults.insert(
		vault_id,
		Vault::<T::AccountId, T::Balance> {
			operator_account_id: operator.clone(),
			delegate_account_id: None,
			securitization: securitization.into(),
			securitization_target: securitization.into(),
			securitization_locked: securitization.into(),
			flexible_securitization_locked: T::Balance::default(),
			reserved_securitization_space: T::Balance::default(),
			securitization_pending_activation: T::Balance::default(),
			total_satoshis: 0,
			securitized_satoshis: 0,
			securitization_release_schedule: BoundedBTreeMap::new(),
			committed_microgons: T::Balance::zero(),
			is_closed: false,
			terms: benchmark_vault_terms::<T>(),
			pending_terms: None,
			opened_tick: 0,
		},
	);
	set_benchmark_bitcoin_vault_provider_state(state);

	#[cfg(test)]
	{
		crate::mock::register_vault_operator(
			sp_runtime::AccountId32::new(operator.clone().into()),
			vault_id,
			securitization,
		);
	}
}

fn seed_chain_config<T: Config>(gateway_byte: u8) {
	ChainConfigBySourceChain::<T>::insert(
		BENCHMARK_DESTINATION_CHAIN,
		benchmark_chain_config(gateway_byte),
	);
}

fn seed_activation_repayment_pricing<T: Config>() {
	MintingAuthorityActivationRepaymentPricingByDestinationChain::<T>::insert(
		BENCHMARK_DESTINATION_CHAIN,
		MintingAuthorityActivationRepaymentPricing::<T> {
			activation_gas_cost: 100_000,
			signature_gas_cost: 50_000,
			estimated_wei_per_gas: 1_000_000_000,
			estimated_microgons_per_eth: 1_000_000u128.into(),
		},
	);
}

fn benchmark_signer(seed_byte: u8) -> H160 {
	H160::repeat_byte(seed_byte)
}

fn benchmark_council_signer_registration_signature<T: Config>(
	signer: H160,
	_account_id: &T::AccountId,
) -> KeccakSignature {
	benchmark_personal_signature(signer)
}

fn benchmark_minting_authority_registration_signature<T: Config>(
	signer: H160,
	_account_id: &T::AccountId,
) -> KeccakSignature {
	benchmark_personal_signature(signer)
}

fn seed_active_council<T: Config>(
	account_id: &T::AccountId,
	signer: H160,
	weight: T::Balance,
) -> Result<H256, BenchmarkError> {
	let (council_hash, council) = benchmark_council(
		account_id,
		signer,
		weight,
		argon_primitives::MICROGONS_PER_ARGON.into(),
	)?;
	GlobalIssuanceCouncilByHash::<T>::insert(council_hash, council);
	ActiveGlobalIssuanceCouncilByDestinationChain::<T>::insert(
		BENCHMARK_DESTINATION_CHAIN,
		council_hash,
	);
	let current_transfer_out_rate: T::Balance = argon_primitives::MICROGONS_PER_ARGON.into();
	CurrentTransferOutMicrogonsPerArgonotByDestinationChain::<T>::insert(
		BENCHMARK_DESTINATION_CHAIN,
		current_transfer_out_rate,
	);
	CouncilSignerByDestinationChainAndAccountId::<T>::insert(
		BENCHMARK_DESTINATION_CHAIN,
		account_id,
		signer,
	);
	Ok(council_hash)
}

fn benchmark_council<T: Config>(
	account_id: &T::AccountId,
	signer: H160,
	weight: T::Balance,
	epoch_microgons_per_argonot: T::Balance,
) -> Result<(H256, GlobalIssuanceCouncil<T>), BenchmarkError> {
	let mut members = BoundedBTreeMap::new();
	let _ = members
		.try_insert(
			signer,
			GlobalIssuanceCouncilMember::<T> { account_id: account_id.clone(), signer, weight },
		)
		.map_err(|_| BenchmarkError::Stop("benchmark council members exceeded runtime bound"))?;
	let council = GlobalIssuanceCouncil::<T> {
		version: 1,
		inflation_percent_since_launch: 0,
		epoch_microgons_per_argonot,
		total_weight: weight,
		members,
	};
	let council_hash = Pallet::<T>::hash_global_issuance_council(&council);

	Ok((council_hash, council))
}

fn seed_active_minting_authority<T: Config>(
	account_id: T::AccountId,
	destination_signing_key: H160,
	activation_approval_queue_nonce: CouncilApprovalQueueNonce,
	microgon_collateral: T::Balance,
) -> Result<(), BenchmarkError> {
	MintingAuthoritiesBySigner::<T>::insert(
		destination_signing_key,
		MintingAuthority::<T> {
			account_id,
			destination_chain: BENCHMARK_DESTINATION_CHAIN,
			destination_signing_key,
			state: MintingAuthorityState::Active,
			gateway_remaining_microgon_collateral: microgon_collateral,
			gateway_remaining_micronot_collateral: T::Balance::default(),
			pending_reserved_microgon_collateral: T::Balance::default(),
			pending_reserved_micronot_collateral: T::Balance::default(),
			active_pending_transfer_ids: BoundedVec::default(),
			activation_approval_queue_nonce,
			activation_base_repayment_quote: T::Balance::default(),
			activation_signature_repayment_quote: T::Balance::default(),
			deactivation_approval_queue_nonce: None,
		},
	);
	Ok(())
}

fn benchmark_activation_queue_entry<T: Config>(
	approving_council_hash: H256,
	queue_nonce: CouncilApprovalQueueNonce,
	previous_approval_hash: H256,
	destination_signing_key: H160,
) -> Result<CouncilApprovalQueueEntry<T>, BenchmarkError> {
	let target_payload_hash = Pallet::<T>::hash_activate_minting_authority(
		BENCHMARK_DESTINATION_CHAIN,
		10_000u128.into(),
		T::Balance::default(),
		destination_signing_key,
	)
	.map_err(|_| BenchmarkError::Stop("failed to hash benchmark activation target"))?;
	Ok(CouncilApprovalQueueEntry::<T> {
		approving_council_hash,
		target: CouncilApprovalTargetId::MintingAuthorityActivation(destination_signing_key),
		target_payload_hash,
		due_frame_id: queue_nonce.saturating_add(10),
		previous_approval_hash,
		approval_hash: H256::zero(),
		approved_total_weight: T::Balance::default(),
		signatures: BoundedBTreeMap::new(),
	})
}

fn benchmark_transfer_collateral_signature<T: Config>(
	signer: H160,
	transfer_id: H256,
	microgon_collateral: T::Balance,
	micronot_collateral: T::Balance,
) -> Result<KeccakSignature, BenchmarkError> {
	let transfer = TransferOutById::<T>::get(transfer_id)
		.ok_or(BenchmarkError::Stop("benchmark transfer missing for signature"))?;
	let (chain_id, gateway) = Pallet::<T>::evm_gateway_signature_domain(transfer.destination_chain)
		.map_err(|_| BenchmarkError::Stop("missing benchmark gateway signature domain"))?;
	let approval_hash = H256::from_slice(
		ethereum_contracts::hash_minting_authorization(
			chain_id,
			AlloyAddress::from_slice(gateway.as_bytes()),
			B256::from(
				Pallet::<T>::transfer_out_request_id(&transfer)
					.map_err(|_| BenchmarkError::Stop("failed to hash benchmark transfer id"))?
					.0,
			),
			microgon_collateral.into(),
			micronot_collateral.into(),
		)
		.as_slice(),
	);

	Ok(benchmark_evm_message_signature(approval_hash, signer))
}

fn benchmark_personal_signature(signer: H160) -> KeccakSignature {
	benchmark_keccak_message_signature(signer)
}

fn benchmark_evm_message_signature(_message_hash: H256, signer: H160) -> KeccakSignature {
	benchmark_keccak_message_signature(signer)
}

fn benchmark_keccak_message_signature(signer: H160) -> KeccakSignature {
	let mut bytes = [0u8; 65];
	bytes[..20].copy_from_slice(signer.as_bytes());
	KeccakSignature::from_raw(bytes)
}

#[allow(clippy::too_many_arguments, reason = "Mirrors the Ethereum event ABI")]
fn transfer_to_argon_started_log(
	gateway: H160,
	from: H160,
	token: H160,
	amount: u128,
	destination: [u8; 32],
	gateway_activity_nonce: GatewayActivityNonce,
	argon_approvals_nonce: ArgonApprovalsNonce,
	argon_circulation: u128,
	argonot_circulation: u128,
) -> EthereumLog {
	let mut data = Vec::with_capacity(192);
	data.extend_from_slice(&u64_word(amount as u64));
	data.extend_from_slice(&destination);
	data.extend_from_slice(&u64_word(gateway_activity_nonce));
	data.extend_from_slice(&u64_word(argon_approvals_nonce));
	data.extend_from_slice(&u64_word(argon_circulation as u64));
	data.extend_from_slice(&u64_word(argonot_circulation as u64));

	EthereumLog {
		address: gateway,
		topics: vec![
			H256::from_slice(TransferToArgonStarted::SIGNATURE_HASH.as_slice()),
			indexed_address_word(from),
			indexed_address_word(token),
		]
		.try_into()
		.expect("topics stay within Ethereum log topic bounds"),
		data: data.try_into().expect("burn event data stays within bounded log payload"),
	}
}

fn purchase_activity_log(log: EthereumLog) -> EthereumLog {
	use alloy_primitives::U256;
	use argon_primitives::{ethereum::LiquidRepayAuthorization, AccountId, Signature};
	use ethereum_contracts::{SwapPurchase, TransferToArgonFromSwapStarted};

	let transfer =
		TransferToArgonStarted::decode_raw_log_validate(log.topics.iter().map(|t| t.0), &log.data)
			.unwrap();
	let authorization =
		LiquidRepayAuthorization { ethereum_sender: H160::from_slice(transfer.from.as_slice()) };
	let message = authorization.signing_payload();

	#[cfg(test)]
	let (owner, signature) = {
		use polkadot_sdk::sp_core::{sr25519, Pair};

		let pair = sr25519::Pair::from_seed(&transfer.argonAccountId.0);
		(pair.public(), Signature::from(pair.sign(&message)))
	};
	#[cfg(not(test))]
	let (owner, signature) = {
		use alloc::format;
		use polkadot_sdk::sp_core::crypto::KeyTypeId;

		let key_type = KeyTypeId(*b"lrpy");
		let owner = sp_io::crypto::sr25519_generate(
			key_type,
			Some(format!("//liquid-repay-bench//{}", transfer.argonAccountId).into_bytes()),
		);
		let signature = Signature::from(
			sp_io::crypto::sr25519_sign(key_type, &owner, &message)
				.expect("benchmark signing key exists"),
		);
		(owner, signature)
	};
	assert!(authorization.verify(&signature, &AccountId::new(owner.0)));

	let purchase = TransferToArgonFromSwapStarted {
		purchase: SwapPurchase {
			repayLiquidId: 1,
			repaySignature: signature.encode().into(),
			timestamp: 1,
			buyer: transfer.from,
			argonAccountId: owner.0.into(),
			usdcToken: [0x41; 20].into(),
			usdcSpent: U256::from(transfer.amount * 9 / 10),
			argonBought: U256::from(transfer.amount) * U256::from(1_000_000_000_000u64),
			poolManager: [0x51; 20].into(),
			poolId: [0x61; 32].into(),
			sqrtPriceBeforeX96: alloy_primitives::U160::from(1u128 << 76),
			sqrtPriceAfterX96: alloy_primitives::U160::from(1u128 << 77),
		},
		token: transfer.token,
		amount: transfer.amount,
		gatewayState: transfer.gatewayState,
	};
	EthereumLog {
		address: log.address,
		topics: vec![H256::from_slice(TransferToArgonFromSwapStarted::SIGNATURE_HASH.as_slice())]
			.try_into()
			.unwrap(),
		data: purchase.encode_data().try_into().unwrap(),
	}
}

fn indexed_address_word(address: H160) -> H256 {
	let mut bytes = [0u8; 32];
	bytes[12..].copy_from_slice(address.as_bytes());
	H256::from(bytes)
}

fn u64_word(value: u64) -> [u8; 32] {
	let mut bytes = [0u8; 32];
	bytes[24..].copy_from_slice(&value.to_be_bytes());
	bytes
}

fn dummy_execution_block_proof() -> EthereumExecutionBlockProof {
	EthereumExecutionBlockProof {
		anchor_block_hash: H256::repeat_byte(1),
		target_to_anchor_header_chain: Vec::new()
			.try_into()
			.expect("empty header chain stays within bounds"),
	}
}

fn dummy_receipt_proof() -> EthereumCombinedReceiptProof {
	EthereumCombinedReceiptProof {
		nodes: vec![vec![1u8].try_into().expect("tiny receipt proof node stays within bounds")]
			.try_into()
			.expect("single-node receipt proof stays within bounds"),
		receipts: vec![EthereumReceiptProofReceipt {
			transaction_index: 0,
			node_indexes: vec![0u16]
				.try_into()
				.expect("single node index stays within bounded receipt proof refs"),
		}]
		.try_into()
		.expect("single receipt proof stays within bounded receipt count"),
	}
}

fn h160(byte: u8) -> H160 {
	H160::repeat_byte(byte)
}

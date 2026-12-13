pub(super) use super::*;
pub(super) use alloy_primitives::Address as AlloyAddress;
pub(super) use alloy_sol_types::SolEvent;
pub(super) use argon_ethereum_contracts::minting_gateway as ethereum_contracts;
pub(super) use argon_primitives::{
	AccountCommitmentsProvider, Balance, CallDispatcher, CallTxPoolKeyProvider,
	CallTxValidityProvider, CollectBlockerProvider, EthereumLog, GatewayTransferObserver,
};
pub(super) use frame_support::{
	assert_noop, assert_ok,
	dispatch::Pays,
	traits::{
		fungible::{Inspect, InspectHold, Mutate, MutateHold},
		tokens::{Fortitude, Precision, Preservation},
	},
};
pub(super) use pallet_prelude::{BoundedVec, H160, H256};
pub(super) use sp_core::{bounded_vec, ecdsa::KeccakPair, Pair};
pub(super) use sp_runtime::transaction_validity::{InvalidTransaction, TransactionValidityError};

pub(super) use super::mock::*;

#[test]
fn transfer_out_lifecycle_preserves_principal_notices_and_fee_holds() {
	use crate::gateway_activity::GatewayMintingAuthorityCollateral;
	use argon_primitives::CrosschainTransferProvider;
	use pallet_account_commitments::{
		CommitmentTerms, CommitmentsByDefaultAccount, HoldReason as CommitmentHoldReason,
		PendingWithdrawalsByTransferId, WithdrawableFundsByAccountAndMaturityFrame,
		WithdrawalNoticeSlotsByAccount, WithdrawalTransferId,
	};

	for asset in [AssetKind::Argon, AssetKind::Argonot] {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			ArgonotPriceInUsd::set(FixedU128::from_u32(2));
			let sender = account(70);
			let other_sender = account(71);
			let authority = account(69);
			let signing_key = activate_test_minting_authority(
				authority.clone(),
				44,
				100_000,
				&council_signing_pair(87),
				&council_signing_pair(88),
				40_000,
				40_000,
			);
			assert_ok!(Balances::mint_into(&sender, 25_000));
			assert_ok!(Ownership::mint_into(&sender, 25_000));
			assert_ok!(Balances::mint_into(&other_sender, 6_000));
			assert_ok!(Ownership::mint_into(&other_sender, 6_000));
			assert_ok!(AccountCommitments::activate(RuntimeOrigin::root()));
			assert_ok!(AccountCommitments::on_transfer_in(&sender, AssetKind::Argon, 100_000));
			let (argons, argonots, price) = match asset {
				AssetKind::Argon => (20_000, 0, 1),
				AssetKind::Argonot => (0, 20_000, 2),
			};
			assert_ok!(AccountCommitments::set_commitment(
				RuntimeOrigin::signed(sender.clone()),
				Some(CommitmentTerms { notice_frames: 30, exit_circulation: 1_000_000_000_000 }),
				argons,
				argonots,
			));
			let call = RuntimeCall::CrosschainTransfer(Call::transfer_out {
				destination_chain: SourceChain::Ethereum,
				asset,
				destination_account: h160(0x49),
				amount: 20_000,
			});
			let before = CommitmentsByDefaultAccount::<Test>::get(&sender);
			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			let burn_balance = match asset {
				AssetKind::Argon => Balances::balance(&burn_account),
				AssetKind::Argonot => Ownership::balance(&burn_account),
			};
			assert_ok!(AccountCommitments::dispatch(
				call.clone(),
				RuntimeOrigin::signed(sender.clone()),
				false
			));
			let id = transfer_out_id(&sender, 1);
			let transfer = TransferOutById::<Test>::get(id).unwrap();
			assert_eq!(
				transfer.microgons_per_argonot,
				CrosschainTransfer::transfer_out_quote_microgons_per_argonot(SourceChain::Ethereum)
					.unwrap()
			);
			assert_eq!(
				PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum),
				vec![PendingCollateralizationRequest::<Test> {
					transfer_id: id,
					remaining_collateral: 20_000,
					remaining_minting_authority_tip: 300
				}]
			);
			assert_eq!(
				NonTerminalTransferOutCountByDestinationChain::<Test>::get(SourceChain::Ethereum),
				1
			);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(&sender),
				AccountTransferTotals::default()
			);

			let pending =
				PendingWithdrawalsByTransferId::<Test>::get(WithdrawalTransferId::Gateway(id))
					.unwrap();
			assert_eq!(pending.funds_by_maturity_frame[0].1.amount, 20_000);
			assert_eq!(pending.value_in_microgons, 20_300 * price);
			assert_eq!(pending.additional_reserved_value_in_microgons, 300 * price);
			let reserved = CommitmentsByDefaultAccount::<Test>::get(&sender);
			assert_eq!(reserved.reserved_withdrawable_value_in_microgons, 20_300 * price);
			assert_eq!(reserved.transfer_out_value_in_microgons, 0);
			let notice_reason = CommitmentHoldReason::WithdrawableFunds.into();
			let fee_reason = HoldReason::TransferOutMintingAuthorityTip.into();
			match asset {
				AssetKind::Argon => {
					assert_eq!(Balances::balance(&burn_account), burn_balance + 20_000);
					assert_eq!(Balances::balance(&sender), 4_700);
					assert_eq!(Balances::balance_on_hold(&notice_reason, &sender), 0);
					assert_eq!(Balances::balance_on_hold(&fee_reason, &sender), 300);
				},
				AssetKind::Argonot => {
					assert_eq!(Ownership::balance(&burn_account), burn_balance + 20_000);
					assert_eq!(Ownership::balance(&sender), 4_700);
					assert_eq!(Ownership::balance_on_hold(&notice_reason, &sender), 0);
					assert_eq!(Ownership::balance_on_hold(&fee_reason, &sender), 300);
				},
			}

			// Refunding this request must leave another sender's in-flight principal and fee
			// intact.
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(other_sender.clone()),
				SourceChain::Ethereum,
				asset,
				h160(0x50),
				5_000,
			));
			let other_id = transfer_out_id(&other_sender, 1);
			assert_ok!(CrosschainTransfer::cancel_transfer_out_from_gateway(
				SourceChain::Ethereum,
				id
			));
			assert_ok!(CrosschainTransfer::cancel_transfer_out_from_gateway(
				SourceChain::Ethereum,
				id
			));
			assert_eq!(RefundedTransfers::get(), vec![id]);
			assert!(ReceivedTransfers::get().is_empty());
			assert!(!TransferOutById::<Test>::contains_key(id));
			assert_eq!(TransferOutById::<Test>::get(other_id).unwrap().amount, 5_000);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(&sender),
				AccountTransferTotals::default()
			);
			assert_eq!(
				CrosschainTransfer::account_transfer_totals(&other_sender),
				AccountTransferTotals::default()
			);
			assert_eq!(CommitmentsByDefaultAccount::<Test>::get(&sender), before);
			assert_eq!(
				WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(&sender, (asset, 1))
					.unwrap()
					.amount,
				20_000
			);
			assert_eq!(WithdrawalNoticeSlotsByAccount::<Test>::get(&sender), 1);
			match asset {
				AssetKind::Argon => {
					assert_eq!(Balances::balance(&burn_account), burn_balance + 5_000);
					assert_eq!(Balances::free_balance(&sender), 5_000);
					assert_eq!(Balances::balance_on_hold(&notice_reason, &sender), 20_000);
					assert_eq!(Balances::balance_on_hold(&fee_reason, &sender), 0);
					assert_eq!(Balances::balance_on_hold(&fee_reason, &other_sender), 75);
				},
				AssetKind::Argonot => {
					assert_eq!(Ownership::balance(&burn_account), burn_balance + 5_000);
					assert_eq!(Ownership::free_balance(&sender), 5_000);
					assert_eq!(Ownership::balance_on_hold(&notice_reason, &sender), 20_000);
					assert_eq!(Ownership::balance_on_hold(&fee_reason, &sender), 0);
					assert_eq!(Ownership::balance_on_hold(&fee_reason, &other_sender), 75);
				},
			}

			assert_ok!(AccountCommitments::dispatch(
				call,
				RuntimeOrigin::signed(sender.clone()),
				false
			));
			let id = transfer_out_id(&sender, 2);
			let authority_balance = match asset {
				AssetKind::Argon => Balances::free_balance(&authority),
				AssetKind::Argonot => Ownership::free_balance(&authority),
			};
			let (microgon_collateral, micronot_collateral) = match asset {
				AssetKind::Argon => (20_000, 0),
				AssetKind::Argonot => (0, 20_000),
			};
			assert_ok!(CrosschainTransfer::finalize_transfer_out_from_gateway(
				SourceChain::Ethereum,
				id,
				asset,
				20_000,
				vec![GatewayMintingAuthorityCollateral {
					signing_key,
					microgon_collateral,
					micronot_collateral
				}],
			));
			let settled = CommitmentsByDefaultAccount::<Test>::get(&sender);
			assert_eq!(settled.reserved_withdrawable_value_in_microgons, 0);
			assert_eq!(settled.transfer_out_value_in_microgons, 20_300 * price);
			assert_eq!(settled.available_investment_in_microgons(), 100_000 - 20_300 * price);
			assert_eq!(WithdrawalNoticeSlotsByAccount::<Test>::get(&sender), 0);
			assert!(!PendingWithdrawalsByTransferId::<Test>::contains_key(
				WithdrawalTransferId::Gateway(id)
			));
			match asset {
				AssetKind::Argon => {
					assert_eq!(Balances::free_balance(&authority), authority_balance + 300);
					assert_eq!(Balances::balance_on_hold(&fee_reason, &sender), 0);
				},
				AssetKind::Argonot => {
					assert_eq!(Ownership::free_balance(&authority), authority_balance + 300);
					assert_eq!(Ownership::balance_on_hold(&fee_reason, &sender), 0);
				},
			}
		});
	}
}

#[test]
fn authority_fee_affordability_preserves_unused_notices_holds_and_freezes() {
	use frame_support::traits::fungible::MutateFreeze;
	use pallet_account_commitments::{CommitmentTerms, HoldReason as CommitmentHoldReason};

	for asset in [AssetKind::Argon, AssetKind::Argonot] {
		// A 300-token fee needs usable funds even with 10,000 unspent mature notice tokens.
		for (balance, other_hold, frozen, affordable) in [
			(30_299, 0, 0, false),
			(60_299, 30_000, 0, false),
			(40_000, 0, 15_000, true),
			(40_000, 0, 20_000, false),
		] {
			new_test_ext().execute_with(|| {
				System::set_block_number(1);
				configure_single_member_ethereum_council(
					account(69),
					44,
					100_000,
					&council_signing_pair(87),
				);
				let sender = account(70);
				assert_ok!(Balances::mint_into(&sender, balance));
				assert_ok!(Ownership::mint_into(&sender, balance));
				let other_reason = HoldReason::MintingAuthorityActivationRepayment.into();
				match asset {
					AssetKind::Argon => {
						assert_ok!(Balances::hold(&other_reason, &sender, other_hold));
					},
					AssetKind::Argonot => {
						assert_ok!(Ownership::hold(&other_reason, &sender, other_hold));
					},
				}
				assert_ok!(AccountCommitments::activate(RuntimeOrigin::root()));
				let (argons, argonots) = match asset {
					AssetKind::Argon => (30_000, 0),
					AssetKind::Argonot => (0, 30_000),
				};
				assert_ok!(AccountCommitments::set_commitment(
					RuntimeOrigin::signed(sender.clone()),
					Some(CommitmentTerms {
						notice_frames: 30,
						exit_circulation: 1_000_000_000_000
					}),
					argons,
					argonots,
				));
				match asset {
					AssetKind::Argon => {
						assert_ok!(Balances::set_freeze(&1, &sender, frozen));
					},
					AssetKind::Argonot => {
						assert_ok!(Ownership::set_freeze(&1, &sender, frozen));
					},
				}
				let call = RuntimeCall::CrosschainTransfer(Call::transfer_out {
					destination_chain: SourceChain::Ethereum,
					asset,
					destination_account: h160(0x49),
					amount: 20_000,
				});
				if !affordable {
					assert_noop!(
						AccountCommitments::dispatch(call, RuntimeOrigin::signed(sender), false),
						TokenError::FundsUnavailable
					);
					assert!(TransferOutById::<Test>::iter_keys().next().is_none());
					return
				}

				assert_ok!(AccountCommitments::dispatch(
					call,
					RuntimeOrigin::signed(sender.clone()),
					false
				));
				let reason = CommitmentHoldReason::WithdrawableFunds.into();
				match asset {
					AssetKind::Argon =>
						assert_eq!(Balances::balance_on_hold(&reason, &sender), 10_000),
					AssetKind::Argonot =>
						assert_eq!(Ownership::balance_on_hold(&reason, &sender), 10_000),
				}
			});
		}
	}
}

#[test]
fn council_refresh_captures_inflation_without_changing_while_pending() {
	use argon_primitives::{OnNewSlot, MICROGONS_PER_ARGON};

	new_test_ext().execute_with(|| {
		let chain = SourceChain::Ethereum;
		let operator = account(30);
		let council_pair = council_signing_pair(1);
		LowestMicrogonsPerArgonot::set(Some(MICROGONS_PER_ARGON));
		configure_single_member_ethereum_council(operator.clone(), 7, 10_000, &council_pair);
		let active_hash =
			ActiveGlobalIssuanceCouncilByDestinationChain::<Test>::get(chain).unwrap();

		ArgonPriceInUsd::set(FixedU128::from_inner(1_060_000_000_000_000_000));
		CurrentFrameId::set(11);
		<CrosschainTransfer as OnNewSlot<TestAccountId>>::on_frame_start(11);
		let entry = CouncilApprovalQueueByDestinationChainAndNonce::<Test>::get(chain, 1).unwrap();
		let CouncilApprovalTargetId::GlobalIssuanceCouncilRotation(next_hash) = entry.target else {
			panic!("expected council rotation")
		};
		let council = GlobalIssuanceCouncilByHash::<Test>::get(next_hash).unwrap();
		assert_ne!(next_hash, active_hash);
		assert_eq!(council.version, 1);
		assert_eq!(council.inflation_percent_since_launch, 60_000_000_000_000_000);
		assert_eq!(
			entry.target_payload_hash,
			CrosschainTransfer::hash_rotate_global_issuance_council(chain, &council).unwrap()
		);

		let signature = minting_authority_approval_signature(&council_pair, 1);
		ArgonPriceInUsd::set(FixedU128::from_inner(1_120_000_000_000_000_000));
		<CrosschainTransfer as OnNewSlot<TestAccountId>>::on_frame_start(12);
		assert_eq!(NextCouncilApprovalQueueNonceByDestinationChain::<Test>::get(chain), 1);
		assert_eq!(
			GlobalIssuanceCouncilByHash::<Test>::get(next_hash)
				.unwrap()
				.inflation_percent_since_launch,
			60_000_000_000_000_000
		);
		let mut changed = council;
		changed.inflation_percent_since_launch = 120_000_000_000_000_000;
		assert_ne!(CrosschainTransfer::hash_global_issuance_council(&changed), next_hash);
		assert_ok!(CrosschainTransfer::approve_queue_entries(
			RuntimeOrigin::signed(operator),
			chain,
			bounded_vec![signature]
		));
	});
}

#[test]
fn council_inflation_migration_rejects_unknown_layout_before_writing() {
	use frame_support::{storage::unhashed, traits::OnRuntimeUpgrade};
	type Migration = crate::migrations::MigrateToV5<Test>;
	new_test_ext().execute_with(|| {
		let council_key =
			GlobalIssuanceCouncilByHash::<Test>::hashed_key_for(H256::repeat_byte(0x91));
		unhashed::put_raw(&council_key, &[255]);
		StorageVersion::new(3).put::<CrosschainTransfer>();

		let result =
			std::panic::catch_unwind(std::panic::AssertUnwindSafe(Migration::on_runtime_upgrade));
		assert!(result.is_err());
		assert_eq!(StorageVersion::get::<CrosschainTransfer>(), StorageVersion::new(3));
		assert_eq!(unhashed::get_raw(&council_key), Some(vec![255]));
	});
}

#[test]
fn gateway_sync_time_migration_preserves_snapshot_and_only_runs_once() {
	use codec::{Compact, DecodeAll};
	use frame_support::traits::OnRuntimeUpgrade;
	type Migration = crate::migrations::MigrateToV5<Test>;

	new_test_ext().execute_with(|| {
		let chain = SourceChain::Ethereum;
		let key = GatewayStateBySourceChain::<Test>::hashed_key_for(chain);
		let old_state = (Compact(73u64), Compact(69u64), 300u128, 400u128);
		assert!(GatewayState::<u128>::decode_all(&mut &old_state.encode()[..]).is_err());
		frame_support::storage::unhashed::put_raw(&key, &old_state.encode());
		for nonce in [1, 2] {
			TransferOutById::<Test>::insert(
				H256::repeat_byte(nonce as u8),
				crate::transfer_out::TransferOutOfArgon::<Test> {
					argon_account_id: account(30),
					argon_transfer_nonce: nonce,
					destination_chain: chain,
					microgons_per_argonot: 3_000_000,
					destination_account: H160::repeat_byte(0x44),
					valid_until_ethereum_block: 72_000,
					asset: AssetKind::Argon,
					amount: 20_000,
					minting_authority_tip: 0,
					total_attached_collateral: 0,
					minting_authority_collateral_by_signer: Default::default(),
					state: TransferOutState::Started,
				},
			);
		}
		StorageVersion::new(3).put::<CrosschainTransfer>();
		#[cfg(feature = "try-runtime")]
		let preflight = Migration::pre_upgrade().unwrap();

		Migration::on_runtime_upgrade();
		#[cfg(feature = "try-runtime")]
		Migration::post_upgrade(preflight).unwrap();
		assert_eq!(StorageVersion::get::<CrosschainTransfer>(), StorageVersion::new(5));
		assert_eq!(
			GatewayStateBySourceChain::<Test>::get(chain),
			Some(GatewayState {
				last_synced_source_block_time: None,
				gateway_activity_nonce: 73,
				argon_approvals_nonce: 69,
				argon_circulation: 300,
				argonot_circulation: 400,
			})
		);

		assert_eq!(
			PendingTransferOutQuoteCountsByDestinationChain::<Test>::get(chain).get(&3_000_000),
			Some(&2)
		);
		GatewayStateBySourceChain::<Test>::mutate(chain, |state| {
			state.as_mut().unwrap().last_synced_source_block_time = Some(10_000);
		});
		let synced = frame_support::storage::unhashed::get_raw(&key);
		Migration::on_runtime_upgrade();
		assert_eq!(frame_support::storage::unhashed::get_raw(&key), synced);
	});
}

#[test]
fn applying_a_locator_advances_history_only_when_its_proven_head_is_fully_consumed() {
	new_test_ext().execute_with(|| {
		assert_ok!(CrosschainTransfer::set_chain_config(
			RuntimeOrigin::root(),
			SourceChain::Ethereum,
			chain_config()
		));
		CurrentTick::set(100);
		LatestExecutionBlockTimestamp::set(Some(10_000));
		let burn = CrosschainTransfer::burn_account(SourceChain::Ethereum);
		assert_ok!(Balances::mint_into(&burn, 400));
		assert_ok!(CrosschainTransfer::prove_gateway_activity_storage(
			RuntimeOrigin::signed(account(1)),
			SourceChain::Ethereum,
			0,
			storage_proof(9, H256::zero(), vec![transfer_to_argon_log(account(2), 1, 100)]),
		));
		LatestExecutionBlockTimestamp::set(Some(50_000));
		let mut first =
			storage_proof(10, H256::zero(), vec![transfer_to_argon_log(account(2), 2, 100)]);
		first.storage_proof.slots[2].value.0[11] = 3;
		assert_ok!(CrosschainTransfer::prove_gateway_activity_storage(
			RuntimeOrigin::signed(account(1)),
			SourceChain::Ethereum,
			1,
			first,
		));
		assert_eq!(Balances::balance(&account(2)), 200);
		assert_eq!(
			GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
				.unwrap()
				.last_synced_source_block_time,
			Some(10_000)
		);
		let second =
			storage_proof(11, H256::zero(), vec![transfer_to_argon_log(account(2), 3, 200)]);
		assert_ok!(CrosschainTransfer::prove_gateway_activity_storage(
			RuntimeOrigin::signed(account(1)),
			SourceChain::Ethereum,
			2,
			second,
		));
		assert_eq!(Balances::balance(&account(2)), 400);
		assert_eq!(
			GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
				.and_then(|state| state.last_synced_source_block_time),
			Some(50_000)
		);
	});
}

#[test]
#[should_panic(expected = "runtime activity capacity is below the gateway contract cap")]
fn integrity_rejects_activity_capacity_below_the_contract_cap() {
	use frame_support::traits::Hooks;

	MaxActivitiesPerGatewayProof::set(ethereum_contracts::MAX_GATEWAY_ACTIVITIES_PER_BLOCK - 1);
	CrosschainTransfer::integrity_test();
}

#[test]
fn gateway_storage_logs_enforce_the_runtime_activity_limit_on_decode() {
	let maximum = MaxActivitiesPerGatewayProof::get() as usize;
	let log = EthereumLog {
		address: h160(0x21),
		topics: BoundedVec::default(),
		data: vec![0; argon_primitives::MAX_ETHEREUM_LOG_DATA_BYTES as usize]
			.try_into()
			.unwrap(),
	};
	let mut logs = vec![log.clone(); maximum];
	assert!(GatewayActivityLogs::<MaxActivitiesPerGatewayProof>::decode(
		&mut logs.encode().as_slice()
	)
	.is_ok());
	logs.push(log);
	assert!(GatewayActivityLogs::<MaxActivitiesPerGatewayProof>::decode(
		&mut logs.encode().as_slice()
	)
	.is_err());
}

#[test]
fn full_25_authority_finalization_fits_the_ethereum_log_bound() {
	let state = ethereum_contracts::GatewayActivityState {
		gatewayActivityNonce: 1,
		argonApprovalsNonce: 0,
		argonCirculation: 0,
		argonotCirculation: 0,
	};
	let finalized = ethereum_contracts::TransferOutOfArgonFinalized {
		transferId: alloy_primitives::B256::ZERO,
		token: AlloyAddress::from_slice(h160(0x31).as_bytes()),
		amount: 1,
		mintingCollateral: (0..25)
			.map(|index| ethereum_contracts::MintingAuthorityCollateral {
				signingKey: AlloyAddress::repeat_byte(index + 1),
				microgonCollateral: u128::from(index) + 1,
				micronotCollateral: u128::from(index) + 2,
			})
			.collect(),
		gatewayState: state,
	};
	let data = finalized.encode_data();
	assert_eq!(data.len(), 2_688);
	let log = EthereumLog {
		address: h160(0x21),
		topics: vec![H256::from(ethereum_contracts::TransferOutOfArgonFinalized::SIGNATURE_HASH.0)]
			.try_into()
			.unwrap(),
		data: data
			.try_into()
			.map_err(|data: Vec<u8>| data.len())
			.expect("all 25 authorities must fit in a gateway activity"),
	};
	assert_eq!(log.data.len(), 2_688);
	new_test_ext().execute_with(|| {
		ChainConfigBySourceChain::<Test>::insert(SourceChain::Ethereum, chain_config());
		let decoded = CrosschainTransfer::decode_evm_gateway_activity(&chain_config(), &log)
			.expect("the full event must decode, not just fit the wire bound");
		let crate::gateway_activity::DecodedGatewayActivity::TransferOutOfArgonFinalized {
			minting_authority_collateral,
			..
		} = decoded
		else {
			panic!("expected finalization");
		};
		assert_eq!(minting_authority_collateral.len(), 25);
		for (decoded, expected) in
			minting_authority_collateral.iter().zip(&finalized.mintingCollateral)
		{
			assert_eq!(decoded.signing_key.as_bytes(), expected.signingKey.as_slice());
			assert_eq!(decoded.microgon_collateral, expected.microgonCollateral);
			assert_eq!(decoded.micronot_collateral, expected.micronotCollateral);
		}
	});
}

#[test]
fn finalized_activity_rejects_impossible_collateral_array_before_decoding() {
	let finalized = ethereum_contracts::TransferOutOfArgonFinalized {
		transferId: alloy_primitives::B256::ZERO,
		token: AlloyAddress::from_slice(h160(0x31).as_bytes()),
		amount: 1,
		mintingCollateral: vec![],
		gatewayState: ethereum_contracts::GatewayActivityState {
			gatewayActivityNonce: 1,
			argonApprovalsNonce: 0,
			argonCirculation: 0,
			argonotCirculation: 0,
		},
	};
	let log = EthereumLog {
		address: h160(0x21),
		topics: vec![H256::from(ethereum_contracts::TransferOutOfArgonFinalized::SIGNATURE_HASH.0)]
			.try_into()
			.unwrap(),
		data: finalized.encode_data().try_into().unwrap(),
	};

	new_test_ext().execute_with(|| {
		assert_ok!(CrosschainTransfer::set_chain_config(
			RuntimeOrigin::root(),
			SourceChain::Ethereum,
			chain_config()
		));

		assert!(CrosschainTransfer::decode_evm_gateway_activity(&chain_config(), &log).is_ok());

		let mut impossible_count = log.clone();
		impossible_count.data[256..288]
			.copy_from_slice(&alloy_primitives::U256::from(1_000_000u64).to_be_bytes::<32>());
		assert_eq!(
			CrosschainTransfer::decode_evm_gateway_activity(&chain_config(), &impossible_count)
				.err(),
			Some(Error::<Test>::InvalidGatewayActivity.into())
		);

		// Start with a valid locator, then corrupt only the event's declared array size.
		let mut proof = storage_proof(10, H256::zero(), vec![log.clone()]);
		proof.activity_logs = vec![impossible_count].try_into().unwrap();
		assert_noop!(
			CrosschainTransfer::prove_gateway_activity_storage(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof
			),
			Error::<Test>::InvalidProof
		);
		assert!(GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum).is_none());

		let mut wrong_offset = log.clone();
		wrong_offset.data[96..128].fill(0);
		assert_eq!(
			CrosschainTransfer::decode_evm_gateway_activity(&chain_config(), &wrong_offset).err(),
			Some(Error::<Test>::InvalidGatewayActivity.into())
		);

		let mut truncated = log;
		truncated.data.pop();
		assert_eq!(
			CrosschainTransfer::decode_evm_gateway_activity(&chain_config(), &truncated).err(),
			Some(Error::<Test>::InvalidGatewayActivity.into())
		);
	});
}

#[test]
fn force_set_global_issuance_council_replaces_active_members() {
	new_test_ext().execute_with(|| {
		let first_account = account(30);
		let second_account = account(31);
		let first_signing_pair = council_signing_pair(1);
		let second_signing_pair = council_signing_pair(2);
		let first_signer = council_signer(&first_signing_pair);
		let second_signer = council_signer(&second_signing_pair);

		register_vault_operator(first_account.clone(), 7, 8_000);
		register_vault_operator(second_account.clone(), 9, 5_000);
		assert_ok!(CrosschainTransfer::register_council_signer(
			RuntimeOrigin::signed(first_account.clone()),
			SourceChain::Ethereum,
			first_signer,
			council_signer_registration_signature(&first_signing_pair, &first_account),
		));
		assert_ok!(CrosschainTransfer::register_council_signer(
			RuntimeOrigin::signed(second_account.clone()),
			SourceChain::Ethereum,
			second_signer,
			council_signer_registration_signature(&second_signing_pair, &second_account),
		));

		assert_ok!(CrosschainTransfer::force_set_global_issuance_council(
			RuntimeOrigin::root(),
			SourceChain::Ethereum,
			0,
			vec![first_account.clone()]
				.try_into()
				.expect("single council member stays within limit"),
		));
		assert_ok!(CrosschainTransfer::force_set_global_issuance_council(
			RuntimeOrigin::root(),
			SourceChain::Ethereum,
			0,
			vec![second_account.clone()]
				.try_into()
				.expect("single council member stays within limit"),
		));

		let active_council =
			ActiveGlobalIssuanceCouncilByDestinationChain::<Test>::get(SourceChain::Ethereum)
				.expect("council should be stored");
		let council = GlobalIssuanceCouncilByHash::<Test>::get(active_council)
			.expect("council snapshot should be stored");
		assert_eq!(council.total_weight, 5_000);
		assert_eq!(
			CouncilSignerByDestinationChainAndAccountId::<Test>::get(
				SourceChain::Ethereum,
				first_account.clone(),
			),
			Some(first_signer),
		);
		assert_eq!(
			CouncilSignerByDestinationChainAndAccountId::<Test>::get(
				SourceChain::Ethereum,
				second_account.clone(),
			),
			Some(second_signer),
		);
		assert_eq!(
			CouncilApprovalCursorByDestinationChainAndAccountId::<Test>::get(
				SourceChain::Ethereum,
				first_account,
			),
			None,
		);
		assert_eq!(
			CouncilApprovalCursorByDestinationChainAndAccountId::<Test>::get(
				SourceChain::Ethereum,
				second_account,
			),
			Some(0),
		);
		assert!(!council.members.contains_key(&first_signer));
		assert!(council.members.contains_key(&second_signer));
	});
}

#[test]
fn force_set_global_issuance_council_uses_argonot_price_floor_for_combined_weight() {
	new_test_ext().execute_with(|| {
		let council_account = account(32);
		let council_pair = council_signing_pair(3);
		let council_signer = council_signer(&council_pair);

		register_vault_operator(council_account.clone(), 10, 8_000);
		assert_ok!(set_argonot_securitization(council_account.clone(), 500));
		assert_ok!(CrosschainTransfer::register_council_signer(
			RuntimeOrigin::signed(council_account.clone()),
			SourceChain::Ethereum,
			council_signer,
			council_signer_registration_signature(&council_pair, &council_account),
		));

		ArgonPriceInUsd::set(FixedU128::one());
		ArgonotPriceInUsd::set(FixedU128::from_u32(9));
		LowestMicrogonsPerArgonot::set(Some(2 * argon_primitives::MICROGONS_PER_ARGON));
		assert_ok!(CrosschainTransfer::force_set_global_issuance_council(
			RuntimeOrigin::root(),
			SourceChain::Ethereum,
			0,
			vec![council_account.clone()]
				.try_into()
				.expect("single council member stays within limit"),
		));

		let first_active_council =
			ActiveGlobalIssuanceCouncilByDestinationChain::<Test>::get(SourceChain::Ethereum)
				.expect("first council should be stored");
		let first_council = GlobalIssuanceCouncilByHash::<Test>::get(first_active_council)
			.expect("first council snapshot should be stored");
		assert_eq!(first_council.total_weight, 9_000);
		assert_eq!(
			first_council
				.members
				.get(&council_signer)
				.expect("council member should be stored")
				.weight,
			9_000,
		);

		ArgonotPriceInUsd::set(FixedU128::from_u32(11));
		LowestMicrogonsPerArgonot::set(Some(3 * argon_primitives::MICROGONS_PER_ARGON));
		assert_ok!(CrosschainTransfer::force_set_global_issuance_council(
			RuntimeOrigin::root(),
			SourceChain::Ethereum,
			0,
			vec![council_account.clone()]
				.try_into()
				.expect("single council member stays within limit"),
		));

		let second_active_council =
			ActiveGlobalIssuanceCouncilByDestinationChain::<Test>::get(SourceChain::Ethereum)
				.expect("replacement council should be stored");
		let second_council = GlobalIssuanceCouncilByHash::<Test>::get(second_active_council)
			.expect("replacement council snapshot should be stored");
		assert_eq!(second_council.total_weight, 9_500);
		assert_eq!(
			second_council
				.members
				.get(&council_signer)
				.expect("replacement member should be stored")
				.weight,
			9_500,
		);
	});
}

#[test]
fn register_council_signer_validates_proof_and_applies_queued_replacement() {
	new_test_ext().execute_with(|| {
		let council_account = account(37);
		let other_council_account = account(38);
		let current_pair = council_signing_pair(51);
		let next_pair = council_signing_pair(52);
		let wrong_pair = council_signing_pair(53);
		let later_pair = council_signing_pair(54);
		let other_current_pair = council_signing_pair(55);
		let other_next_pair = council_signing_pair(56);
		let current_signer = council_signer(&current_pair);
		let next_signer = council_signer(&next_pair);
		let later_signer = council_signer(&later_pair);
		let other_current_signer = council_signer(&other_current_pair);
		let other_next_signer = council_signer(&other_next_pair);

		register_vault_operator(council_account.clone(), 15, 9_000);
		register_vault_operator(other_council_account.clone(), 16, 8_000);
		assert_noop!(
			CrosschainTransfer::register_council_signer(
				RuntimeOrigin::signed(council_account.clone()),
				SourceChain::Ethereum,
				current_signer,
				council_signer_registration_signature(&wrong_pair, &council_account),
			),
			Error::<Test>::InvalidCouncilSignerProof,
		);
		assert_ok!(CrosschainTransfer::register_council_signer(
			RuntimeOrigin::signed(council_account.clone()),
			SourceChain::Ethereum,
			current_signer,
			council_signer_registration_signature(&current_pair, &council_account),
		));
		assert_ok!(CrosschainTransfer::register_council_signer(
			RuntimeOrigin::signed(other_council_account.clone()),
			SourceChain::Ethereum,
			other_current_signer,
			council_signer_registration_signature(&other_current_pair, &other_council_account,),
		));
		assert_ok!(CrosschainTransfer::force_set_global_issuance_council(
			RuntimeOrigin::root(),
			SourceChain::Ethereum,
			0,
			vec![council_account.clone(), other_council_account.clone()]
				.try_into()
				.expect("council members stay within limit"),
		));

		assert_noop!(
			CrosschainTransfer::register_council_signer(
				RuntimeOrigin::signed(council_account.clone()),
				SourceChain::Ethereum,
				other_current_signer,
				council_signer_registration_signature(&other_current_pair, &council_account,),
			),
			Error::<Test>::DuplicateGlobalIssuanceCouncilSigner,
		);
		assert_ok!(CrosschainTransfer::register_council_signer(
			RuntimeOrigin::signed(other_council_account.clone()),
			SourceChain::Ethereum,
			other_next_signer,
			council_signer_registration_signature(&other_next_pair, &other_council_account),
		));
		assert_noop!(
			CrosschainTransfer::register_council_signer(
				RuntimeOrigin::signed(council_account.clone()),
				SourceChain::Ethereum,
				other_next_signer,
				council_signer_registration_signature(&other_next_pair, &council_account),
			),
			Error::<Test>::DuplicateGlobalIssuanceCouncilSigner,
		);
		assert_ok!(CrosschainTransfer::register_council_signer(
			RuntimeOrigin::signed(council_account.clone()),
			SourceChain::Ethereum,
			next_signer,
			council_signer_registration_signature(&next_pair, &council_account),
		));
		assert_eq!(
			CouncilSignerByDestinationChainAndAccountId::<Test>::get(
				SourceChain::Ethereum,
				&council_account,
			),
			Some(current_signer),
		);
		assert_eq!(
			PendingCouncilSignerByDestinationChainAndAccountId::<Test>::get(
				SourceChain::Ethereum,
				&council_account,
			),
			Some(next_signer),
		);
		assert_noop!(
			CrosschainTransfer::register_council_signer(
				RuntimeOrigin::signed(council_account.clone()),
				SourceChain::Ethereum,
				later_signer,
				council_signer_registration_signature(&later_pair, &council_account),
			),
			Error::<Test>::CouncilSignerRotationPending,
		);
		assert_eq!(
			PendingCouncilSignerByDestinationChainAndAccountId::<Test>::get(
				SourceChain::Ethereum,
				&council_account,
			),
			Some(next_signer),
		);

		assert_ok!(CrosschainTransfer::force_set_global_issuance_council(
			RuntimeOrigin::root(),
			SourceChain::Ethereum,
			0,
			vec![council_account.clone(), other_council_account]
				.try_into()
				.expect("council members stay within limit"),
		));

		let active_council =
			ActiveGlobalIssuanceCouncilByDestinationChain::<Test>::get(SourceChain::Ethereum)
				.expect("replacement council should be stored");
		let council = GlobalIssuanceCouncilByHash::<Test>::get(active_council)
			.expect("replacement council snapshot should be stored");
		assert!(council.members.contains_key(&next_signer));
		assert!(!council.members.contains_key(&current_signer));
		assert_eq!(
			CouncilSignerByDestinationChainAndAccountId::<Test>::get(
				SourceChain::Ethereum,
				&council_account,
			),
			Some(next_signer),
		);
		assert_eq!(
			PendingCouncilSignerByDestinationChainAndAccountId::<Test>::get(
				SourceChain::Ethereum,
				&council_account,
			),
			None,
		);
	});
}

pub(super) fn council_signing_pair(seed_byte: u8) -> KeccakPair {
	KeccakPair::from_seed(&[seed_byte; 32])
}

pub(super) fn council_signer(pair: &KeccakPair) -> H160 {
	CrosschainTransfer::evm_address_from_public_key(&pair.public())
		.expect("test council public key should map to an ethereum address")
}

pub(super) fn council_signer_registration_signature(
	council_signing_pair: &KeccakPair,
	account_id: &TestAccountId,
) -> sp_core::ecdsa::KeccakSignature {
	let signable_message = CrosschainTransfer::evm_personal_message(
		CrosschainTransfer::council_signer_registration_message(SourceChain::Ethereum, account_id)
			.as_slice(),
	);

	council_signing_pair.sign(signable_message.as_slice())
}

pub(super) fn minting_authority_registration_signature(
	signing_pair: &KeccakPair,
	account_id: &TestAccountId,
) -> sp_core::ecdsa::KeccakSignature {
	let signable_message = CrosschainTransfer::evm_personal_message(
		CrosschainTransfer::minting_authority_signer_registration_message(
			SourceChain::Ethereum,
			account_id,
		)
		.as_slice(),
	);

	signing_pair.sign(signable_message.as_slice())
}

pub(super) fn minting_authority_approval_signature(
	council_signing_pair: &KeccakPair,
	queue_nonce: CouncilApprovalQueueNonce,
) -> sp_core::ecdsa::KeccakSignature {
	let queue_entry = CouncilApprovalQueueByDestinationChainAndNonce::<Test>::get(
		SourceChain::Ethereum,
		queue_nonce,
	)
	.expect("queue entry should exist for approval signature test helper");
	let signable_message = CrosschainTransfer::evm_signed_message(queue_entry.approval_hash);

	council_signing_pair.sign(signable_message.as_slice())
}

pub(super) fn configure_single_member_ethereum_council(
	council_account: TestAccountId,
	vault_id: u32,
	securitization: Balance,
	council_pair: &KeccakPair,
) {
	register_vault_operator(council_account.clone(), vault_id, securitization);
	assert_ok!(CrosschainTransfer::set_chain_config(
		RuntimeOrigin::root(),
		SourceChain::Ethereum,
		chain_config(),
	));
	assert_ok!(CrosschainTransfer::set_minting_authority_activation_repayment_pricing(
		RuntimeOrigin::root(),
		SourceChain::Ethereum,
		MintingAuthorityActivationRepaymentPricing::<Test> {
			activation_gas_cost: 100_000,
			signature_gas_cost: 50_000,
			estimated_wei_per_gas: 1_000_000_000,
			estimated_microgons_per_eth: 1_000_000,
		},
	));
	assert_ok!(CrosschainTransfer::register_council_signer(
		RuntimeOrigin::signed(council_account.clone()),
		SourceChain::Ethereum,
		council_signer(council_pair),
		council_signer_registration_signature(council_pair, &council_account),
	));
	assert_ok!(CrosschainTransfer::force_set_global_issuance_council(
		RuntimeOrigin::root(),
		SourceChain::Ethereum,
		GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
			.map_or(0, |state| state.argon_approvals_nonce),
		vec![council_account]
			.try_into()
			.expect("single council member stays within limit"),
	));
}

pub(super) fn transfer_collateral_signature(
	signing_pair: &KeccakPair,
	transfer_id: H256,
	microgon_collateral: Balance,
	micronot_collateral: Balance,
) -> sp_core::ecdsa::KeccakSignature {
	let transfer = TransferOutById::<Test>::get(transfer_id)
		.expect("transfer should exist for signing helper");
	let approval_hash = H256::from_slice(
		ethereum_contracts::hash_minting_authorization(
			1,
			AlloyAddress::from_slice(h160(0x21).as_bytes()),
			alloy_primitives::B256::from(
				CrosschainTransfer::transfer_out_request_id(&transfer)
					.expect("transfer request id should hash")
					.0,
			),
			microgon_collateral,
			micronot_collateral,
		)
		.as_slice(),
	);

	signing_pair.sign(CrosschainTransfer::evm_signed_message(approval_hash).as_slice())
}

pub(super) fn destination_bytes(recipient: &TestAccountId) -> [u8; 32] {
	let bytes: &[u8] = recipient.as_ref();
	bytes.try_into().expect("account id is 32 bytes")
}

pub(super) fn activate_test_minting_authority(
	operator_account: TestAccountId,
	vault_id: u32,
	activated_securitization: Balance,
	council_pair: &KeccakPair,
	authority_pair: &KeccakPair,
	microgon_collateral: Balance,
	micronot_collateral: Balance,
) -> H160 {
	configure_single_member_ethereum_council(
		operator_account.clone(),
		vault_id,
		activated_securitization,
		council_pair,
	);
	assert_ok!(Balances::mint_into(&operator_account, 1_000));
	set_active_vault_bond_amount(vault_id, operator_account.clone(), microgon_collateral);
	if micronot_collateral != 0 {
		assert_ok!(Ownership::mint_into(&operator_account, micronot_collateral));
		assert_ok!(set_argonot_securitization(operator_account.clone(), micronot_collateral,));
	}

	let signing_key = council_signer(authority_pair);
	assert_ok!(CrosschainTransfer::register_minting_authority(
		RuntimeOrigin::signed(operator_account.clone()),
		SourceChain::Ethereum,
		signing_key,
		minting_authority_registration_signature(authority_pair, &operator_account),
		microgon_collateral,
		micronot_collateral,
		None,
	));
	let approval_queue_nonce = MintingAuthoritiesBySigner::<Test>::get(signing_key)
		.expect("authority should be inserted")
		.activation_approval_queue_nonce;
	assert_ok!(CrosschainTransfer::approve_queue_entries(
		RuntimeOrigin::signed(operator_account.clone()),
		SourceChain::Ethereum,
		bounded_vec![minting_authority_approval_signature(council_pair, approval_queue_nonce,)],
	));
	let approval_hash = CouncilApprovalQueueByDestinationChainAndNonce::<Test>::get(
		SourceChain::Ethereum,
		approval_queue_nonce,
	)
	.expect("activation queue entry should exist before proving the activation")
	.approval_hash;

	let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
	let previous_gateway_activity_nonce =
		GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
			.map_or(0, |state| state.gateway_activity_nonce);
	let gateway_activity_nonce = previous_gateway_activity_nonce.saturating_add(1);
	let event_log = EthereumLog {
		address: h160(0x21),
		topics: vec![
			H256::from_slice(
				ethereum_contracts::MintingAuthorityActivated::SIGNATURE_HASH.as_slice(),
			),
			indexed_address_word(signing_key),
		]
		.try_into()
		.expect("topics stay within Ethereum log topic bounds"),
		data: {
			let mut data = Vec::with_capacity(288);
			data.extend_from_slice(&u128_word(microgon_collateral));
			data.extend_from_slice(&u128_word(micronot_collateral));
			data.extend_from_slice(&u64_word(1));
			data.extend_from_slice(&u64_word(1));
			data.extend_from_slice(approval_hash.as_bytes());
			data.extend_from_slice(&destination_bytes(&operator_account));
			data.extend_from_slice(&u64_word(gateway_activity_nonce));
			data.extend_from_slice(&u64_word(approval_queue_nonce));
			data.extend_from_slice(&u128_word(Balances::balance(&burn_account)));
			data.extend_from_slice(&u128_word(Ownership::balance(&burn_account)));
			data.try_into()
				.expect("minting-authority activation data stays within bounded log payload")
		},
	};
	let decoded_activity =
		CrosschainTransfer::decode_evm_gateway_activity(&chain_config(), &event_log)
			.expect("activation log should decode");
	let gateway_state = match CrosschainTransfer::apply_decoded_gateway_activity(
		SourceChain::Ethereum,
		previous_gateway_activity_nonce,
		decoded_activity,
	) {
		Ok((gateway_state, _)) => gateway_state,
		Err(_) => panic!("activation proof should succeed"),
	};
	GatewayStateBySourceChain::<Test>::insert(SourceChain::Ethereum, gateway_state);
	signing_key
}

pub(super) fn transfer_out_id(
	account_id: &TestAccountId,
	argon_transfer_nonce: TransferOutRequestNonce,
) -> H256 {
	TransferOutById::<Test>::iter()
		.find_map(|(transfer_id, transfer)| {
			(transfer.argon_account_id == *account_id &&
				transfer.argon_transfer_nonce == argon_transfer_nonce)
				.then_some(transfer_id)
		})
		.expect("transfer should be stored for account nonce")
}

pub(super) fn indexed_address_word(address: H160) -> H256 {
	let mut bytes = [0u8; 32];
	bytes[12..].copy_from_slice(address.as_bytes());
	H256::from(bytes)
}

pub(super) fn u64_word(value: u64) -> [u8; 32] {
	let mut bytes = [0u8; 32];
	bytes[24..].copy_from_slice(&value.to_be_bytes());
	bytes
}

pub(super) fn u128_word(value: u128) -> [u8; 32] {
	let mut bytes = [0u8; 32];
	bytes[16..].copy_from_slice(&value.to_be_bytes());
	bytes
}

#[test]
fn replacing_gateway_invalidates_its_sync_time() {
	new_test_ext().execute_with(|| {
		let original = chain_config();
		assert_ok!(CrosschainTransfer::set_chain_config(
			RuntimeOrigin::root(),
			SourceChain::Ethereum,
			original.clone(),
		));
		GatewayStateBySourceChain::<Test>::insert(
			SourceChain::Ethereum,
			GatewayState::<Balance> {
				last_synced_source_block_time: Some(100),
				..Default::default()
			},
		);
		assert_ok!(CrosschainTransfer::set_chain_config(
			RuntimeOrigin::root(),
			SourceChain::Ethereum,
			original.clone(),
		));
		assert_eq!(
			GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
				.and_then(|state| state.last_synced_source_block_time),
			Some(100)
		);
		let ChainConfig::Evm { chain_id, argon_token, argonot_token, .. } = original;
		let replacement = ChainConfig::Evm {
			chain_id,
			gateway: H160::repeat_byte(0x71),
			argon_token,
			argonot_token,
		};
		assert_ok!(CrosschainTransfer::set_chain_config(
			RuntimeOrigin::root(),
			SourceChain::Ethereum,
			replacement,
		));
		assert!(GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
			.and_then(|state| state.last_synced_source_block_time)
			.is_none());
	});
}

#[test]
fn outstanding_quotes_preserve_the_cap_without_holding_up_new_quotes() {
	use crate::gateway_activity::GatewayMintingAuthorityCollateral;
	use argon_primitives::{OnNewSlot, MICROGONS_PER_ARGON};
	new_test_ext().execute_with(|| {
		let chain = SourceChain::Ethereum;
		let user = account(61);
		let authority = account(62);
		let authority_pair = council_signing_pair(81);
		LowestMicrogonsPerArgonot::set(Some(3 * MICROGONS_PER_ARGON));
		let signer = activate_test_minting_authority(
			authority.clone(),
			40,
			100_000,
			&council_signing_pair(80),
			&authority_pair,
			100_000,
			0,
		);
		assert_ok!(Balances::mint_into(&user, 100_000));
		for _ in 0..2 {
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(user.clone()),
				chain,
				AssetKind::Argon,
				h160(0x44),
				20_000,
			));
		}
		let first = transfer_out_id(&user, 1);
		let second = transfer_out_id(&user, 2);
		assert_eq!(
			CrosschainTransfer::exempt_wallet_balances(&[user.clone()]).unwrap().microgons,
			2 * CrosschainTransfer::transfer_out_tip(20_000)
		);
		assert_ok!(CrosschainTransfer::collateralize_transfer(
			RuntimeOrigin::signed(authority),
			second,
			transfer_collateral_signature(&authority_pair, second, 20_000, 0),
			20_000,
			0,
		));
		assert_eq!(TransferOutById::<Test>::get(second).unwrap().state, TransferOutState::Ready);

		LowestMicrogonsPerArgonot::set(Some(MICROGONS_PER_ARGON));
		assert_ok!(set_argonot_securitization(account(62), 100));
		let council = CrosschainTransfer::build_global_issuance_council(
			chain,
			crate::CouncilMemberSource::VaultAccounts(vec![account(62)].try_into().unwrap()),
		)
		.unwrap();
		assert_eq!(council.epoch_microgons_per_argonot, 3 * MICROGONS_PER_ARGON);
		assert_eq!(council.total_weight, 100_100);
		assert_ok!(CrosschainTransfer::transfer_out(
			RuntimeOrigin::signed(user.clone()),
			chain,
			AssetKind::Argon,
			h160(0x44),
			20_000,
		));
		let third = transfer_out_id(&user, 3);
		assert_eq!(
			TransferOutById::<Test>::get(third).unwrap().microgons_per_argonot,
			MICROGONS_PER_ARGON
		);
		CurrentFrameId::set(11);
		<CrosschainTransfer as OnNewSlot<TestAccountId>>::on_frame_start(11);
		assert_eq!(NextCouncilApprovalQueueNonceByDestinationChain::<Test>::get(chain), 1);

		assert_ok!(CrosschainTransfer::cancel_transfer_out_from_gateway(chain, first));
		assert_eq!(
			CrosschainTransfer::exempt_wallet_balances(&[user.clone()]).unwrap().microgons,
			2 * CrosschainTransfer::transfer_out_tip(20_000)
		);
		assert_eq!(
			PendingTransferOutQuoteCountsByDestinationChain::<Test>::get(chain)
				.last_key_value()
				.map(|(rate, count)| (*rate, *count)),
			Some((3 * MICROGONS_PER_ARGON, 1))
		);
		assert_ok!(CrosschainTransfer::finalize_transfer_out_from_gateway(
			chain,
			second,
			AssetKind::Argon,
			20_000,
			vec![GatewayMintingAuthorityCollateral {
				signing_key: signer,
				microgon_collateral: 20_000,
				micronot_collateral: 0
			}],
		));
		assert_eq!(
			PendingTransferOutQuoteCountsByDestinationChain::<Test>::get(chain)
				.last_key_value()
				.map(|(rate, count)| (*rate, *count)),
			Some((MICROGONS_PER_ARGON, 1))
		);

		let council_hash =
			ActiveGlobalIssuanceCouncilByDestinationChain::<Test>::get(chain).unwrap();
		let council = GlobalIssuanceCouncilByHash::<Test>::get(council_hash).unwrap();
		let next = CrosschainTransfer::build_global_issuance_council(
			chain,
			crate::CouncilMemberSource::ExistingCouncil(&council),
		)
		.unwrap();
		assert_eq!(next.epoch_microgons_per_argonot, MICROGONS_PER_ARGON);
		let expiry = TransferOutById::<Test>::get(third).unwrap().valid_until_ethereum_block;
		assert_ok!(CrosschainTransfer::expire_transfer_outs_through_block(chain, expiry + 1));
		assert!(PendingTransferOutQuoteCountsByDestinationChain::<Test>::get(chain).is_empty());
	});
}

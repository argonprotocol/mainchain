#[macro_export]
macro_rules! vault_admin_fee_refund_policy {
	() => {
		use pallet_fee_control::WeightInfo as _;

		pub struct VaultAdminFeeRefundPolicy;
		pub struct VaultAdminFeeRefundPolicyWeights;

		impl CallFeeRefundProviderWeightInfo<RuntimeCall> for VaultAdminFeeRefundPolicyWeights {
			fn refund_fee_on_success(call: &RuntimeCall) -> Weight {
				let RuntimeCall::Utility(pallet_utility::Call::batch_all { calls }) = call else {
					return Weight::zero();
				};

				<Runtime as pallet_fee_control::Config>::WeightInfo::inspect_refund_calls(
					calls.len() as u32,
				)
			}
		}

		impl VaultAdminFeeRefundPolicy {
			fn is_collect_call(call: &RuntimeCall) -> bool {
				matches!(
					call,
					RuntimeCall::TreasuryPositions(
						pallet_treasury_positions::Call::collect {} |
							pallet_treasury_positions::Call::collect_for { .. }
					)
				)
			}

			fn is_collect_prerequisite_call(call: &RuntimeCall) -> bool {
				matches!(
					call,
					RuntimeCall::CrosschainTransfer(
						pallet_crosschain_transfer::Call::approve_queue_entries { .. }
					) | RuntimeCall::BitcoinLocks(
						pallet_bitcoin_locks::Call::cosign_release { .. }
					) | RuntimeCall::BitcoinLocks(
						pallet_bitcoin_locks::Call::cosign_orphaned_utxo_release { .. }
					)
				)
			}
		}

		impl CallFeeRefundProvider<RuntimeCall> for VaultAdminFeeRefundPolicy {
			type Weights = VaultAdminFeeRefundPolicyWeights;

			#[cfg(feature = "runtime-benchmarks")]
			fn benchmark_call(count: u32) -> Option<RuntimeCall> {
				let calls = (0..count)
					.map(|_| {
						RuntimeCall::TreasuryPositions(pallet_treasury_positions::Call::collect {})
					})
					.collect();
				Some(RuntimeCall::Utility(pallet_utility::Call::batch_all { calls }))
			}

			fn refund_fee_on_success(call: &RuntimeCall) -> bool {
				let RuntimeCall::Utility(pallet_utility::Call::batch_all { calls }) = call else {
					return false;
				};

				let mut has_collect = false;
				let mut has_prerequisite = false;

				for call in calls.iter() {
					if Self::is_collect_call(call) {
						has_collect = true;
						continue;
					}
					if Self::is_collect_prerequisite_call(call) {
						has_prerequisite = true;
						continue;
					}
					return false;
				}

				has_collect && has_prerequisite
			}
		}
	};
}

#[cfg(test)]
mod tests {
	use crate::prelude::*;
	use argon_primitives::treasury::TreasuryPositionProvider;
	use argon_runtime::{
		Balances, BlockRewards, DealWithFees, Runtime, RuntimeCall, RuntimeEvent,
		RuntimeGenesisConfig, RuntimeOrigin, System, TreasuryPositions,
	};
	use codec::Encode;
	use frame_support::traits::{Imbalance, OnUnbalanced};
	use pallet_block_rewards::{BlockFees, BlockRewardsPaused};
	use pallet_block_seal::LastBlockSealerInfo;
	use pallet_fee_control::{CheckFeeWrapper, WeightInfo};
	use pallet_stabilizer_pools::{
		PositionChangeProof, StabilizerPoolEnrollment, StabilizerPoolPositionId,
		StabilizerPoolRegistration, StabilizerPoolRegistrations,
	};
	use pallet_transaction_payment::ChargeTransactionPayment;
	use pallet_treasury_positions::{CollectTotals, PositionsByAccount};
	use polkadot_sdk::{
		frame_support::{assert_noop, assert_ok},
		sp_io::TestExternalities,
		sp_runtime::{
			traits::{DispatchTransaction, ExtensionPostDispatchWeightHandler},
			transaction_validity::{
				InvalidTransaction, TransactionSource, TransactionValidityError,
			},
			AccountId32, BuildStorage,
		},
	};

	#[test]
	fn reported_positions_are_rejected_before_fees_at_validation_and_prepare() {
		TestExternalities::new(RuntimeGenesisConfig::default().build_storage().unwrap())
			.execute_with(|| {
				let payer = AccountId32::new([55; 32]);
				Balances::mint_into(&payer, 100 * ARGON).unwrap();
				let position = StabilizerPoolPositionId {
					position_manager: sp_core::H160::repeat_byte(1),
					uniswap_nft_id: U256::one(),
				};
				StabilizerPoolRegistrations::<Runtime>::insert(
					position,
					StabilizerPoolRegistration::Enrolled(StabilizerPoolEnrollment {
						first_eligible_frame_id: 2,
						next_claim_frame_id: 2,
					}),
				);
				let call = RuntimeCall::StabilizerPools(
					pallet_stabilizer_pools::Call::report_position_change {
						position,
						proof: Box::new(PositionChangeProof::Revision(
							argon_primitives::EthereumAccountStorageProof {
								execution_block_proof:
									argon_primitives::EthereumExecutionBlockProof {
										anchor_block_hash: H256::zero(),
										target_to_anchor_header_chain: Default::default(),
									},
								account_proof: Default::default(),
								storage_proof: Default::default(),
								slots: Default::default(),
							},
						)),
					},
				);
				let extension = CheckFeeWrapper::<Runtime, ChargeTransactionPayment<Runtime>>::from(
					ChargeTransactionPayment::from(0),
				);
				let info = call.get_dispatch_info();
				let len = call.encoded_size();
				let origin = RuntimeOrigin::signed(payer.clone());
				let (_, validated, validated_origin) = extension
					.validate_only(
						origin.clone(),
						&call,
						&info,
						len,
						TransactionSource::External,
						0,
					)
					.unwrap();

				StabilizerPoolRegistrations::<Runtime>::insert(
					position,
					StabilizerPoolRegistration::Removed {
						reported_at_block: argon_primitives::EthereumProofBlock {
							hash: H256::repeat_byte(1),
							number: 1,
							timestamp_millis: 12_000,
						},
					},
				);
				let before = Balances::balance(&payer);
				assert!(matches!(
					extension.validate_only(
						origin,
						&call,
						&info,
						len,
						TransactionSource::External,
						0
					),
					Err(TransactionValidityError::Invalid(InvalidTransaction::Stale))
				));
				assert!(matches!(
					extension.prepare(validated, &validated_origin, &call, &info, len),
					Err(TransactionValidityError::Invalid(InvalidTransaction::Stale))
				));
				assert_eq!(Balances::balance(&payer), before);
			});
	}

	#[test]
	fn failed_mining_fee_deposit_burns_the_credit_without_panicking() {
		TestExternalities::new(RuntimeGenesisConfig::default().build_storage().unwrap())
			.execute_with(|| {
				let payer = AccountId32::new([54; 32]);
				let amount = u128::MAX - Balances::total_issuance();
				Balances::mint_into(&payer, amount).unwrap();
				let issuance = Balances::total_issuance();
				let credit = <Balances as Balanced<_>>::withdraw(
					&payer,
					ARGON,
					Precision::Exact,
					Preservation::Preserve,
					Fortitude::Polite,
				)
				.unwrap();
				assert_eq!(credit.peek(), ARGON);
				LastBlockSealerInfo::<Runtime>::put(BlockSealerInfo {
					block_author_account_id: payer.clone(),
					block_vote_rewards_account: None,
					block_seal_authority: None,
				});

				DealWithFees::<Runtime>::on_unbalanced(credit);

				assert_eq!(Balances::total_issuance(), issuance - ARGON);
				assert_eq!(Balances::balance(&payer), amount - ARGON);
				assert_eq!(BlockFees::<Runtime>::get(), 0);
				assert_eq!(CollectTotals::<Runtime>::get().funded.mining_earnings, 0);
			});
	}

	#[test]
	fn fees_and_tips_are_collected_from_custody_when_subsidies_are_paused() {
		TestExternalities::new(RuntimeGenesisConfig::default().build_storage().unwrap())
			.execute_with(|| {
				System::set_block_number(1);
				let payer = AccountId32::new([51; 32]);
				let author = AccountId32::new([52; 32]);
				let recipient = AccountId32::new([53; 32]);
				Balances::mint_into(&payer, 100 * ARGON).unwrap();
				assert_ok!(TreasuryPositions::prepare_collect());
				BlockRewardsPaused::<Runtime>::put(true);
				LastBlockSealerInfo::<Runtime>::put(BlockSealerInfo {
					block_author_account_id: author.clone(),
					block_vote_rewards_account: None,
					block_seal_authority: None,
				});
				let call = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
					dest: MultiAddress::Id(recipient.clone()),
					value: ARGON,
				});
				let tip = ARGON / 10;
				let extension = CheckFeeWrapper::<Runtime, ChargeTransactionPayment<Runtime>>::from(
					ChargeTransactionPayment::from(tip),
				);
				let mut info = call.get_dispatch_info();
				info.extension_weight = extension.weight(&call);
				let before = Balances::balance(&payer);
				let issuance = Balances::total_issuance();
				extension
					.test_run(
						RuntimeOrigin::signed(payer.clone()),
						&call,
						&info,
						call.encoded_size(),
						0,
						|origin| call.clone().dispatch(origin),
					)
					.unwrap()
					.unwrap();
				let received = before - Balances::balance(&payer) - ARGON;
				assert!(received >= tip);
				assert_eq!(Balances::total_issuance(), issuance);
				assert_eq!(Balances::balance(&author), 0);
				BlockRewards::on_finalize(1);
				let position = PositionsByAccount::<Runtime>::get(&author).unwrap();
				assert_eq!(position.collect_accrued.mining_earnings, 0);
				assert_eq!(position.pending_mining_rewards.unwrap().microgons, received);
				assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(author.clone())));
				assert_eq!(Balances::balance(&author), 0);

				pallet_mining_slot::NextFrameId::<Runtime>::put(2);
				assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(author.clone())));
				assert_eq!(Balances::balance(&author), received);
				assert_eq!(Balances::total_issuance(), issuance);
				assert!(System::events()
					.iter()
					.any(|event| matches!(event.event, RuntimeEvent::TreasuryPositions(_))));
			});
	}

	#[test]
	fn proxied_commit_reveal_and_max_update_charge_real_account_without_holding_the_ceiling() {
		use argon_runtime::{Ownership, ProxyType, RuntimeEvent, SessionKeys};
		use codec::Decode;
		TestExternalities::new(RuntimeGenesisConfig::default().build_storage().unwrap())
			.execute_with(|| {
				System::set_block_number(1);
				let real = sp_runtime::AccountId32::new([1; 32]);
				let delegate = sp_runtime::AccountId32::new([2; 32]);
				let author = sp_runtime::AccountId32::new([3; 32]);
				Balances::mint_into(&real, 100 * ARGON).unwrap();
				Balances::mint_into(&delegate, ARGON).unwrap();
				Balances::mint_into(&author, ARGON).unwrap();
				Ownership::mint_into(&real, ARGON).unwrap();
				pallet_operational_accounts::IsOperationalAccountInviteOnly::<Runtime>::put(false);
				pallet_mining_slot::IsNextSlotBiddingOpen::<Runtime>::put(true);
				pallet_mining_slot::NextFrameId::<Runtime>::put(2);
				pallet_mining_slot::ArgonotsPerMiningSeat::<Runtime>::put(10_000u128);
				pallet_block_seal::LastBlockSealerInfo::<Runtime>::put(
					argon_primitives::BlockSealerInfo {
						block_author_account_id: author,
						block_vote_rewards_account: None,
						block_seal_authority: None,
					},
				);
				let proxies: frame_support::BoundedVec<
					_,
					<Runtime as pallet_proxy::Config>::MaxProxies,
				> = vec![pallet_proxy::ProxyDefinition {
					delegate: delegate.clone(),
					proxy_type: ProxyType::MiningBidRealPaysFee,
					delay: 0u32,
				}]
				.try_into()
				.unwrap();
				pallet_proxy::Proxies::<Runtime>::insert(&real, (proxies, 0u128));
				let keys =
					SessionKeys::decode(&mut sp_runtime::traits::TrailingZeroInput::zeroes())
						.unwrap();
				let low = ARGON;
				let high = 2 * ARGON;
				let hash = pallet_mining_slot::Pallet::<Runtime>::bid_commitment(
					2, &real, &real, low, high, &keys, [9; 32],
				);
				let commit = RuntimeCall::MiningSlot(pallet_mining_slot::Call::bid {
					target_frame_id: Some(2),
					mining_account_id: None,
					bid: low,
					keys: keys.clone(),
					max_hash: Some(hash),
				});
				let reveal = RuntimeCall::MiningSlot(pallet_mining_slot::Call::bid_max {
					target_frame_id: 2,
					mining_account_id: None,
					max: high,
					salt: Some([9; 32]),
				});
				let update = RuntimeCall::MiningSlot(pallet_mining_slot::Call::bid_max {
					target_frame_id: 2,
					mining_account_id: None,
					max: 3 * ARGON,
					salt: None,
				});
				let before_real = <Balances as frame_support::traits::Currency<sp_runtime::AccountId32>>::total_balance(&real);
				let before_delegate = <Balances as frame_support::traits::Currency<sp_runtime::AccountId32>>::total_balance(&delegate);
				for (block, inner) in [(1, commit), (2, reveal), (7, update)] {
					if block == 7 {
						System::set_block_number(6);
						argon_runtime::MiningSlot::on_finalize(6);
					}
					System::set_block_number(block);
					let call = RuntimeCall::Proxy(pallet_proxy::Call::proxy {
						real: sp_runtime::MultiAddress::Id(real.clone()),
						force_proxy_type: Some(ProxyType::MiningBidRealPaysFee),
						call: Box::new(inner),
					});
					let extension =
						CheckFeeWrapper::<Runtime, ChargeTransactionPayment<Runtime>>::from(
							ChargeTransactionPayment::from(0),
						);
					let mut info = call.get_dispatch_info();
					info.extension_weight = extension.weight(&call);
					let len = call.encoded_size();
					extension
						.test_run(
							RuntimeOrigin::signed(delegate.clone()),
							&call,
							&info,
							len,
							0,
							|origin| call.clone().dispatch(origin),
						)
						.unwrap()
						.unwrap();
					assert!(System::events().iter().any(|record| matches!(
						&record.event,
						RuntimeEvent::Proxy(pallet_proxy::Event::ProxyExecuted { result: Ok(()) })
					)));
					assert!(!System::events().iter().any(|record| matches!(
						&record.event,
						RuntimeEvent::Proxy(pallet_proxy::Event::ProxyExecuted { result: Err(_) })
					)));
					assert_eq!(
						pallet_mining_slot::HistoricalBidsPerSlot::<Runtime>::get()[0].bids_count,
						1
					);
					argon_runtime::MiningSlot::on_finalize(block);
				}
				assert!(!pallet_mining_slot::PendingBids::<Runtime>::contains_key(&real));
				assert_eq!(pallet_mining_slot::StandingBids::<Runtime>::get(&real).unwrap().max, 3 * ARGON);
				assert_eq!(
					Balances::total_balance_on_hold(&real),
					0
				);
				assert_eq!(<Balances as frame_support::traits::Currency<sp_runtime::AccountId32>>::total_balance(&delegate), before_delegate);
				let fees: Vec<_> = System::events()
					.iter()
					.filter_map(|record| match &record.event {
						RuntimeEvent::TransactionPayment(
							pallet_transaction_payment::Event::TransactionFeePaid {
								who,
								actual_fee,
								..
							},
						) => {
							assert_eq!(who, &real);
							Some(*actual_fee)
						},
						_ => None,
					})
					.collect();
				assert_eq!(fees.len(), 3);
				assert!(fees.iter().all(|fee| *fee > 0));
				assert_eq!(before_real - <Balances as frame_support::traits::Currency<sp_runtime::AccountId32>>::total_balance(&real), fees.iter().sum::<u128>() + low);

				let failed_batch = RuntimeCall::Utility(pallet_utility::Call::batch_all {
					calls: vec![
						RuntimeCall::MiningSlot(pallet_mining_slot::Call::bid_max {
							target_frame_id: 2,
							mining_account_id: None,
							max: 4 * ARGON,
							salt: None,
						}),
						RuntimeCall::Balances(pallet_balances::Call::transfer_allow_death {
							dest: sp_runtime::MultiAddress::Id(delegate),
							value: u128::MAX,
						}),
					],
				});
				assert!(failed_batch.dispatch(RuntimeOrigin::signed(real.clone())).is_err());
				assert_eq!(pallet_mining_slot::StandingBids::<Runtime>::get(&real).unwrap().max, 3 * ARGON);
				assert!(!System::events().iter().any(|record| matches!(
					&record.event,
					RuntimeEvent::MiningSlot(pallet_mining_slot::Event::BidMaxUpdated { max, .. }) if *max == 4 * ARGON
				)));

				System::set_block_number(8);
				let hash = argon_runtime::MiningSlot::bid_commitment(
					2, &real, &real, low, 4 * ARGON, &keys, [10; 32],
				);
				assert_ok!(argon_runtime::MiningSlot::bid(
					RuntimeOrigin::signed(real.clone()), low, keys, None, Some(2), Some(hash),
				));
				argon_runtime::MiningSlot::on_finalize(8);
				System::set_block_number(9);
				let failed_reveal = RuntimeCall::Utility(pallet_utility::Call::batch_all {
					calls: vec![
						RuntimeCall::MiningSlot(pallet_mining_slot::Call::bid_max {
							target_frame_id: 2,
							mining_account_id: None,
							max: 4 * ARGON,
							salt: Some([10; 32]),
						}),
						RuntimeCall::Balances(pallet_balances::Call::transfer_allow_death {
							dest: sp_runtime::MultiAddress::Id(sp_runtime::AccountId32::new([11; 32])),
							value: u128::MAX,
						}),
					],
				});
				assert_noop!(
					failed_reveal.dispatch(RuntimeOrigin::signed(real.clone())).map_err(|error| error.error),
				sp_runtime::DispatchError::Arithmetic(sp_runtime::ArithmeticError::Underflow)
				);
				assert!(pallet_mining_slot::RevealedBids::<Runtime>::get().is_empty());
				assert!(pallet_mining_slot::PendingBids::<Runtime>::get(&real).unwrap().max.is_none());
				assert_eq!(pallet_mining_slot::StandingBids::<Runtime>::get(&real).unwrap().max, low);
			});
	}

	#[test]
	fn mining_bid_activity_rolls_back_with_an_outer_batch() {
		use argon_runtime::{Ownership, SessionKeys};
		use codec::Decode;
		TestExternalities::new(RuntimeGenesisConfig::default().build_storage().unwrap())
			.execute_with(|| {
				System::set_block_number(1);
				let real = sp_runtime::AccountId32::new([1; 32]);
				let first = sp_runtime::AccountId32::new([3; 32]);
				let second = sp_runtime::AccountId32::new([4; 32]);
				let tail = sp_runtime::AccountId32::new([5; 32]);
				Balances::mint_into(&real, 100 * ARGON).unwrap();
				Ownership::mint_into(&real, ARGON).unwrap();
				pallet_operational_accounts::IsOperationalAccountInviteOnly::<Runtime>::put(false);
				pallet_mining_slot::IsNextSlotBiddingOpen::<Runtime>::put(true);
				pallet_mining_slot::NextFrameId::<Runtime>::put(2);
				pallet_mining_slot::ArgonotsPerMiningSeat::<Runtime>::put(10_000u128);
				let keys =
					SessionKeys::decode(&mut sp_runtime::traits::TrailingZeroInput::zeroes())
						.unwrap();
				let bid = |miner, amount| {
					RuntimeCall::MiningSlot(pallet_mining_slot::Call::bid {
						bid: amount,
						keys: keys.clone(),
						mining_account_id: Some(miner),
						target_frame_id: Some(2),
						max_hash: None,
					})
				};
				assert_ok!(bid(first.clone(), ARGON).dispatch(RuntimeOrigin::signed(real.clone())));
				let history = pallet_mining_slot::HistoricalBidsPerSlot::<Runtime>::get();
				assert_eq!(history[0].bids_count, 1);
				let retry = bid(second.clone(), ARGON);
				let batch = RuntimeCall::Utility(pallet_utility::Call::batch_all {
					calls: vec![retry.clone(), bid(second.clone(), 1), bid(tail.clone(), ARGON)],
				});
				assert_noop!(
					batch
						.dispatch(RuntimeOrigin::signed(real.clone()))
						.map_err(|error| error.error),
					pallet_mining_slot::Error::<Runtime>::InvalidBidAmount
				);
				assert_eq!(pallet_mining_slot::HistoricalBidsPerSlot::<Runtime>::get(), history);
				assert!(pallet_mining_slot::PendingBids::<Runtime>::contains_key(first));
				assert!(!pallet_mining_slot::PendingBids::<Runtime>::contains_key(&second));
				assert!(!pallet_mining_slot::PendingBids::<Runtime>::contains_key(tail));
				assert_ok!(retry.dispatch(RuntimeOrigin::signed(real)));
				assert_eq!(
					pallet_mining_slot::HistoricalBidsPerSlot::<Runtime>::get()[0].bids_count,
					2
				);
				assert!(pallet_mining_slot::PendingBids::<Runtime>::contains_key(second));
			});
	}

	#[test]
	fn mining_proxies_and_fee_sponsors_support_both_bid_steps() {
		use argon_primitives::TransactionSponsorProvider;
		use argon_runtime::{MiningBidProxyFeeSponsor, ProxyType, SessionKeys};
		use codec::Decode;
		use polkadot_sdk::frame_support::traits::InstanceFilter;
		TestExternalities::new(RuntimeGenesisConfig::default().build_storage().unwrap())
			.execute_with(|| {
				let real = sp_runtime::AccountId32::new([1; 32]);
				let delegate = sp_runtime::AccountId32::new([2; 32]);
				let keys =
					SessionKeys::decode(&mut sp_runtime::traits::TrailingZeroInput::zeroes())
						.unwrap();
				let calls = vec![
					RuntimeCall::MiningSlot(pallet_mining_slot::Call::bid {
						bid: 10_000,
						keys: keys.clone(),
						mining_account_id: None,
						target_frame_id: Some(2),
						max_hash: None,
					}),
					RuntimeCall::MiningSlot(pallet_mining_slot::Call::bid {
						target_frame_id: Some(2),
						mining_account_id: None,
						bid: 10_000,
						keys: keys.clone(),
						max_hash: Some([1; 32]),
					}),
					RuntimeCall::MiningSlot(pallet_mining_slot::Call::bid_max {
						target_frame_id: 2,
						mining_account_id: None,
						max: 20_000,
						salt: Some([1; 32]),
					}),
				];
				let unrelated = RuntimeCall::System(frame_system::Call::remark { remark: vec![] });
				for call in &calls {
					assert!(ProxyType::MiningBidRealPaysFee.filter(call));
				}
				assert!(!ProxyType::MiningBidRealPaysFee.filter(&unrelated));

				let proxies: frame_support::BoundedVec<
					_,
					<Runtime as pallet_proxy::Config>::MaxProxies,
				> = vec![pallet_proxy::ProxyDefinition {
					delegate: delegate.clone(),
					proxy_type: ProxyType::MiningBidRealPaysFee,
					delay: 0u32,
				}]
				.try_into()
				.unwrap();
				pallet_proxy::Proxies::<Runtime>::insert(&real, (proxies, 0u128));
				let mut sponsored = calls.clone();
				sponsored.push(RuntimeCall::Utility(pallet_utility::Call::batch_all { calls }));
				for call in sponsored {
					let outer = RuntimeCall::Proxy(pallet_proxy::Call::proxy {
						real: sp_runtime::MultiAddress::Id(real.clone()),
						force_proxy_type: Some(ProxyType::MiningBidRealPaysFee),
						call: Box::new(call),
					});
					let sponsor = MiningBidProxyFeeSponsor::<Runtime>::get_transaction_sponsor(
						&delegate, &outer,
					)
					.expect("mining call sponsored");
					assert_eq!(sponsor.payer, real);
					pallet_proxy::Proxies::<Runtime>::mutate(&real, |(proxies, _)| {
						proxies[0].delay = 1;
					});
					assert!(MiningBidProxyFeeSponsor::<Runtime>::get_transaction_sponsor(
						&delegate, &outer,
					)
					.is_none());
					pallet_proxy::Proxies::<Runtime>::mutate(&real, |(proxies, _)| {
						proxies[0].delay = 0;
					});
				}
				let outer = RuntimeCall::Proxy(pallet_proxy::Call::proxy {
					real: sp_runtime::MultiAddress::Id(real),
					force_proxy_type: Some(ProxyType::MiningBidRealPaysFee),
					call: Box::new(unrelated),
				});
				assert!(MiningBidProxyFeeSponsor::<Runtime>::get_transaction_sponsor(
					&delegate, &outer
				)
				.is_none());
			});
	}

	#[test]
	fn unused_fee_control_event_weight_is_refunded_to_the_payer() {
		TestExternalities::new(RuntimeGenesisConfig::default().build_storage().unwrap())
			.execute_with(|| {
				System::set_block_number(1);
				let payer = sp_runtime::AccountId32::new([1; 32]);
				Balances::mint_into(&payer, 100 * ARGON).unwrap();
				let author = sp_runtime::AccountId32::new([2; 32]);
				Balances::mint_into(&author, ARGON).unwrap();
				pallet_block_seal::LastBlockSealerInfo::<Runtime>::put(
					argon_primitives::BlockSealerInfo {
						block_author_account_id: author,
						block_vote_rewards_account: None,
						block_seal_authority: None,
					},
				);
				let call = RuntimeCall::System(frame_system::Call::remark { remark: vec![] });
				let extension = CheckFeeWrapper::<Runtime, ChargeTransactionPayment<Runtime>>::from(
					ChargeTransactionPayment::from(0),
				);
				let mut info = call.get_dispatch_info();
				info.extension_weight = extension.weight(&call);
				let event_weight =
					<Runtime as pallet_fee_control::Config>::WeightInfo::post_event();
				assert!(event_weight.ref_time() > 0);
				let len = call.encoded_size();
				let balance_before = Balances::balance(&payer);
				let (pre, _) = extension
					.validate_and_prepare(
						RuntimeOrigin::signed(payer.clone()),
						&call,
						&info,
						len,
						0,
					)
					.unwrap();
				let expected_post = PostDispatchInfo {
					actual_weight: Some(info.total_weight().saturating_sub(event_weight)),
					pays_fee: Pays::Yes,
				};
				let expected_fee =
					pallet_transaction_payment::Pallet::<Runtime>::compute_actual_fee(
						len as u32,
						&info,
						&expected_post,
						0,
					);
				let mut post_info = PostDispatchInfo::default();
				post_info.set_extension_weight(&info);

				CheckFeeWrapper::<Runtime, ChargeTransactionPayment<Runtime>>::post_dispatch(
					pre,
					&info,
					&mut post_info,
					len,
					&Ok(()),
				)
				.unwrap();

				assert_eq!(Balances::balance(&payer), balance_before - expected_fee);
				assert_eq!(post_info.actual_weight, expected_post.actual_weight);
			});
	}
}

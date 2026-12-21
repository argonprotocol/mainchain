use super::mock::{
	account, authorized_call, enroll, externalities, link_accounts, link_accounts_call,
	register_proxy, registration, registration_minimums, set_vault_delegate, sign_call, signed,
};
use crate::*;
use argon_primitives::{
	block_seal::MiningRegistration,
	notary::NotaryMeta,
	notebook::{ChainTransfer, NotebookHeader},
	treasury::{CollectSource, TreasuryPositionProvider, TreasuryPositionProviderWeightInfo},
	AssetKind, BitcoinFissionMinting, NotebookEventHandler, SourceChain,
};
use frame_support::{assert_noop, assert_ok, traits::Hooks};
use pallet_account_commitments::{
	Call as CommitmentCall, CommitmentTerms, CommitmentsByDefaultAccount, Error as CommitmentError,
	HoldReason, InvestmentHistoryBackfilledToBlock, InvestmentHistoryImport,
	PendingWithdrawalsByTransferId, ProgramState, ProgramStatus, WithdrawableFunds,
	WithdrawableFundsByAccountAndMaturityFrame, WithdrawalNoticeSlotsByAccount,
	WithdrawalTransferId,
};
use pallet_account_security::Error as SecurityError;
use pallet_balances::Call as BalancesCall;
use pallet_crosschain_transfer::{
	Call as BridgeCall, ChainConfig, ChainConfigBySourceChain,
	CurrentTransferOutMicrogonsPerArgonotByDestinationChain, TransferOutById,
};
use pallet_ethereum_verifier::{
	types::ExecutionHeaderAnchor, ExecutionHeaderAnchors, LatestExecutionHeaderAnchorBlockHash,
};
use pallet_localchain_transfer::{Call as LocalchainCall, PendingTransfersOut};
use pallet_mining_slot::{
	MinersByCohort, NewlyStartedFrameId, NextFrameId, ReleasedMinersByAccountId,
};
use pallet_operational_accounts::{ActivationRewardByAccount, OperationalAccounts as Groups};
use pallet_price_index::{HistoricArgonotAverageByFrame, HistoricArgonotFloorByFrame};
use pallet_treasury::RewardReserves;
use pallet_treasury_positions::{
	CollectTotals, PositionsByAccount, ProviderWeightAdapter as TreasuryPositionWeights,
};
use pallet_utility::Call as UtilityCall;
use sp_core::{ed25519, H160};
use sp_runtime::{traits::Dispatchable, Permill};

#[test]
fn operator_signup_preserves_commitments_principal_and_withdrawal_notices() {
	for notice_frames in [90, CommitmentMaxNoticeFrames::get()] {
		externalities().execute_with(|| {
			registration_minimums(account(1));
			set_vault_delegate(1, account(5), account(4));
			for (seed, frames) in [(1, notice_frames), (4, 90), (5, 90), (6, 90)] {
				assert_ok!(AccountCommitments::set_commitment(
					RuntimeOrigin::signed(account(seed)),
					Some(CommitmentTerms { notice_frames: frames })
				));
			}
			for (seed, value) in [(1, 50 * ARGON), (4, 5 * ARGON)] {
				let payment = RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
					dest: account(seed).into(),
					value,
				});
				assert_ok!(
					TransactionalCall::from(payment).dispatch(RuntimeOrigin::signed(account(8)))
				);
			}
			let frame = MiningSlot::current_frame_id();
			let vault_maturity = frame + notice_frames;
			let fee_maturity = frame + 90;
			for (seed, amount) in [(1, 10 * ARGON), (4, 2 * ARGON)] {
				assert_ok!(AccountCommitments::request_withdrawable_funds(
					RuntimeOrigin::signed(account(seed)),
					AssetKind::Argon,
					amount
				));
			}
			let vault_notice = WithdrawableFundsByAccountAndMaturityFrame::<Runtime>::get(
				account(1),
				(AssetKind::Argon, vault_maturity),
			);
			let fee_notice = WithdrawableFundsByAccountAndMaturityFrame::<Runtime>::get(
				account(4),
				(AssetKind::Argon, fee_maturity),
			);
			NextFrameId::<Runtime>::put(frame + 21);

			let pallet_operational_accounts::Registration::V2(mut package) = registration(5, 1, 6);
			package.consent.linked_accounts = vec![account(4)].try_into().unwrap();
			let signup =
				RuntimeCall::OperationalAccounts(pallet_operational_accounts::Call::register {
					registration: pallet_operational_accounts::Registration::V2(package),
				});
			let without_fee_consent = sign_call(signup.clone(), &[5, 1, 6]);
			assert_noop!(
				without_fee_consent.dispatch(RuntimeOrigin::signed(account(5))),
				SecurityError::<Runtime>::ApprovalRequired
			);
			let approved = sign_call(signup, &[5, 1, 6, 4]);
			assert_ok!(Executive::apply_extrinsic(signed(5, approved)).unwrap());

			let year = CommitmentTerms { notice_frames: CommitmentMaxNoticeFrames::get() };
			for seed in [1, 4, 5, 6] {
				assert_eq!(AccountCommitments::active_commitment(&account(seed)), Some(year));
				assert_eq!(AccountCommitments::reward_share(&account(seed)), Permill::one());
			}
			let group = CommitmentsByDefaultAccount::<Runtime>::get(account(1));
			let expected_change_frame = if notice_frames == year.notice_frames {
				frame
			} else {
				MiningSlot::current_frame_id()
			};
			assert_eq!(group.commitment.unwrap().changed_at_frame, expected_change_frame);
			assert_eq!(group.transfer_in_value_in_microgons, 55 * ARGON);
			assert_eq!(group.reserved_withdrawable_value_in_microgons, 12 * ARGON);
			for seed in [4, 5, 6] {
				assert!(!CommitmentsByDefaultAccount::<Runtime>::contains_key(account(seed)));
			}
			for (seed, maturity, notice, amount) in [
				(1, vault_maturity, vault_notice, 10 * ARGON),
				(4, fee_maturity, fee_notice, 2 * ARGON),
			] {
				assert_eq!(
					WithdrawableFundsByAccountAndMaturityFrame::<Runtime>::get(
						account(seed),
						(AssetKind::Argon, maturity)
					),
					notice
				);
				assert_eq!(
					Balances::balance_on_hold(
						&HoldReason::WithdrawableFunds.into(),
						&account(seed)
					),
					amount
				);
			}
			assert_noop!(
				AccountCommitments::set_commitment(RuntimeOrigin::signed(account(1)), None),
				CommitmentError::<Runtime>::OperatorCommitmentRequired
			);
		});
	}
}

#[test]
fn an_operator_with_one_primary_wallet_cannot_join_another_fee_group_before_activation() {
	externalities().execute_with(|| {
		ProgramState::<Runtime>::put(ProgramStatus::Inactive);
		registration_minimums(account(1));
		assert_ok!(OperationalAccounts::register(
			RuntimeOrigin::signed(account(1)),
			registration(1, 1, 1)
		));
		set_vault_delegate(1, account(7), account(1));
		let consent = sign_call(link_accounts_call(7, &[1]), &[1]);
		assert_noop!(
			consent.dispatch(RuntimeOrigin::signed(account(7))),
			CommitmentError::<Runtime>::AccountAlreadyCommitted
		);
		assert_eq!(AccountSecurity::default_account(&account(1)), account(1));
		assert_ok!(AccountCommitments::activate(RuntimeOrigin::root()));
		assert_eq!(
			AccountCommitments::active_commitment(&account(1)),
			Some(CommitmentTerms { notice_frames: CommitmentMaxNoticeFrames::get() })
		);
	});
}

#[test]
fn commitment_signup_charges_for_registration_and_preserves_fee_wallet_consent() {
	for consented in [false, true] {
		externalities().execute_with(|| {
			let owner = account(1);
			set_vault_delegate(1, owner.clone(), account(8));
			register_proxy(owner.clone(), account(9), ProxyType::MiningBidRealPaysFee, 0);
			if consented {
				let consent = sign_call(link_accounts_call(1, &[8, 9]), &[8, 9]);
				assert_ok!(consent.dispatch(RuntimeOrigin::signed(owner.clone())));
			}

			let signup = RuntimeCall::AccountCommitments(CommitmentCall::set_commitment {
				terms: Some(CommitmentTerms { notice_frames: 365 }),
			});
			let balance = Balances::free_balance(&owner);
			assert_ok!(Executive::apply_extrinsic(signed(1, signup)).unwrap());
			let fee = System::events()
				.into_iter()
				.find_map(|record| match record.event {
					RuntimeEvent::TransactionPayment(
						pallet_transaction_payment::Event::TransactionFeePaid {
							actual_fee, ..
						},
					) => Some(actual_fee),
					_ => None,
				})
				.unwrap();
			// Signup must not charge the replacement of a maximum-size fee-wallet group.
			assert!(fee < ARGON / 100, "commitment signup charged {fee} microgons");
			assert_eq!(Balances::free_balance(&owner), balance - fee);
			assert!(CommitmentsByDefaultAccount::<Runtime>::get(&owner).commitment.is_some());
			assert_eq!(
				pallet_account_security::ManagedWalletOwnerByAccount::<Runtime>::get(&owner),
				Some(owner.clone())
			);
			for wallet in [account(8), account(9)] {
				let expected = if consented { owner.clone() } else { wallet.clone() };
				assert_eq!(AccountSecurity::default_account(&wallet), expected);
			}
		});
	}
}

#[test]
fn uncommitted_native_transfers_do_not_require_activation_or_imported_history() {
	for activated in [false, true] {
		for (asset, payment) in [
			(
				AssetKind::Argon,
				RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
					dest: account(4).into(),
					value: ARGON,
				}),
			),
			(
				AssetKind::Argon,
				RuntimeCall::Balances(BalancesCall::transfer_allow_death {
					dest: account(4).into(),
					value: ARGON,
				}),
			),
			(
				AssetKind::Argon,
				RuntimeCall::Balances(BalancesCall::transfer_all {
					dest: account(4).into(),
					keep_alive: false,
				}),
			),
			(
				AssetKind::Argonot,
				RuntimeCall::Ownership(BalancesCall::transfer_keep_alive {
					dest: account(4).into(),
					value: ARGON,
				}),
			),
			(
				AssetKind::Argonot,
				RuntimeCall::Ownership(BalancesCall::transfer_allow_death {
					dest: account(4).into(),
					value: ARGON,
				}),
			),
			(
				AssetKind::Argonot,
				RuntimeCall::Ownership(BalancesCall::transfer_all {
					dest: account(4).into(),
					keep_alive: false,
				}),
			),
		] {
			externalities().execute_with(|| {
				if !activated {
					ProgramState::<Runtime>::kill();
				}
				InvestmentHistoryBackfilledToBlock::<Runtime>::put(43);
				NextFrameId::<Runtime>::put(3);
				let frame = MiningSlot::current_frame_id().saturating_sub(1);
				HistoricArgonotAverageByFrame::<Runtime>::mutate(|prices| {
					prices.try_insert(frame, 2 * ARGON).unwrap();
				});
				assert_ok!(Ownership::force_set_balance(
					RuntimeOrigin::root(),
					account(6).into(),
					100 * ARGON
				));

				let before = match asset {
					AssetKind::Argon => Balances::free_balance(account(4)),
					AssetKind::Argonot => Ownership::free_balance(account(4)),
				};
				assert_ok!(Executive::apply_extrinsic(signed(6, payment)).unwrap());
				let received = match asset {
					AssetKind::Argon => Balances::free_balance(account(4)) - before,
					AssetKind::Argonot => Ownership::free_balance(account(4)) - before,
				};
				assert!(received >= ARGON);
				let value = match asset {
					AssetKind::Argon => received,
					AssetKind::Argonot => received * 2,
				};
				let sender = CommitmentsByDefaultAccount::<Runtime>::get(account(6));
				assert!(sender.commitment.is_none());
				assert_eq!(sender.transfer_out_value_in_microgons, value);
				assert_eq!(sender.reserved_withdrawable_value_in_microgons, 0);
				assert_eq!(
					CommitmentsByDefaultAccount::<Runtime>::get(account(4))
						.transfer_in_value_in_microgons,
					value
				);
			});
		}
	}
}

#[test]
fn uncommitted_gateway_requests_do_not_require_activation_or_imported_history() {
	for activated in [false, true] {
		for asset in [AssetKind::Argon, AssetKind::Argonot] {
			externalities().execute_with(|| {
				if !activated {
					ProgramState::<Runtime>::kill();
				}
				InvestmentHistoryBackfilledToBlock::<Runtime>::put(43);
				NextFrameId::<Runtime>::put(3);
				let chain = SourceChain::Ethereum;
				ChainConfigBySourceChain::<Runtime>::insert(
					chain,
					ChainConfig::Evm {
						chain_id: 1,
						gateway: H160::repeat_byte(1),
						argon_token: H160::repeat_byte(2),
						argonot_token: H160::repeat_byte(3),
					},
				);
				CurrentTransferOutMicrogonsPerArgonotByDestinationChain::<Runtime>::insert(
					chain, ARGON,
				);
				let frame = MiningSlot::current_frame_id();
				HistoricArgonotFloorByFrame::<Runtime>::mutate(|prices| {
					prices.try_insert(frame, ARGON).unwrap();
				});
				HistoricArgonotAverageByFrame::<Runtime>::mutate(|prices| {
					prices.try_insert(frame.saturating_sub(1), 2 * ARGON).unwrap();
				});
				assert_ok!(Ownership::force_set_balance(
					RuntimeOrigin::root(),
					account(6).into(),
					100 * ARGON
				));
				let hash = H256::repeat_byte(4);
				ExecutionHeaderAnchors::<Runtime>::insert(
					hash,
					ExecutionHeaderAnchor {
						block_number: 100,
						timestamp_millis: 0,
						block_hash: hash,
						parent_hash: H256::zero(),
						state_root: H256::zero(),
						receipts_root: H256::zero(),
					},
				);

				let payment = RuntimeCall::CrosschainTransfer(BridgeCall::transfer_out {
					destination_chain: chain,
					destination_account: H160::repeat_byte(9),
					asset,
					amount: 10 * ARGON,
				});
				assert_noop!(
					TransactionalCall::from(payment.clone())
						.dispatch(RuntimeOrigin::signed(account(6))),
					pallet_crosschain_transfer::Error::<Runtime>::MissingVerifiedExecutionBlock
				);
				LatestExecutionHeaderAnchorBlockHash::<Runtime>::put(hash);
				assert_ok!(Executive::apply_extrinsic(signed(6, payment)).unwrap());
				let id = TransferOutById::<Runtime>::iter_keys().next().unwrap();
				let pending = PendingWithdrawalsByTransferId::<Runtime>::get(
					WithdrawalTransferId::Gateway(id),
				)
				.unwrap();
				let units = 10 * ARGON + CrosschainTransfer::transfer_out_tip(10 * ARGON);
				let value = match asset {
					AssetKind::Argon => units,
					AssetKind::Argonot => units * 2,
				};
				assert!(pending.funds_by_maturity_frame.is_empty());
				assert_eq!(pending.value_in_microgons, value);
				let record = CommitmentsByDefaultAccount::<Runtime>::get(account(6));
				assert!(record.commitment.is_none());
				assert_eq!(record.transfer_out_value_in_microgons, 0);
				assert_eq!(record.reserved_withdrawable_value_in_microgons, value);
			});
		}
	}
}

#[test]
fn uncommitted_localchain_transfers_settle_and_refund_while_history_is_incomplete() {
	for activated in [false, true] {
		externalities().execute_with(|| {
			if !activated {
				ProgramState::<Runtime>::kill();
			}
			InvestmentHistoryBackfilledToBlock::<Runtime>::put(43);
			assert_ok!(Notaries::propose(
				RuntimeOrigin::signed(account(8)),
				NotaryMeta {
					name: "uncommitted transfer test".into(),
					public: Default::default(),
					hosts: Default::default(),
				}
			));
			assert_ok!(Notaries::activate(RuntimeOrigin::root(), account(8)));
			let payment = RuntimeCall::LocalchainTransfer(LocalchainCall::send_to_localchain {
				amount: 3 * ARGON,
				notary_id: 1,
			});
			assert_ok!(Executive::apply_extrinsic(signed(6, payment.clone())).unwrap());
			let pending = PendingTransfersOut::<Runtime>::get(1).unwrap();
			let mut header = NotebookHeader {
				notary_id: 1,
				notebook_number: 1,
				tick: pending.expiration_tick + 1,
				chain_transfers: Default::default(),
				changed_accounts_root: H256::zero(),
				changed_account_origins: Default::default(),
				version: 1,
				tax: 0,
				block_voting_power: 0,
				blocks_with_votes: Default::default(),
				block_votes_root: H256::zero(),
				secret_hash: H256::zero(),
				parent_secret: None,
				block_votes_count: 0,
				domains: Default::default(),
			};
			if !activated {
				assert_ok!(AccountCommitments::activate(RuntimeOrigin::root()));
			}

			let before_refund = Balances::free_balance(account(6));
			pallet_ticks::CurrentTick::<Runtime>::put(header.tick);
			LocalchainTransfer::notebook_submitted(&header);
			assert_eq!(Balances::free_balance(account(6)), before_refund + 3 * ARGON);
			let refunded = CommitmentsByDefaultAccount::<Runtime>::get(account(6));
			assert_eq!(refunded.reserved_withdrawable_value_in_microgons, 0);
			assert_eq!(refunded.transfer_out_value_in_microgons, 0);

			assert_ok!(Executive::apply_extrinsic(signed(6, payment)).unwrap());
			header.notebook_number += 1;
			header.tick += 1;
			header
				.chain_transfers
				.try_push(ChainTransfer::ToLocalchain { transfer_id: 2 })
				.unwrap();
			pallet_ticks::CurrentTick::<Runtime>::put(header.tick);
			LocalchainTransfer::notebook_submitted(&header);
			LocalchainTransfer::notebook_submitted(&header);
			let settled = CommitmentsByDefaultAccount::<Runtime>::get(account(6));
			assert!(settled.commitment.is_none());
			assert_eq!(settled.reserved_withdrawable_value_in_microgons, 0);
			assert_eq!(settled.transfer_out_value_in_microgons, 3 * ARGON);
			assert_eq!(PendingWithdrawalsByTransferId::<Runtime>::iter().count(), 0);
			assert_eq!(PendingTransfersOut::<Runtime>::iter().count(), 0);
		});
	}
}

#[test]
fn collect_pays_full_earnings_until_activation() {
	externalities().execute_with(|| {
		ProgramState::<Runtime>::kill();
		let owner = account(6);
		let before = Balances::free_balance(&owner);

		assert_ok!(TreasuryPositions::fund(CollectSource::Bonds, 100 * ARGON));
		assert_ok!(TreasuryPositions::accrue(&owner, CollectSource::Bonds, 100 * ARGON));
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(owner.clone())));
		assert_eq!(Balances::free_balance(&owner), before + 100 * ARGON);

		assert_ok!(AccountCommitments::activate(RuntimeOrigin::root()));
		assert_eq!(ProgramState::<Runtime>::get(), ProgramStatus::Active);
		assert_ok!(TreasuryPositions::fund(CollectSource::Bonds, 100 * ARGON));
		assert_ok!(TreasuryPositions::accrue(&owner, CollectSource::Bonds, 100 * ARGON));
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(owner.clone())));
		assert_eq!(Balances::free_balance(&owner), before + 150 * ARGON);
	});
}

#[test]
fn automatic_mining_recovery_fits_the_frame_block_budget() {
	let weight = TreasuryPositionWeights::<Runtime>::allocate_mining_mint();
	let budget = <Runtime as frame_system::Config>::BlockWeights::get()
		.max_block
		.saturating_div(2);
	assert!(
		weight.all_lte(budget),
		"Mining frame settlement exceeds half the block budget: {weight:?} > {budget:?}"
	);
}

// This boundary uses real Mint, MiningSlot account selection and Positions custody. A provider
// mock cannot catch paying the incoming cohort or omitting the retiring miner's closing rewards.
#[test]
fn mint_frame_close_pays_recovery_before_replacing_the_earning_seats() {
	externalities().execute_with(|| {
		let owner = account(6);
		let incoming = account(7);
		let retiring = MiningRegistration {
			account_id: account(9),
			external_funding_account: Some(owner.clone()),
			bid: 100 * ARGON,
			argonots: 0,
			authority_keys: SessionKeys {
				grandpa: ed25519::Public::from_raw([11; 32]).into(),
				block_seal_authority: ed25519::Public::from_raw([12; 32]).into(),
			},
			starting_frame_id: 1,
			bid_at_tick: 0,
		};
		assert_ok!(TreasuryPositions::mining_seats_changed(&owner, 0, 1, 0, 100 * ARGON));
		ReleasedMinersByAccountId::<Runtime>::mutate(|miners| {
			miners.try_insert(account(9), retiring.clone()).unwrap();
		});
		MinersByCohort::<Runtime>::mutate(2, |miners| {
			miners
				.try_push(MiningRegistration {
					account_id: account(8),
					external_funding_account: Some(incoming.clone()),
					bid: 200 * ARGON,
					starting_frame_id: 2,
					..retiring
				})
				.unwrap();
		});

		NextFrameId::<Runtime>::put(3);
		NewlyStartedFrameId::<Runtime>::put(2);

		// The closing block's subsidy arrives after MiningSlot has exposed the new cohort.
		HistoricArgonotAverageByFrame::<Runtime>::mutate(|prices| {
			prices.try_insert(1, 2 * ARGON).unwrap();
		});
		let balance = <Balances as InspectT<AccountId>>::balance(&owner);
		let argonot_balance = <Ownership as InspectT<AccountId>>::balance(&owner);
		assert_ok!(TreasuryPositions::mint_mining_reward(
			&owner,
			CollectSource::MiningEarnings,
			10 * ARGON
		));
		assert_ok!(TreasuryPositions::mint_mining_reward(
			&owner,
			CollectSource::MiningArgonots,
			5 * ARGON
		));
		assert_eq!(<Balances as InspectT<AccountId>>::balance(&owner), balance);
		Mint::on_finalize(1);
		// ARGON covers the frame's bid cost, leaving all ARGNOT rewards for Collect.
		assert_eq!(<Balances as InspectT<AccountId>>::balance(&owner), balance + 10 * ARGON);
		assert_eq!(<Ownership as InspectT<AccountId>>::balance(&owner), argonot_balance);
		let retired = PositionsByAccount::<Runtime>::get(&owner).unwrap();
		assert_eq!(retired.mining_seats, 0);
		assert_eq!(retired.mining_cost_basis_microgons, 0);
		assert_eq!(retired.collect_accrued.mining_earnings, 0);
		assert_eq!(retired.collect_accrued.mining_micronots, 5 * ARGON);
		assert_eq!(CollectTotals::<Runtime>::get().funded.mining_earnings, 0);
		assert_eq!(CollectTotals::<Runtime>::get().funded.mining_micronots, 5 * ARGON);
		let activated = PositionsByAccount::<Runtime>::get(incoming).unwrap();
		assert_eq!(activated.mining_seats, 1);
		assert_eq!(activated.mining_cost_basis_microgons, 200 * ARGON);
		Mint::on_finalize(1);
		assert_eq!(PositionsByAccount::<Runtime>::get(&owner), Some(retired));
		assert_eq!(<Balances as InspectT<AccountId>>::balance(&owner), balance + 10 * ARGON);
		assert_eq!(<Ownership as InspectT<AccountId>>::balance(&owner), argonot_balance);
	});
}

#[test]
fn both_asset_exits_require_notice_and_security_approval() {
	externalities().execute_with(|| {
		link_accounts(account(5), account(1), account(6));
		enroll(1, 2, 3);
		let terms = Some(CommitmentTerms { notice_frames: CommitmentMaxNoticeFrames::get() });
		let set = RuntimeCall::AccountCommitments(CommitmentCall::set_commitment { terms });
		let payment = RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
			dest: account(4).into(),
			value: 10 * ARGON,
		});
		let batch = RuntimeCall::Utility(UtilityCall::batch_all {
			calls: vec![set.into(), payment.clone().into()],
		});
		assert_eq!(
			Executive::apply_extrinsic(signed(1, batch.clone())),
			Err(SecurityError::<Runtime>::ApprovalRequired.into())
		);
		let recipient_before = Balances::free_balance(account(4));
		assert_ok!(Executive::apply_extrinsic(signed(2, authorized_call(1, batch))).unwrap());
		System::assert_has_event(
			pallet_account_security::Event::<Runtime>::Executed {
				account: account(1),
				nonce: 1,
				result: Err(CommitmentError::<Runtime>::InsufficientNotice.into()),
			}
			.into(),
		);
		assert!(AccountCommitments::active_commitment(&account(1)).is_none());
		assert_eq!(Balances::free_balance(account(4)), recipient_before);

		let signup = RuntimeCall::AccountCommitments(CommitmentCall::set_commitment { terms });
		let notice = RuntimeCall::AccountCommitments(CommitmentCall::request_withdrawable_funds {
			asset: AssetKind::Argon,
			amount: 10 * ARGON,
		});
		let batch = RuntimeCall::Utility(UtilityCall::batch_all {
			calls: vec![signup.into(), notice.into()],
		});
		assert_ok!(Executive::apply_extrinsic(signed(2, authorized_call(1, batch))).unwrap());
		let maturity_frame = MiningSlot::current_frame_id() + CommitmentMaxNoticeFrames::get();
		NextFrameId::<Runtime>::put(maturity_frame + 1);
		assert_ok!(
			Executive::apply_extrinsic(signed(2, authorized_call(1, payment.clone()))).unwrap()
		);
		assert_eq!(Balances::free_balance(account(4)), recipient_before + 10 * ARGON);

		let internal = RuntimeCall::Ownership(BalancesCall::transfer_all {
			dest: account(6).into(),
			keep_alive: true,
		});
		assert_ok!(AccountSecurity::ensure_authorized(&account(1), &internal));
		let bridge = RuntimeCall::CrosschainTransfer(BridgeCall::transfer_out {
			destination_chain: SourceChain::Ethereum,
			asset: AssetKind::Argonot,
			destination_account: H160::repeat_byte(1),
			amount: ARGON,
		});
		let localchain = RuntimeCall::LocalchainTransfer(LocalchainCall::send_to_localchain {
			amount: ARGON,
			notary_id: 1,
		});
		for exit in [bridge, localchain, payment.clone()] {
			assert_eq!(
				AccountSecurity::ensure_authorized(&account(6), &exit),
				Err(SecurityError::<Runtime>::ApprovalRequired)
			);
		}
		let approved = authorized_call(6, payment.clone());
		let before = Balances::free_balance(account(4));
		assert_ok!(Executive::apply_extrinsic(signed(2, approved)).unwrap());
		assert_eq!(Balances::free_balance(account(4)), before);
		System::assert_has_event(
			pallet_account_security::Event::<Runtime>::Executed {
				account: account(6),
				nonce: 4,
				result: Err(CommitmentError::<Runtime>::InsufficientNotice.into()),
			}
			.into(),
		);

		let maturity_frame = MiningSlot::current_frame_id() + CommitmentMaxNoticeFrames::get();
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			RuntimeOrigin::signed(account(6)),
			AssetKind::Argon,
			10 * ARGON
		));
		pallet_mining_slot::NextFrameId::<Runtime>::put(maturity_frame + 1);
		let withdraw = payment;
		assert_eq!(
			Executive::apply_extrinsic(signed(6, withdraw.clone())),
			Err(SecurityError::<Runtime>::ApprovalRequired.into())
		);
		let before = Balances::free_balance(account(4));
		assert_ok!(Executive::apply_extrinsic(signed(2, authorized_call(6, withdraw))).unwrap());
		assert_eq!(Balances::free_balance(account(4)), before + 10 * ARGON);
		assert!(AccountCommitments::active_commitment(&account(6)).is_some());

		// ARGONOT needs both a matured withdrawal notice and exit approval.
		assert_ok!(Ownership::mint_into(&account(6), 10 * ARGON));
		let frame = MiningSlot::current_frame_id();
		HistoricArgonotAverageByFrame::<Runtime>::mutate(|prices| {
			prices.try_insert(frame.saturating_sub(1), 2 * ARGON).unwrap();
		});
		let payment = RuntimeCall::Ownership(BalancesCall::transfer_keep_alive {
			dest: account(4).into(),
			value: ARGON,
		});
		let outgoing =
			CommitmentsByDefaultAccount::<Runtime>::get(account(1)).transfer_out_value_in_microgons;
		assert_eq!(
			Executive::apply_extrinsic(signed(6, payment.clone())),
			Err(SecurityError::<Runtime>::ApprovalRequired.into())
		);
		assert_ok!(
			Executive::apply_extrinsic(signed(2, authorized_call(6, payment.clone()))).unwrap()
		);
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(account(1)).transfer_out_value_in_microgons,
			outgoing
		);
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			RuntimeOrigin::signed(account(6)),
			AssetKind::Argonot,
			ARGON
		));
		let maturity = frame + CommitmentMaxNoticeFrames::get();
		pallet_mining_slot::NextFrameId::<Runtime>::put(maturity + 1);
		HistoricArgonotAverageByFrame::<Runtime>::mutate(|prices| {
			prices.try_insert(maturity.saturating_sub(1), 2 * ARGON).unwrap();
		});
		assert_ok!(Executive::apply_extrinsic(signed(2, authorized_call(6, payment))).unwrap());
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(account(1)).transfer_out_value_in_microgons,
			outgoing + 2 * ARGON
		);
		assert_eq!(WithdrawalNoticeSlotsByAccount::<Runtime>::get(account(6)), 0);
		assert_eq!(
			Ownership::balance_on_hold(&HoldReason::WithdrawableFunds.into(), &account(6)),
			0
		);
	});
}

#[test]
fn bitcoin_payouts_below_target_follow_commitment_and_remain_forfeitable_earnings() {
	externalities().execute_with(|| {
		let owner = account(1);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(owner.clone()),
			Some(CommitmentTerms { notice_frames: CommitmentMaxNoticeFrames::get() })
		));
		CommitmentsByDefaultAccount::<Runtime>::mutate(&owner, |record| {
			record.transfer_in_value_in_microgons = 100 * ARGON;
		});
		pallet_price_index::Current::<Runtime>::put(argon_primitives::PriceIndex {
			btc_usd_price: FixedU128::from_u32(60_000),
			argonot_usd_price: FixedU128::one(),
			argon_usd_price: FixedU128::from_rational(9, 10),
			argon_usd_target_price: FixedU128::one(),
			argon_time_weighted_average_liquidity: 1_000 * ARGON,
			tick: Ticks::current_tick(),
			usdc_usd_price: None,
			stabilizer_pool_sqrt_price_x96: None,
		});
		// A full scan must reach an eligible owner behind distinct uncommitted wallets.
		let paused_mints = MaxPendingMintPayoutWindowSize::get() - 1;
		for index in 0..paused_mints {
			let mut bytes = [42u8; 32];
			bytes[..4].copy_from_slice(&index.to_le_bytes());
			assert_ok!(Mint::request_mint(
				&AccountId::from(bytes),
				0,
				u64::from(index),
				100 * ARGON
			));
		}
		assert_ok!(Mint::request_mint(&owner, 0, u64::from(paused_mints), 100 * ARGON));
		let weight = Mint::on_initialize(1);
		assert!(weight.all_lte(MaxBelowTargetBitcoinMintWeightPerBlock::get()));
		assert_eq!(Balances::balance(&owner), 110 * ARGON);
		assert_eq!(Balances::balance(&account(2)), 100 * ARGON);
		assert_eq!(pallet_mint::MintedBitcoinMicrogons::<Runtime>::get(), 10 * ARGON);
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(&owner).available_investment_in_microgons(),
			100 * ARGON
		);

		// Half the principal requires forfeiting half the new Bitcoin-mint earnings.
		assert_noop!(
			AccountCommitments::approve_principal_exit(
				RuntimeOrigin::signed(owner.clone()),
				AssetKind::Argon,
				50 * ARGON,
				5 * ARGON - 1,
				0
			),
			CommitmentError::<Runtime>::InsufficientForfeiture
		);
		assert_ok!(AccountCommitments::approve_principal_exit(
			RuntimeOrigin::signed(owner.clone()),
			AssetKind::Argon,
			50 * ARGON,
			5 * ARGON,
			0
		));
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(&owner).forfeited_earnings_in_microgons,
			5 * ARGON
		);
		NextFrameId::<Runtime>::put(2);
		Mint::on_initialize(2);
		assert_eq!(
			pallet_mint::PendingBitcoinMintsByIndex::<Runtime>::get(u64::from(paused_mints))
				.unwrap()
				.remaining_amount,
			90 * ARGON
		);

		assert_ok!(AccountCommitments::commit_withdrawable_funds(
			RuntimeOrigin::signed(owner.clone()),
			AssetKind::Argon,
			50 * ARGON
		));
		NextFrameId::<Runtime>::put(3);
		Mint::on_initialize(3);
		assert_eq!(
			pallet_mint::PendingBitcoinMintsByIndex::<Runtime>::get(u64::from(paused_mints))
				.unwrap()
				.remaining_amount,
			80 * ARGON
		);
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(owner).transfer_in_value_in_microgons,
			100 * ARGON
		);
	});
}

#[test]
fn principal_exit_requires_approval_and_an_atomic_batch_rolls_back_the_burn() {
	externalities().execute_with(|| {
		link_accounts(account(5), account(1), account(6));
		enroll(1, 2, 3);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(account(1)),
			Some(CommitmentTerms { notice_frames: CommitmentMaxNoticeFrames::get() })
		));
		CommitmentsByDefaultAccount::<Runtime>::mutate(account(1), |record| {
			record.transfer_in_value_in_microgons = 205 * ARGON;
			record.investment_history_backfilled_to_block = Some(0);
		});
		let early = RuntimeCall::AccountCommitments(CommitmentCall::approve_principal_exit {
			asset: AssetKind::Argon,
			amount: 10 * ARGON,
			burn_argons: 10 * ARGON,
			burn_argonots: 0,
		});
		assert_eq!(
			Executive::apply_extrinsic(signed(6, early.clone())),
			Err(SecurityError::<Runtime>::ApprovalRequired.into())
		);
		let balances_before = <Balances as InspectT<AccountId>>::total_balance(&account(6));
		let batch = RuntimeCall::Utility(UtilityCall::batch_all {
			calls: vec![
				early.clone().into(),
				RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
					dest: account(4).into(),
					value: 2_000 * ARGON,
				})
				.into(),
			],
		});
		assert_ok!(Executive::apply_extrinsic(signed(2, authorized_call(6, batch))).unwrap());
		assert_eq!(<Balances as InspectT<AccountId>>::total_balance(&account(6)), balances_before);
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(account(1))
				.available_investment_in_microgons(),
			205 * ARGON
		);
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(account(1)).forfeited_earnings_in_microgons,
			0
		);
		assert!(WithdrawableFundsByAccountAndMaturityFrame::<Runtime>::iter_prefix(account(6))
			.next()
			.is_none());
		System::assert_has_event(
			pallet_account_security::Event::<Runtime>::Executed {
				account: account(6),
				nonce: 1,
				result: Err(CommitmentError::<Runtime>::InsufficientNotice.into()),
			}
			.into(),
		);

		assert_ok!(Executive::apply_extrinsic(signed(2, authorized_call(6, early))).unwrap());
		assert_eq!(
			<Balances as InspectT<AccountId>>::total_balance(&account(6)),
			balances_before - 10 * ARGON
		);
	});
}

#[test]
fn bridge_requests_use_principal_notices_and_value_the_full_payment() {
	use frame_support::dispatch::GetDispatchInfo;
	use pallet_transaction_payment::OnChargeTransaction;

	externalities().execute_with(|| {
		link_accounts(account(5), account(1), account(6));
		let chain = SourceChain::Ethereum;
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(account(1)),
			Some(CommitmentTerms { notice_frames: CommitmentMaxNoticeFrames::get() })
		));
		Groups::<Runtime>::mutate(account(5), |group| {
			let group = group.as_mut().unwrap();
			group.rewards_collected_amount = ActivationRewardByAccount::<Runtime>::get(account(5));
			group.rewards_earned_amount = group.rewards_collected_amount + 35 * ARGON;
		});
		RewardReserves::<Runtime>::mutate(|reserves| reserves.marketing = 5 * ARGON);
		let claimant = RuntimeOrigin::signed(account(6));
		WithdrawalNoticeSlotsByAccount::<Runtime>::insert(account(6), u32::MAX);
		assert_noop!(
			OperationalAccounts::claim_rewards(claimant.clone(), 5 * ARGON),
			CommitmentError::<Runtime>::TooManyWithdrawalNotices
		);
		WithdrawalNoticeSlotsByAccount::<Runtime>::remove(account(6));
		let claim_frame = MiningSlot::current_frame_id();
		assert_ok!(OperationalAccounts::claim_rewards(claimant, 5 * ARGON));
		let maturity_frame = MiningSlot::current_frame_id() + CommitmentMaxNoticeFrames::get();
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			RuntimeOrigin::signed(account(6)),
			AssetKind::Argon,
			5 * ARGON,
		));
		pallet_mining_slot::NextFrameId::<Runtime>::put(maturity_frame + 1);
		let payment = RuntimeCall::CrosschainTransfer(BridgeCall::transfer_out {
			destination_chain: chain,
			destination_account: H160::repeat_byte(9),
			asset: AssetKind::Argon,
			amount: 10 * ARGON,
		});

		ChainConfigBySourceChain::<Runtime>::insert(
			chain,
			ChainConfig::Evm {
				chain_id: 1,
				gateway: H160::repeat_byte(1),
				argon_token: H160::repeat_byte(2),
				argonot_token: H160::repeat_byte(3),
			},
		);
		CurrentTransferOutMicrogonsPerArgonotByDestinationChain::<Runtime>::insert(chain, ARGON);
		HistoricArgonotFloorByFrame::<Runtime>::mutate(|history| {
			history.try_insert(MiningSlot::current_frame_id(), ARGON).unwrap()
		});
		assert_noop!(
			TransactionalCall::from(payment.clone()).dispatch(RuntimeOrigin::signed(account(6))),
			pallet_crosschain_transfer::Error::<Runtime>::MissingVerifiedExecutionBlock
		);
		let reason = pallet_account_commitments::HoldReason::WithdrawableFunds.into();
		assert_eq!(Balances::balance_on_hold(&reason, &account(6)), 10 * ARGON);

		// Gas and block-author tips must leave these same notices and reservations untouched.
		let before_fee = CommitmentsByDefaultAccount::<Runtime>::get(account(1));
		let free_before = Balances::free_balance(account(6));
		let info = payment.get_dispatch_info();
		type Fees = <Runtime as pallet_transaction_payment::Config>::OnChargeTransaction;
		let credit = <Fees as OnChargeTransaction<Runtime>>::withdraw_fee(
			&account(6),
			&payment,
			&info,
			ARGON,
			ARGON / 4,
		)
		.unwrap();
		assert_ok!(<Fees as OnChargeTransaction<Runtime>>::correct_and_deposit_fee(
			&account(6),
			&info,
			&Default::default(),
			ARGON,
			ARGON / 4,
			credit
		));
		assert_eq!(Balances::free_balance(account(6)), free_before - ARGON);
		assert_eq!(CommitmentsByDefaultAccount::<Runtime>::get(account(1)), before_fee);
		assert_eq!(Balances::balance_on_hold(&reason, &account(6)), 10 * ARGON);

		let hash = H256::repeat_byte(4);
		LatestExecutionHeaderAnchorBlockHash::<Runtime>::put(hash);
		ExecutionHeaderAnchors::<Runtime>::insert(
			hash,
			ExecutionHeaderAnchor {
				block_number: 100,
				timestamp_millis: 0,
				block_hash: hash,
				parent_hash: H256::zero(),
				state_root: H256::zero(),
				receipts_root: H256::zero(),
			},
		);

		assert_ok!(Executive::apply_extrinsic(signed(6, payment)).unwrap());
		let charged = 10 * ARGON + CrosschainTransfer::transfer_out_tip(10 * ARGON);
		let id = TransferOutById::<Runtime>::iter_keys().next().unwrap();
		let pending =
			PendingWithdrawalsByTransferId::<Runtime>::get(WithdrawalTransferId::Gateway(id))
				.unwrap();
		assert_eq!(pending.value_in_microgons, charged);
		assert_eq!(pending.additional_reserved_value_in_microgons, charged - 5 * ARGON);
		assert_eq!(
			pending.funds_by_maturity_frame.as_slice(),
			&[
				(claim_frame, WithdrawableFunds { amount: 5 * ARGON, value_in_microgons: 0 }),
				(
					maturity_frame,
					WithdrawableFunds { amount: 5 * ARGON, value_in_microgons: 5 * ARGON }
				),
			],
		);
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(account(1)).transfer_out_value_in_microgons,
			0
		);
	});
}

#[test]
fn localchain_expiry_restores_the_hold_and_confirmation_records_the_outflow() {
	externalities().execute_with(|| {
		assert_ok!(Notaries::propose(
			RuntimeOrigin::signed(account(8)),
			NotaryMeta {
				name: "withdrawal test".into(),
				public: Default::default(),
				hosts: Default::default(),
			}
		));
		assert_ok!(Notaries::activate(RuntimeOrigin::root(), account(8)));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(account(6)),
			Some(CommitmentTerms { notice_frames: 30 })
		));
		CommitmentsByDefaultAccount::<Runtime>::mutate(account(6), |record| {
			record.transfer_in_value_in_microgons = 50 * ARGON;
			record.investment_history_backfilled_to_block = Some(0);
		});
		assert_ok!(AccountCommitments::approve_principal_exit(
			RuntimeOrigin::signed(account(6)),
			AssetKind::Argon,
			15 * ARGON,
			15 * ARGON,
			0
		));
		let payment = RuntimeCall::LocalchainTransfer(LocalchainCall::send_to_localchain {
			amount: 15 * ARGON,
			notary_id: 1,
		});
		assert_ok!(Executive::apply_extrinsic(signed(6, payment.clone())).unwrap());

		let reason = HoldReason::WithdrawableFunds.into();
		assert_eq!(Balances::balance_on_hold(&reason, &account(6)), 0);
		let pending = PendingTransfersOut::<Runtime>::get(1).unwrap();
		let mut header = NotebookHeader {
			notary_id: 1,
			notebook_number: 1,
			tick: pending.expiration_tick + 1,
			chain_transfers: Default::default(),
			changed_accounts_root: H256::zero(),
			changed_account_origins: Default::default(),
			version: 1,
			tax: 0,
			block_voting_power: 0,
			blocks_with_votes: Default::default(),
			block_votes_root: H256::zero(),
			secret_hash: H256::zero(),
			parent_secret: None,
			block_votes_count: 0,
			domains: Default::default(),
		};
		let before_refund = Balances::free_balance(account(6));
		pallet_ticks::CurrentTick::<Runtime>::put(header.tick);
		LocalchainTransfer::notebook_submitted(&header);
		assert_eq!(Balances::free_balance(account(6)), before_refund);
		assert_eq!(Balances::balance_on_hold(&reason, &account(6)), 15 * ARGON);
		let refunded = CommitmentsByDefaultAccount::<Runtime>::get(account(6));
		assert_eq!(refunded.forfeited_earnings_in_microgons, 15 * ARGON);
		assert_eq!(refunded.transfer_out_value_in_microgons, 0);
		assert!(!PendingWithdrawalsByTransferId::<Runtime>::contains_key(
			WithdrawalTransferId::Localchain(1)
		));
		assert!(!PendingTransfersOut::<Runtime>::contains_key(1));
		assert_ok!(Executive::apply_extrinsic(signed(6, payment)).unwrap());
		header.notebook_number += 1;
		header.tick += 1;
		pallet_ticks::CurrentTick::<Runtime>::put(header.tick);
		header
			.chain_transfers
			.try_push(ChainTransfer::ToLocalchain { transfer_id: 2 })
			.unwrap();
		LocalchainTransfer::notebook_submitted(&header);
		assert!(!PendingWithdrawalsByTransferId::<Runtime>::contains_key(
			WithdrawalTransferId::Localchain(2)
		));
		assert!(!PendingTransfersOut::<Runtime>::contains_key(2));
		assert_eq!(Balances::balance_on_hold(&reason, &account(6)), 0);
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(account(6)).transfer_out_value_in_microgons,
			15 * ARGON
		);

		// An uncommitted wallet with no notices, capital record or exempt credit still has a
		// completed outflow to report. Its request must retain the valuation until settlement.
		let payment = RuntimeCall::LocalchainTransfer(LocalchainCall::send_to_localchain {
			amount: 3 * ARGON,
			notary_id: 1,
		});
		assert_ok!(Executive::apply_extrinsic(signed(7, payment)).unwrap());
		let pending =
			PendingWithdrawalsByTransferId::<Runtime>::get(WithdrawalTransferId::Localchain(3))
				.unwrap();
		assert!(pending.funds_by_maturity_frame.is_empty());
		assert_eq!(pending.additional_reserved_value_in_microgons, 3 * ARGON);
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(account(7)).transfer_out_value_in_microgons,
			0
		);

		header.notebook_number += 1;
		header.tick += 1;
		header.chain_transfers.clear();
		header
			.chain_transfers
			.try_push(ChainTransfer::ToLocalchain { transfer_id: 3 })
			.unwrap();
		LocalchainTransfer::notebook_submitted(&header);
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(account(7)).transfer_out_value_in_microgons,
			3 * ARGON
		);
		LocalchainTransfer::notebook_submitted(&header);
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(account(7)).transfer_out_value_in_microgons,
			3 * ARGON
		);

		// Direct pallet setup reproduces a request from before the commitments dispatcher existed.
		assert_ok!(LocalchainTransfer::send_to_localchain(
			RuntimeOrigin::signed(account(5)),
			5 * ARGON,
			1
		));
		assert!(!PendingWithdrawalsByTransferId::<Runtime>::contains_key(
			WithdrawalTransferId::Localchain(4)
		));
		InvestmentHistoryBackfilledToBlock::<Runtime>::put(2);
		assert_ok!(AccountCommitments::import_investment(
			RuntimeOrigin::root(),
			2,
			vec![InvestmentHistoryImport {
				account: account(5),
				transfer_in_value_in_microgons: 10 * ARGON,
				transfer_out_value_in_microgons: 5 * ARGON,
			}]
			.try_into()
			.unwrap(),
			false
		));
		let pending = PendingTransfersOut::<Runtime>::get(4).unwrap();
		header.notebook_number += 1;
		header.tick = pending.expiration_tick + 1;
		header.chain_transfers.clear();
		pallet_ticks::CurrentTick::<Runtime>::put(header.tick);
		let before_refund = Balances::free_balance(account(5));
		LocalchainTransfer::notebook_submitted(&header);
		assert_eq!(Balances::free_balance(account(5)), before_refund + 5 * ARGON);
		let refunded = CommitmentsByDefaultAccount::<Runtime>::get(account(5));
		assert_eq!(refunded.transfer_in_value_in_microgons, 15 * ARGON);
		assert_eq!(refunded.transfer_out_value_in_microgons, 5 * ARGON);
		assert!(!PendingTransfersOut::<Runtime>::contains_key(4));
		LocalchainTransfer::notebook_submitted(&header);
		assert_eq!(CommitmentsByDefaultAccount::<Runtime>::get(account(5)), refunded);
	});
}

#[test]
fn partial_batches_consume_only_successful_withdrawals_and_atomic_batches_roll_back() {
	for mode in 0..3 {
		externalities().execute_with(|| {
			assert_ok!(Balances::mint_into(&account(1), 100 * ARGON));
			assert_ok!(AccountCommitments::set_commitment(
				RuntimeOrigin::signed(account(1)),
				Some(CommitmentTerms { notice_frames: 30 })
			));
			let maturity_frame = MiningSlot::current_frame_id() + 30;
			assert_ok!(AccountCommitments::request_withdrawable_funds(
				RuntimeOrigin::signed(account(1)),
				AssetKind::Argon,
				100 * ARGON,
			));
			pallet_mining_slot::NextFrameId::<Runtime>::put(maturity_frame + 1);
			let calls = vec![
				RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
					dest: account(4).into(),
					value: 40 * ARGON,
				})
				.into(),
				// A new account cannot receive less than the existential deposit.
				RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
					dest: account(250).into(),
					value: 1,
				})
				.into(),
				RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
					dest: account(4).into(),
					value: 10 * ARGON,
				})
				.into(),
			];
			let batch = match mode {
				0 => UtilityCall::batch { calls },
				1 => UtilityCall::force_batch { calls },
				_ => UtilityCall::batch_all { calls },
			};
			let before = Balances::free_balance(account(4));
			let result =
				Executive::apply_extrinsic(signed(1, RuntimeCall::Utility(batch))).unwrap();
			let spent = match mode {
				0 => 40 * ARGON,
				1 => 50 * ARGON,
				_ => 0,
			};
			assert_eq!(result.is_ok(), mode != 2);
			assert_eq!(Balances::free_balance(account(4)), before + spent);
			let reason = pallet_account_commitments::HoldReason::WithdrawableFunds.into();
			assert_eq!(Balances::balance_on_hold(&reason, &account(1)), 100 * ARGON - spent);
			assert_eq!(
				pallet_account_commitments::WithdrawableFundsByAccountAndMaturityFrame::<Runtime>::get(
					account(1), (AssetKind::Argon, maturity_frame),
				),
				Some(WithdrawableFunds {
					amount: 100 * ARGON - spent,
					value_in_microgons: 100 * ARGON - spent,
				}),
			);
			assert!(
				pallet_account_commitments::TempWithdrawalInProgress::<Runtime>::get().is_none()
			);
		});
	}
}

#[test]
fn proxy_dispatch_uses_the_real_wallet_and_preserves_a_failed_childs_notice() {
	externalities().execute_with(|| {
		assert_ok!(Balances::mint_into(&account(1), 100 * ARGON));
		super::mock::register_proxy(account(1), account(2), ProxyType::Any, 0);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(account(1)),
			Some(CommitmentTerms { notice_frames: 30 })
		));
		let maturity_frame = MiningSlot::current_frame_id() + 30;
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			RuntimeOrigin::signed(account(1)),
			AssetKind::Argon,
			100 * ARGON,
		));
		pallet_mining_slot::NextFrameId::<Runtime>::put(maturity_frame + 1);
		let before = Balances::free_balance(account(4));
		for (destination, amount) in [(account(4), 40 * ARGON), (account(250), 1)] {
			let payment = RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
				dest: destination.into(),
				value: amount,
			});
			let call = RuntimeCall::Proxy(pallet_proxy::Call::proxy {
				real: account(1).into(),
				force_proxy_type: None,
				call: Box::new(payment.into()),
			});
			// Proxy records a child's failure and returns outer success.
			assert_ok!(Executive::apply_extrinsic(signed(2, call)).unwrap());
			assert_eq!(Balances::free_balance(account(4)), before + 40 * ARGON);
			let reason = pallet_account_commitments::HoldReason::WithdrawableFunds.into();
			assert_eq!(Balances::balance_on_hold(&reason, &account(1)), 60 * ARGON);
		}
	});
}

#[test]
fn final_multisig_approval_dispatches_under_the_multisig_commitment() {
	externalities().execute_with(|| {
		let mut signatories = vec![account(1), account(2)];
		signatories.sort();
		let wallet = Multisig::multi_account_id(&signatories, 2);
		assert_ok!(Balances::mint_into(&wallet, 1_000 * ARGON));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(wallet.clone()),
			Some(CommitmentTerms { notice_frames: 30 })
		));
		let maturity_frame = MiningSlot::current_frame_id() + 30;
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			RuntimeOrigin::signed(wallet.clone()),
			AssetKind::Argon,
			100 * ARGON,
		));
		pallet_mining_slot::NextFrameId::<Runtime>::put(maturity_frame + 1);
		let before = Balances::free_balance(account(4));
		for (destination, amount) in [(account(4), 40 * ARGON), (account(250), 1)] {
			let payment = RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
				dest: destination.into(),
				value: amount,
			});
			let call_hash = sp_core::hashing::blake2_256(&payment.encode());
			let max_weight =
				TransactionalCall::from(payment.clone()).get_dispatch_info().call_weight;
			let first = RuntimeCall::Multisig(pallet_multisig::Call::as_multi {
				threshold: 2,
				other_signatories: vec![account(2)],
				maybe_timepoint: None,
				call: Box::new(payment.clone().into()),
				max_weight,
			});
			assert_ok!(Executive::apply_extrinsic(signed(1, first)).unwrap());
			let pending = pallet_multisig::Multisigs::<Runtime>::get(&wallet, call_hash).unwrap();
			let second = RuntimeCall::Multisig(pallet_multisig::Call::as_multi {
				threshold: 2,
				other_signatories: vec![account(1)],
				maybe_timepoint: Some(pending.when),
				call: Box::new(payment.into()),
				max_weight,
			});
			assert_ok!(Executive::apply_extrinsic(signed(2, second)).unwrap());
			assert!(!pallet_multisig::Multisigs::<Runtime>::contains_key(&wallet, call_hash));
			assert_eq!(Balances::free_balance(account(4)), before + 40 * ARGON);
			let reason = pallet_account_commitments::HoldReason::WithdrawableFunds.into();
			assert_eq!(Balances::balance_on_hold(&reason, &wallet), 60 * ARGON);
		}
	});
}

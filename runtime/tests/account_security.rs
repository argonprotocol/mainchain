use super::mock::{
	account, authorization, authorized_call, council_approval, enroll, enrollment, execution_call,
	externalities, link_accounts, link_accounts_call, register_proxy, registration,
	registration_call, registration_minimums, set_vault_delegate, sign_call, signed,
	yubikey_approval,
};
use crate::*;
use argon_primitives::{
	account_security::composite,
	vault::{TreasuryVaultProvider, VaultTreasuryFrameEarnings},
	AssetKind,
};
use codec::Encode;
use frame_support::{assert_noop, assert_ok, traits::fungible::Balanced};
use pallet_account_security::{
	Authorization, Error as SecurityError, Event as SecurityEvent, NextNonce,
	OperationalRegistrationConsent, Registrations,
};
use pallet_multisig::{Call as MultisigCall, Multisigs};
use pallet_operational_accounts::{
	Call as OperationalCall, OpaqueEncryptionPubkey, OperationalAccountBySubAccount,
	OperationalAccounts as LinkedAccounts, Registration as OperationalRegistration, RegistrationV2,
};
use sp_core::{hashing::blake2_256, Pair};
use sp_runtime::traits::{Dispatchable, Verify};

type Error = SecurityError<Runtime>;

#[test]
fn registration_package_requires_all_primary_wallets_and_rejects_changed_fields_or_chain() {
	externalities().execute_with(|| {
		registration_minimums(account(1));
		let original = RuntimeCall::OperationalAccounts(OperationalCall::register {
			registration: registration(5, 1, 6),
		});
		for dimension in 0..6 {
			let mut changed = original.clone();
			let RuntimeCall::OperationalAccounts(OperationalCall::register {
				registration: pallet_operational_accounts::Registration::V2(package),
			}) = &mut changed
			else {
				unreachable!()
			};
			let submitter = if dimension == 0 { 8 } else { 5 };
			match dimension {
				0 => package.operational_account = account(8),
				1 => {
					package.vault_account = account(8);
					package.consent.authorization = authorization(&account(5));
				},
				2 => package.mining_account = account(8),
				3 =>
					package.encryption_pubkey =
						pallet_operational_accounts::OpaqueEncryptionPubkey([99; 32]),
				4 => package.consent.linked_accounts.try_push(account(8)).unwrap(),
				_ =>
					package.access_proof = Some(pallet_operational_accounts::UpstreamAccessProof {
						upstream_account: account(8),
						signature: sp_core::sr25519::Signature::from_raw([0; 64]).into(),
					}),
			}
			assert_noop!(
				changed.dispatch(RuntimeOrigin::signed(account(submitter))),
				Error::InvalidSignature
			);
		}
		for omitted in [1, 5, 6] {
			let signers = [1, 5, 6].into_iter().filter(|seed| *seed != omitted).collect::<Vec<_>>();
			let missing = sign_call(original.clone(), &signers);
			assert_noop!(
				missing.dispatch(RuntimeOrigin::signed(account(5))),
				Error::ApprovalRequired
			);
		}
		let genesis = System::block_hash(0);
		frame_system::BlockHash::<Runtime>::insert(0, H256::repeat_byte(99));
		assert_noop!(
			original.clone().dispatch(RuntimeOrigin::signed(account(5))),
			Error::InvalidSignature
		);
		frame_system::BlockHash::<Runtime>::insert(0, genesis);
		assert_ok!(Executive::apply_extrinsic(signed(1, original.clone())).unwrap());
		assert!(AccountCommitments::is_fully_committed(&account(6)).0);
		assert_noop!(
			original.dispatch(RuntimeOrigin::signed(account(1))),
			pallet_operational_accounts::Error::<Runtime>::AlreadyRegistered
		);
	});
}

#[test]
fn signed_registration_can_reclaim_an_empty_wallet_only_after_pending_transfers_settle() {
	use argon_primitives::{
		notary::NotaryMeta,
		notebook::{ChainTransfer, NotebookHeader},
		NotebookEventHandler,
	};
	use pallet_account_commitments::{
		CommitmentsByDefaultAccount, Error as CommitmentError, PendingWithdrawalsByTransferId,
		WithdrawalNoticeSlotsByAccount, WithdrawalTransferId,
	};
	use pallet_localchain_transfer::PendingTransfersOut;

	for refund in [false, true] {
		externalities().execute_with(|| {
			registration_minimums(account(1));
			enroll(7, 2, 3);
			assert_ok!(Balances::force_set_balance(RuntimeOrigin::root(), account(6).into(), 0));
			let link = sign_call(link_accounts_call(7, &[6]), &[2, 6]);
			assert_ok!(link.dispatch(RuntimeOrigin::signed(account(7))));
			let old_policy = Registrations::<Runtime>::get(account(7));

			assert_ok!(Notaries::propose(
				RuntimeOrigin::signed(account(8)),
				NotaryMeta {
					name: "financial membership settlement".into(),
					public: Default::default(),
					hosts: Default::default(),
				}
			));
			assert_ok!(Notaries::activate(RuntimeOrigin::root(), account(8)));
			assert_ok!(Balances::force_set_balance(
				RuntimeOrigin::root(),
				account(6).into(),
				ARGON
			));
			let payment = RuntimeCall::LocalchainTransfer(
				pallet_localchain_transfer::Call::send_to_localchain {
					amount: ARGON,
					notary_id: 1,
				},
			);
			let payment = authorized_call(6, payment);
			assert_ok!(TransactionalCall::from(payment).dispatch(RuntimeOrigin::signed(account(5))));
			assert_eq!(Balances::free_balance(account(6)), 0);
			assert_eq!(WithdrawalNoticeSlotsByAccount::<Runtime>::get(account(6)), 0);
			assert_eq!(
				CommitmentsByDefaultAccount::<Runtime>::get(account(7))
					.reserved_withdrawable_value_in_microgons,
				ARGON
			);

			let pallet_operational_accounts::Registration::V2(mut package) = registration(5, 1, 6);
			package.consent.authorization = authorization(&account(1));
			let call = RuntimeCall::OperationalAccounts(OperationalCall::register {
				registration: pallet_operational_accounts::Registration::V2(package),
			});
			let package = sign_call(call, &[5, 1, 6]);
			assert_noop!(
				package.clone().dispatch(RuntimeOrigin::signed(account(5))),
				CommitmentError::<Runtime>::WalletNotEmpty
			);
			assert_eq!(AccountSecurity::default_account(&account(6)), account(7));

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
			if !refund {
				header
					.chain_transfers
					.try_push(ChainTransfer::ToLocalchain { transfer_id: 1 })
					.unwrap();
			}
			pallet_ticks::CurrentTick::<Runtime>::put(header.tick);
			LocalchainTransfer::notebook_submitted(&header);
			assert!(!PendingTransfersOut::<Runtime>::contains_key(1));
			assert!(!PendingWithdrawalsByTransferId::<Runtime>::contains_key(
				WithdrawalTransferId::Localchain(1)
			));
			let settled = CommitmentsByDefaultAccount::<Runtime>::get(account(7));
			assert_eq!(settled.reserved_withdrawable_value_in_microgons, 0);
			assert_eq!(settled.transfer_out_value_in_microgons, if refund { 0 } else { ARGON });
			if refund {
				assert_eq!(Balances::free_balance(account(6)), ARGON);
				let return_funds =
					RuntimeCall::Balances(pallet_balances::Call::transfer_allow_death {
						dest: account(7).into(),
						value: ARGON,
					});
				assert_ok!(TransactionalCall::from(return_funds)
					.dispatch(RuntimeOrigin::signed(account(6))));
			}

			assert_ok!(Executive::apply_extrinsic(signed(5, package)).unwrap());
			assert_eq!(AccountSecurity::default_account(&account(6)), account(1));
			assert_eq!(Registrations::<Runtime>::get(account(7)), old_policy);
			assert_eq!(CommitmentsByDefaultAccount::<Runtime>::get(account(7)), settled);
		});
	}
}

#[test]
fn fee_wallet_completion_batches_with_role_setup_through_native_proxy_and_multisig() {
	for use_multisig in [false, true] {
		externalities().execute_with(|| {
			link_accounts(account(5), account(1), account(6));
			assert_ok!(AccountCommitments::set_commitment(
				RuntimeOrigin::signed(account(1)),
				Some(pallet_account_commitments::CommitmentTerms {
					notice_frames: CommitmentMaxNoticeFrames::get()
				})
			));
			let mut signatories = vec![account(7), account(8)];
			signatories.sort();
			let delegate =
				if use_multisig { Multisig::multi_account_id(&signatories, 1) } else { account(8) };
			register_proxy(account(1), delegate, ProxyType::Any, 0);
			let role = RuntimeCall::Proxy(pallet_proxy::Call::add_proxy {
				delegate: account(9).into(),
				proxy_type: ProxyType::MiningBidRealPaysFee,
				delay: 0,
			});
			let completion = sign_call(link_accounts_call(1, &[9]), &[9]);
			let batch = RuntimeCall::Utility(pallet_utility::Call::batch_all {
				calls: vec![role.into(), completion.into()],
			});
			let call = RuntimeCall::Proxy(pallet_proxy::Call::proxy {
				real: account(1).into(),
				force_proxy_type: Some(ProxyType::Any),
				call: Box::new(batch.into()),
			});
			let (signer, call) = if use_multisig {
				(
					7,
					RuntimeCall::Multisig(MultisigCall::as_multi_threshold_1 {
						other_signatories: vec![account(8)],
						call: Box::new(call.into()),
					}),
				)
			} else {
				(8, call)
			};
			assert_ok!(Executive::apply_extrinsic(signed(signer, call)).unwrap());
			System::assert_has_event(
				pallet_proxy::Event::<Runtime>::ProxyExecuted { result: Ok(()) }.into(),
			);
			assert_eq!(AccountSecurity::default_account(&account(9)), account(1));
			assert!(AccountCommitments::active_commitment(&account(9)).is_some());
		});
	}
}

#[test]
fn protected_association_is_separate_from_approved_payments() {
	use pallet_account_commitments::{CommitmentTerms, CommitmentsByDefaultAccount};
	externalities().execute_with(|| {
		link_accounts(account(5), account(1), account(6));
		enroll(1, 2, 3);
		for seed in [1, 4] {
			assert_ok!(AccountCommitments::set_commitment(
				RuntimeOrigin::signed(account(seed)),
				Some(CommitmentTerms { notice_frames: CommitmentMaxNoticeFrames::get() })
			));
		}
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			RuntimeOrigin::signed(account(4)),
			AssetKind::Argon,
			ARGON
		));
		let maturity = MiningSlot::current_frame_id() + CommitmentMaxNoticeFrames::get();
		pallet_mining_slot::NextFrameId::<Runtime>::put(maturity + 1);
		register_proxy(account(1), account(4), ProxyType::MiningBidRealPaysFee, 0);
		register_proxy(account(4), account(1), ProxyType::Any, 0);
		let mut completion = link_accounts_call(1, &[4]);
		let payment = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(9).into(),
			value: ARGON,
		});
		let proxy_payment = RuntimeCall::Proxy(pallet_proxy::Call::proxy {
			real: account(4).into(),
			force_proxy_type: Some(ProxyType::Any),
			call: Box::new(payment.into()),
		});
		let batch = RuntimeCall::Utility(pallet_utility::Call::batch_all {
			calls: vec![
				sign_call(completion.clone(), &[2, 4]).into(),
				proxy_payment.clone().into(),
			],
		});
		assert_eq!(
			Executive::apply_extrinsic(signed(1, batch.clone())),
			Err(Error::UnsupportedComposition.into())
		);
		let RuntimeCall::AccountSecurity(pallet_account_security::Call::link_accounts {
			authorization,
			..
		}) = &mut completion
		else {
			unreachable!()
		};
		authorization.nonce += 1;
		let approved = authorized_call(
			1,
			RuntimeCall::Utility(pallet_utility::Call::batch_all {
				calls: vec![sign_call(completion, &[2, 4]).into(), proxy_payment.clone().into()],
			}),
		);
		let nonce = NextNonce::<Runtime>::get(account(1));
		assert_eq!(
			Executive::apply_extrinsic(signed(1, approved)).unwrap(),
			Err(Error::UnsupportedComposition.into())
		);
		assert_eq!(NextNonce::<Runtime>::get(account(1)), nonce);
		assert_eq!(AccountSecurity::default_account(&account(4)), account(4));
		assert_eq!(Balances::free_balance(account(9)), 0);

		let association = sign_call(link_accounts_call(1, &[4]), &[2, 4]);
		assert_ok!(Executive::apply_extrinsic(signed(1, association)).unwrap());
		assert_eq!(
			Executive::apply_extrinsic(signed(1, proxy_payment.clone())),
			Err(Error::ApprovalRequired.into())
		);
		let approved = authorized_call(1, proxy_payment);
		assert_ok!(Executive::apply_extrinsic(signed(1, approved)).unwrap());
		System::assert_has_event(
			SecurityEvent::<Runtime>::Executed { account: account(1), nonce: 2, result: Ok(()) }
				.into(),
		);
		assert_eq!(AccountSecurity::default_account(&account(4)), account(1));
		assert_eq!(Balances::free_balance(account(9)), ARGON);
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(account(1)).transfer_out_value_in_microgons,
			ARGON
		);
	});
}

#[test]
fn associations_batch_with_independent_calls_and_other_signed_associations() {
	externalities().execute_with(|| {
		enroll(1, 2, 3);
		for seed in [4, 6] {
			assert_ok!(Balances::force_set_balance(RuntimeOrigin::root(), account(seed).into(), 0));
		}
		let first = sign_call(link_accounts_call(1, &[4]), &[2, 4]);
		let mut second = link_accounts_call(1, &[6]);
		let RuntimeCall::AccountSecurity(pallet_account_security::Call::link_accounts {
			authorization: second_authorization,
			..
		}) = &mut second
		else {
			unreachable!()
		};
		second_authorization.nonce += 1;
		let second = sign_call(second, &[2, 6]);
		let remark = RuntimeCall::System(frame_system::Call::remark { remark: vec![1] });
		let batch = RuntimeCall::Utility(pallet_utility::Call::batch_all {
			calls: vec![first.into(), remark.clone().into(), second.into()],
		});
		assert_ok!(Executive::apply_extrinsic(signed(1, batch)).unwrap());
		for seed in [4, 6] {
			assert_eq!(AccountSecurity::default_account(&account(seed)), account(1));
		}

		let unlink = RuntimeCall::AccountSecurity(pallet_account_security::Call::unlink_accounts {
			account: account(1),
			linked_accounts: vec![account(4)].try_into().unwrap(),
			authorization: authorization(&account(1)),
			approvals: Default::default(),
		});
		let mut nested_unlink = unlink.clone();
		let RuntimeCall::AccountSecurity(pallet_account_security::Call::unlink_accounts {
			authorization: nested_authorization,
			..
		}) = &mut nested_unlink
		else {
			unreachable!()
		};
		nested_authorization.nonce += 1;
		let nested_unlink = authorized_call(1, sign_call(nested_unlink, &[2]));
		let nonce = NextNonce::<Runtime>::get(account(1));
		assert_eq!(
			Executive::apply_extrinsic(signed(1, nested_unlink)).unwrap(),
			Err(Error::UnsupportedComposition.into())
		);
		assert_eq!(NextNonce::<Runtime>::get(account(1)), nonce);
		assert_eq!(AccountSecurity::default_account(&account(4)), account(1));

		let unlink = sign_call(unlink, &[2]);
		let batch = RuntimeCall::Utility(pallet_utility::Call::batch_all {
			calls: vec![unlink.into(), remark.into()],
		});
		assert_ok!(Executive::apply_extrinsic(signed(1, batch)).unwrap());
		assert_eq!(AccountSecurity::default_account(&account(4)), account(4));
		assert_eq!(AccountSecurity::default_account(&account(6)), account(1));

		let link = sign_call(link_accounts_call(7, &[4]), &[4]);
		let payment = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(1).into(),
			value: ARGON,
		});
		let before = Balances::free_balance(account(1));
		let batch = RuntimeCall::Utility(pallet_utility::Call::batch_all {
			calls: vec![link.into(), payment.into()],
		});
		assert_ok!(Executive::apply_extrinsic(signed(7, batch)).unwrap());
		assert_eq!(AccountSecurity::default_account(&account(4)), account(7));
		assert_eq!(Balances::free_balance(account(1)), before + ARGON);
	});
}

#[test]
fn a_payment_before_association_uses_the_wallets_existing_protection() {
	use pallet_account_commitments::CommitmentsByDefaultAccount;
	externalities().execute_with(|| {
		enroll(1, 2, 3);
		register_proxy(account(8), account(1), ProxyType::Any, 0);
		let payment = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(9).into(),
			value: ARGON,
		});
		let payment = RuntimeCall::Proxy(pallet_proxy::Call::proxy {
			real: account(8).into(),
			force_proxy_type: Some(ProxyType::Any),
			call: Box::new(payment.into()),
		});
		let association = sign_call(link_accounts_call(1, &[8]), &[2, 8]);
		let batch = RuntimeCall::Utility(pallet_utility::Call::batch_all {
			calls: vec![payment.into(), association.into()],
		});
		assert_ok!(Executive::apply_extrinsic(signed(1, batch)).unwrap());
		assert_eq!(Balances::free_balance(account(9)), ARGON);
		assert_eq!(AccountSecurity::default_account(&account(8)), account(1));
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(account(1)).transfer_out_value_in_microgons,
			ARGON
		);
	});
}

#[test]
fn unlinking_a_wallet_does_not_authorize_a_later_external_payment_to_it() {
	externalities().execute_with(|| {
		enroll(1, 2, 3);
		assert_ok!(Balances::force_set_balance(RuntimeOrigin::root(), account(4).into(), 0));
		let link = sign_call(link_accounts_call(1, &[4]), &[2, 4]);
		assert_ok!(link.dispatch(RuntimeOrigin::signed(account(1))));
		let unlink = RuntimeCall::AccountSecurity(pallet_account_security::Call::unlink_accounts {
			account: account(1),
			linked_accounts: vec![account(4)].try_into().unwrap(),
			authorization: authorization(&account(1)),
			approvals: Default::default(),
		});
		let payment = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(4).into(),
			value: ARGON,
		});
		let batch = RuntimeCall::Utility(pallet_utility::Call::batch_all {
			calls: vec![sign_call(unlink, &[2]).into(), payment.into()],
		});
		assert_eq!(
			Executive::apply_extrinsic(signed(1, batch)),
			Err(Error::UnsupportedComposition.into())
		);
		assert_eq!(AccountSecurity::default_account(&account(4)), account(1));
		assert_eq!(Balances::free_balance(account(4)), 0);
	});
}

#[test]
fn linked_accounts_share_one_registration_and_internal_transfers_remain_unattended() {
	externalities().execute_with(|| {
		link_accounts(account(5), account(1), account(6));
		enroll(1, 2, 3);
		assert_noop!(
			registration_call(6, enrollment(2, 3)).dispatch(RuntimeOrigin::signed(account(6))),
			Error::NotDefaultAccount
		);
		let internal = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(6).into(),
			value: ARGON,
		});
		assert_ok!(Executive::apply_extrinsic(signed(1, internal)).unwrap());
		let exit = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(4).into(),
			value: ARGON,
		});
		assert_eq!(
			Executive::apply_extrinsic(signed(6, exit.clone())),
			Err(Error::ApprovalRequired.into())
		);
		let call = authorized_call(6, exit);
		assert_ok!(Executive::apply_extrinsic(signed(2, call)).unwrap());
		assert!(!Registrations::<Runtime>::contains_key(account(6)));
	});
}

#[test]
fn operator_signup_reconciles_policies_atomically_and_rejects_stale_approvals() {
	externalities().execute_with(|| {
		pallet_operational_accounts::IsOperationalAccountInviteOnly::<Runtime>::put(false);
		enroll(5, 2, 3);
		enroll(1, 2, 3);
		set_vault_delegate(1, account(5), account(4));
		let exit = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(4).into(),
			value: ARGON,
		});
		let stale = authorized_call(5, exit);
		let pallet_operational_accounts::Registration::V2(mut package) = registration(5, 1, 6);
		package.consent.linked_accounts = vec![account(4)].try_into().unwrap();
		let register = RuntimeCall::OperationalAccounts(OperationalCall::register {
			registration: pallet_operational_accounts::Registration::V2(package),
		});
		let without_quorum = sign_call(register.clone(), &[5, 1, 6, 4]);
		assert_noop!(
			without_quorum.dispatch(RuntimeOrigin::signed(account(5))),
			Error::ApprovalRequired
		);
		let approved = sign_call(register, &[5, 1, 6, 2, 4]);
		assert_noop!(
			approved.clone().dispatch(RuntimeOrigin::signed(account(5))),
			pallet_operational_accounts::Error::<Runtime>::MinimumsNotMet
		);
		assert!(Registrations::<Runtime>::contains_key(account(5)));
		assert!(Registrations::<Runtime>::contains_key(account(1)));
		assert_eq!(AccountSecurity::default_account(&account(4)), account(4));

		registration_minimums(account(1));
		assert_ok!(Executive::apply_extrinsic(signed(5, approved)).unwrap());
		assert!(!Registrations::<Runtime>::contains_key(account(5)));
		assert!(Registrations::<Runtime>::contains_key(account(1)));
		assert_eq!(AccountSecurity::default_account(&account(4)), account(1));
		assert_eq!(System::account(account(2)).sufficients, 1);
		assert_eq!(
			Executive::apply_extrinsic(signed(2, stale)).unwrap(),
			Err(Error::StalePolicy.into())
		);
	});
}

#[test]
fn failed_group_hook_rolls_back_relationships_and_retains_protection() {
	externalities().execute_with(|| {
		registration_minimums(account(1));
		enroll(5, 1, 3);

		let register = RuntimeCall::OperationalAccounts(OperationalCall::register {
			registration: registration(5, 1, 6),
		});
		let call = sign_call(register, &[5, 1, 6]);
		assert_noop!(call.dispatch(RuntimeOrigin::signed(account(1))), Error::KeysNotIndependent);
		assert!(!LinkedAccounts::<Runtime>::contains_key(account(5)));
		assert!(!OperationalAccountBySubAccount::<Runtime>::contains_key(account(1)));
		assert!(Registrations::<Runtime>::contains_key(account(5)));
		assert!(!Registrations::<Runtime>::contains_key(account(1)));
	});
}

#[test]
fn group_members_cannot_be_registered_as_their_own_security_factors() {
	externalities().execute_with(|| {
		link_accounts(account(5), account(1), account(6));
		for policy in [enrollment(6, 3), enrollment(2, 5)] {
			assert_noop!(
				registration_call(1, policy).dispatch(RuntimeOrigin::signed(account(1))),
				Error::KeysNotIndependent
			);
		}
	});
}

#[test]
fn assigning_a_vault_delegate_requires_its_prior_financial_consent() {
	externalities().execute_with(|| {
		set_vault_delegate(1, account(1), account(8));
		enroll(1, 2, 3);
		assert_noop!(
			Vaults::set_delegate_account(RuntimeOrigin::signed(account(1)), Some(account(7))),
			pallet_vaults::Error::<Runtime>::DelegateNotAssociated
		);
		assert_eq!(AccountSecurity::default_account(&account(7)), account(7));
		let consent = sign_call(link_accounts_call(1, &[7]), &[2, 7]);
		assert_ok!(consent.dispatch(RuntimeOrigin::signed(account(1))));
		let assign = RuntimeCall::Vaults(pallet_vaults::Call::set_delegate_account {
			delegate_account_id: Some(account(7)),
		});
		assert_ok!(Executive::apply_extrinsic(signed(1, authorized_call(1, assign))).unwrap());
		assert_eq!(AccountSecurity::default_account(&account(7)), account(1));
		assert_eq!(
			pallet_vaults::VaultsById::<Runtime>::get(1).unwrap().delegate_account_id,
			Some(account(7))
		);
	});
}

#[test]
fn linked_members_share_one_nonce_even_when_proposals_are_collected_off_chain() {
	externalities().execute_with(|| {
		link_accounts(account(5), account(1), account(6));
		enroll(1, 2, 3);
		let transfer = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(4).into(),
			value: ARGON,
		});
		let member = authorized_call(6, transfer.clone());
		let owner = authorized_call(1, transfer);
		let nonce = NextNonce::<Runtime>::get(account(1));
		assert_ok!(Executive::apply_extrinsic(signed(2, member)).unwrap());
		assert_eq!(NextNonce::<Runtime>::get(account(1)), nonce + 1);
		assert_eq!(
			Executive::apply_extrinsic(signed(2, owner)).unwrap(),
			Err(Error::InvalidNonce.into())
		);
	});
}

#[test]
fn bitcoin_funding_trusts_only_own_and_registered_sponsor_vaults() {
	externalities().execute_with(|| {
		link_accounts(account(5), account(1), account(6));
		link_accounts(account(7), account(3), account(8));
		pallet_operational_accounts::OperationalAccounts::<Runtime>::mutate(account(5), |record| {
			record.as_mut().unwrap().upstream_account = Some(account(7));
		});
		set_vault_delegate(1, account(1), account(20));
		set_vault_delegate(2, account(3), account(21));
		set_vault_delegate(3, account(4), account(22));
		enroll(1, 2, 3);

		for vault_id in [1, 2, 3] {
			let call =
				RuntimeCall::BitcoinLocks(pallet_bitcoin_locks::Call::create_receive_address {
					vault_id,
					satoshis: 100_000,
					bitcoin_pubkey: [2u8; 33].into(),
					options: None,
				});
			if vault_id == 3 {
				assert_eq!(
					AccountSecurity::ensure_authorized(&account(1), &call),
					Err(Error::ApprovalRequired)
				);
			} else {
				assert_ok!(AccountSecurity::ensure_authorized(&account(1), &call));
				assert_ok!(AccountSecurity::ensure_authorized(&account(6), &call));
			}
		}
	});
}

#[test]
fn self_collateral_changes_and_authority_retirement_are_not_exits() {
	externalities().execute_with(|| {
		enroll(1, 2, 3);
		for call in [
			RuntimeCall::BitcoinLocks(pallet_bitcoin_locks::Call::set_flexible {
				lock_id: 1,
				is_flexible: true,
			}),
			RuntimeCall::BitcoinFissions(pallet_bitcoin_fissions::Call::close { fission_id: 1 }),
			RuntimeCall::CrosschainTransfer(
				pallet_crosschain_transfer::Call::deactivate_minting_authority {
					destination_signing_key: [3u8; 20].into(),
				},
			),
		] {
			assert_ok!(AccountSecurity::ensure_authorized(&account(1), &call));
		}

		let localchain =
			RuntimeCall::LocalchainTransfer(pallet_localchain_transfer::Call::send_to_localchain {
				amount: ARGON,
				notary_id: 1,
			});
		assert_eq!(
			AccountSecurity::ensure_authorized(&account(1), &localchain),
			Err(Error::ApprovalRequired)
		);
	});
}

#[test]
fn installing_and_removing_mining_authority_requires_approval() {
	externalities().execute_with(|| {
		enroll(1, 2, 3);
		assert_ok!(Balances::force_set_balance(RuntimeOrigin::root(), account(4).into(), 0));

		for (operation, installed) in [
			(
				pallet_proxy::Call::add_proxy {
					delegate: account(4).into(),
					proxy_type: ProxyType::MiningBidRealPaysFee,
					delay: 0,
				},
				true,
			),
			(
				pallet_proxy::Call::remove_proxy {
					delegate: account(4).into(),
					proxy_type: ProxyType::MiningBidRealPaysFee,
					delay: 0,
				},
				false,
			),
		] {
			let operation = RuntimeCall::Proxy(operation);
			assert_eq!(
				Executive::apply_extrinsic(signed(1, operation.clone())),
				Err(Error::ApprovalRequired.into())
			);
			let call = authorized_call(1, operation);
			assert_ok!(Executive::apply_extrinsic(signed(2, call)).unwrap());
			assert_eq!(
				Proxy::find_proxy(&account(1), &account(4), Some(ProxyType::MiningBidRealPaysFee))
					.is_ok(),
				installed
			);
		}
	});
}

#[test]
fn failed_batch_consumes_nonce_and_reports_child_error_without_partial_transfers() {
	externalities().execute_with(|| {
		enroll(1, 2, 3);
		let failure = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(4).into(),
			value: 1000 * ARGON,
		});
		let batch = RuntimeCall::Utility(pallet_utility::Call::batch_all {
			calls: vec![transfer().into(), failure.into()],
		});
		let call = authorized_call(1, batch);
		let before = Balances::free_balance(account(4));
		assert_ok!(Executive::apply_extrinsic(signed(2, call.clone())).unwrap());
		assert_eq!(Balances::free_balance(account(4)), before);
		assert_eq!(
			Executive::apply_extrinsic(signed(2, call)).unwrap(),
			Err(Error::InvalidNonce.into())
		);
		assert!(System::events().iter().any(|record| matches!(
			&record.event,
			RuntimeEvent::AccountSecurity(pallet_account_security::Event::Executed {
				result: Err(_),
				..
			})
		)));
	});
}

#[test]
fn one_device_signature_covers_both_mining_setup_and_external_funding() {
	externalities().execute_with(|| {
		enroll(1, 2, 3);
		let batch = RuntimeCall::Utility(pallet_utility::Call::batch_all {
			calls: vec![
				RuntimeCall::Proxy(pallet_proxy::Call::add_proxy {
					delegate: account(5).into(),
					proxy_type: ProxyType::MiningBidRealPaysFee,
					delay: 0,
				})
				.into(),
				transfer().into(),
			],
		});
		let call = sign_call(execution_call(1, batch), &[2]);
		assert_ok!(Executive::apply_extrinsic(signed(1, call)).unwrap());
		assert!(Proxy::find_proxy(&account(1), &account(5), Some(ProxyType::MiningBidRealPaysFee))
			.is_ok());
	});
}

#[test]
fn routine_crosschain_collect_requires_no_exit_approval_and_keeps_fee_refund() {
	externalities().execute_with(|| {
		set_vault_delegate(1, account(1), account(5));
		enroll(1, 2, 3);
		let approval = council_approval(account(1));
		let amount = 5 * ARGON;
		let mut funding = <Balances as Balanced<AccountId>>::issue(amount);
		assert_ok!(Vaults::record_vault_frame_earnings(
			&mut funding,
			VaultTreasuryFrameEarnings {
				vault_id: 1,
				vault_operator_account_id: account(1),
				frame_id: MiningSlot::current_frame_id(),
				earnings: amount,
				earnings_for_vault: amount,
				capital_contributed: 0,
				capital_contributed_by_vault: 0,
			}
		));
		let before = Balances::free_balance(account(1));
		let batch = RuntimeCall::Utility(pallet_utility::Call::batch_all {
			calls: vec![
				approval.into(),
				RuntimeCall::TreasuryPositions(pallet_treasury_positions::Call::collect {}).into(),
			],
		});
		assert_ok!(Executive::apply_extrinsic(signed(1, batch)).unwrap());
		let payout = AccountCommitments::base_reward_share().mul_floor(amount);
		assert_eq!(Balances::free_balance(account(1)), before + payout);
	});
}

#[test]
fn zero_balance_devices_supply_proofs_and_main_pays_only_the_submission_fee() {
	externalities().execute_with(|| {
		enroll(1, 20, 21);
		let call = sign_call(execution_call(1, transfer()), &[20]);
		let before = Balances::free_balance(account(1));
		let recipient = Balances::free_balance(account(4));
		assert_ok!(Executive::apply_extrinsic(signed(1, call)).unwrap());
		assert!(Balances::free_balance(account(1)) < before - ARGON);
		assert_eq!(Balances::free_balance(account(4)), recipient + ARGON);
		assert_eq!(Balances::free_balance(account(20)), 0);
		assert_eq!(System::account_nonce(account(20)), 1);
		assert_eq!(System::account(account(20)).sufficients, 1);
	});
}

#[test]
fn nested_pending_multisigs_record_only_the_outer_approval_without_dispatching() {
	externalities().execute_with(|| {
		let mut call =
			RuntimeCall::System(frame_system::Call::remark_with_event { remark: vec![7] });
		for _ in 0..3 {
			call = RuntimeCall::Multisig(MultisigCall::as_multi {
				threshold: 2,
				other_signatories: vec![account(2)],
				maybe_timepoint: None,
				call: Box::new(call.into()),
				max_weight: Weight::zero(),
			});
		}
		let RuntimeCall::Multisig(MultisigCall::as_multi { call: child, .. }) = &call else {
			unreachable!()
		};
		let call_hash = blake2_256(&child.encode());
		let mut signatories = vec![account(1), account(2)];
		signatories.sort();
		let multisig = Multisig::multi_account_id(&signatories, 2);

		assert_ok!(Executive::apply_extrinsic(signed(1, call)).unwrap());
		assert_eq!(
			Multisigs::<Runtime>::get(multisig, call_hash).unwrap().approvals.as_slice(),
			&[account(1)]
		);
		assert_eq!(Multisigs::<Runtime>::iter().count(), 1);
		assert!(!System::events().iter().any(|record| matches!(
			record.event,
			RuntimeEvent::System(frame_system::Event::Remarked { .. })
		)));
	});
}

#[test]
fn stale_or_revoked_proxy_proposals_cannot_charge_the_main_account_through_a_relayer() {
	externalities().execute_with(|| {
		link_accounts(account(5), account(1), account(6));
		enroll(1, 20, 21);
		register_proxy(account(1), account(6), ProxyType::Any, 0);
		let proxied = RuntimeCall::Proxy(pallet_proxy::Call::proxy {
			real: account(1).into(),
			force_proxy_type: None,
			call: Box::new(transfer().into()),
		});
		let stale = sign_call(execution_call(6, proxied.clone()), &[6, 20]);
		let removal = RuntimeCall::Proxy(pallet_proxy::Call::remove_proxy {
			delegate: account(6).into(),
			proxy_type: ProxyType::Any,
			delay: 0,
		});
		let removal = sign_call(execution_call(1, removal), &[20]);
		assert_ok!(Executive::apply_extrinsic(signed(1, removal)).unwrap());

		let source_before = Balances::free_balance(account(6));
		let destination_before = Balances::free_balance(account(4));
		assert_eq!(
			Executive::apply_extrinsic(signed(5, stale)).unwrap(),
			Err(Error::InvalidNonce.into())
		);
		assert_eq!(Balances::free_balance(account(6)), source_before);
		let fresh = sign_call(execution_call(6, proxied), &[6, 20]);
		let nonce = NextNonce::<Runtime>::get(account(1));
		assert_ok!(Executive::apply_extrinsic(signed(5, fresh)).unwrap());
		assert_eq!(NextNonce::<Runtime>::get(account(1)), nonce + 1);
		assert!(System::events().iter().any(|record| matches!(
			&record.event,
			RuntimeEvent::AccountSecurity(SecurityEvent::Executed { result: Err(error), .. })
				if *error == pallet_proxy::Error::<Runtime>::NotProxy.into()
		)));
		assert_eq!(Balances::free_balance(account(6)), source_before);
		assert_eq!(Balances::free_balance(account(4)), destination_before);
	});
}

#[test]
fn detached_proofs_use_the_real_native_signing_payload_and_bind_the_genesis_hash() {
	externalities().execute_with(|| {
		enroll(1, 2, 3);
		let call = execution_call(1, transfer());
		let payload = AccountSecurity::approval_payload(&call, false).unwrap();
		// A fresh native account supplies the nonce-zero context used by detached proofs.
		let tx = signed(5, call.clone());
		let sp_runtime::generic::Preamble::Signed(_, signature, extra) = tx.preamble else {
			unreachable!()
		};
		let native =
			SignedPayload::new(crate::TransactionalCall::from(call.clone()), extra).unwrap();
		native.using_encoded(|bytes| {
			assert_eq!(bytes, payload.as_slice());
			assert!(signature.verify(bytes, &account(5)));
		});
		let approved = sign_call(call, &[2]);
		let vector = RuntimeCall::AccountSecurity(pallet_account_security::Call::execute {
			account: AccountId::new([0x11; 32]),
			call: Box::new(RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
				dest: AccountId::new([0x22; 32]).into(),
				value: 123,
			})),
			authorization: Authorization {
				group: AccountId::new([0x11; 32]),
				nonce: 9,
				expires_at: 100,
				policy_hash: [0x33; 32],
			},
			approvals: Default::default(),
		});
		// Fixed fixture versions keep the shared JavaScript vector stable across upgrades.
		let (_, extensions, mut signing_context) = native.deconstruct();
		let (_, _, spec_version, transaction_version, ..) = &mut signing_context;
		*spec_version = 1;
		*transaction_version = 1;
		let vector = SignedPayload::from_raw(
			crate::TransactionalCall::from(vector),
			extensions.clone(),
			signing_context,
		);
		let composite_signer = AccountId::new([
			0xf9, 0x39, 0x80, 0x41, 0xbc, 0xb2, 0x47, 0xd3, 0xab, 0x67, 0xe2, 0x29, 0x75, 0x0b,
			0x9c, 0x5e, 0x09, 0x6a, 0xc8, 0xc7, 0xf4, 0xc8, 0x97, 0x20, 0x21, 0x13, 0xfe, 0x28,
			0x76, 0xf9, 0x98, 0xa6,
		]);
		vector.using_encoded(|bytes| {
			assert_eq!(
				blake2_256(bytes),
				[
					80, 54, 218, 218, 43, 143, 110, 98, 170, 158, 41, 34, 77, 91, 127, 236, 77, 45,
					92, 65, 128, 197, 239, 153, 36, 42, 245, 184, 229, 230, 88, 85,
				]
			);
			let composite_payload = composite::signing_payload(&composite_signer, bytes);
			assert_eq!(
				blake2_256(&composite_payload),
				[
					0x5f, 0xce, 0x95, 0xe8, 0x78, 0x44, 0x31, 0xda, 0x22, 0x06, 0xf2, 0xe5, 0x41,
					0x77, 0x2a, 0xce, 0x63, 0xf6, 0x2f, 0xda, 0xad, 0xac, 0x47, 0x15, 0x5f, 0xef,
					0xcf, 0x6d, 0xb4, 0x34, 0xc0, 0x22
				]
			);
		});
		let registration_vector = RuntimeCall::OperationalAccounts(OperationalCall::register {
			registration: OperationalRegistration::V2(RegistrationV2 {
				operational_account: AccountId::new([0x11; 32]),
				vault_account: AccountId::new([0x22; 32]),
				mining_account: AccountId::new([0x33; 32]),
				encryption_pubkey: OpaqueEncryptionPubkey([0x44; 32]),
				access_proof: None,
				consent: OperationalRegistrationConsent {
					authorization: Authorization {
						group: AccountId::new([0x22; 32]),
						nonce: 9,
						expires_at: 100,
						policy_hash: [0x33; 32],
					},
					linked_accounts: vec![AccountId::new([0x55; 32])].try_into().unwrap(),
					approvals: Default::default(),
				},
			}),
		});
		let registration_vector = SignedPayload::from_raw(
			crate::TransactionalCall::from(registration_vector),
			extensions.clone(),
			signing_context,
		);
		registration_vector.using_encoded(|bytes| {
			assert_eq!(
				blake2_256(bytes),
				[
					139, 237, 71, 134, 189, 157, 87, 93, 255, 109, 81, 30, 52, 186, 52, 194, 67,
					247, 252, 148, 234, 141, 163, 33, 41, 241, 229, 174, 175, 225, 194, 147
				]
			);
		});
		let long_call = RuntimeCall::AccountSecurity(pallet_account_security::Call::execute {
			account: AccountId::new([0x11; 32]),
			call: Box::new(RuntimeCall::System(frame_system::Call::remark {
				remark: vec![0x66; 600],
			})),
			authorization: Authorization {
				group: AccountId::new([0x11; 32]),
				nonce: 9,
				expires_at: 100,
				policy_hash: [0x33; 32],
			},
			approvals: Default::default(),
		});
		assert!(long_call.encode().len() > 256);
		let long_vector = SignedPayload::from_raw(
			crate::TransactionalCall::from(long_call),
			extensions,
			signing_context,
		);
		long_vector.using_encoded(|bytes| {
			assert_eq!(bytes.len(), 32);
			assert_eq!(
				blake2_256(&composite::signing_payload(&composite_signer, bytes)),
				[
					0xc8, 0xf8, 0x70, 0x08, 0x3c, 0x9f, 0xdf, 0x7e, 0xa9, 0x30, 0x40, 0xe2, 0x15,
					0x1a, 0x6a, 0xae, 0xef, 0x95, 0xed, 0xf6, 0xc5, 0xac, 0xf3, 0x47, 0x5b, 0x1c,
					0xc4, 0x8e, 0xdd, 0xd9, 0xbd, 0xeb,
				]
			);
		});

		let nonce = NextNonce::<Runtime>::get(account(1));
		frame_system::BlockHash::<Runtime>::insert(0, H256::repeat_byte(7));
		assert_eq!(
			Executive::apply_extrinsic(signed(1, approved)).unwrap(),
			Err(Error::InvalidSignature.into())
		);
		assert_eq!(NextNonce::<Runtime>::get(account(1)), nonce);
	});
}

#[test]
#[ignore = "Requires an existing ECCP256 PIV key; run testing/signers/run.sh yubikey"]
fn yubikey_piv_enrolls_and_authorizes_without_a_funded_signer() {
	use argon_primitives::account_security::P256Public;
	use p256::{pkcs8::DecodePublicKey, PublicKey};
	use std::{env, path::PathBuf, process::Command};

	let slot = env::var("ARGON_YUBIKEY_SLOT").expect("explicit existing PIV slot required");
	let directory = PathBuf::from(env::var_os("ARGON_YUBIKEY_TEST_DIR").unwrap());
	let certificate = directory.join("certificate.pem");
	assert!(Command::new("yubico-piv-tool")
		.args(["-a", "read-certificate", "-s", &slot, "-o"])
		.arg(&certificate)
		.status()
		.expect("yubico-piv-tool must be installed")
		.success());
	let pem = Command::new("openssl")
		.args(["x509", "-pubkey", "-noout", "-in"])
		.arg(&certificate)
		.output()
		.expect("openssl must be installed");
	assert!(pem.status.success());
	let public = PublicKey::from_public_key_pem(std::str::from_utf8(&pem.stdout).unwrap())
		.expect("the existing slot certificate must contain a P-256 key");
	let public = P256Public::from_sec1_bytes(&public.to_sec1_bytes()).unwrap();
	let device = public.signer_id();

	externalities().execute_with(|| {
		let mut policy = enrollment(2, 3);
		policy.signers = vec![device.clone().into()].try_into().unwrap();
		let register = sign_call(registration_call(1, policy), &[3]);
		let register = yubikey_approval(register, &public, &slot, &directory);
		assert_ok!(Executive::apply_extrinsic(signed(1, register)).unwrap());

		assert_eq!(System::account(&device).sufficients, 1);
		assert_eq!(System::account_nonce(&device), 1);
		assert_eq!(Balances::free_balance(&device), 0);
		let execute = yubikey_approval(execution_call(1, transfer()), &public, &slot, &directory);
		let mut altered = execute.clone();
		let RuntimeCall::AccountSecurity(pallet_account_security::Call::execute { call, .. }) =
			&mut altered
		else {
			unreachable!()
		};
		let RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive { value, .. }) =
			call.as_mut()
		else {
			unreachable!()
		};
		*value += ARGON;

		let balance = Balances::free_balance(account(4));
		let nonce = NextNonce::<Runtime>::get(account(1));
		assert_eq!(
			Executive::apply_extrinsic(signed(1, altered)).unwrap(),
			Err(Error::InvalidSignature.into())
		);
		assert_eq!(Balances::free_balance(account(4)), balance);
		assert_eq!(NextNonce::<Runtime>::get(account(1)), nonce);

		assert_ok!(Executive::apply_extrinsic(signed(1, execute.clone())).unwrap());
		assert_eq!(Balances::free_balance(account(4)), balance + ARGON);
		assert_eq!(NextNonce::<Runtime>::get(account(1)), nonce + 1);
		assert_eq!(
			Executive::apply_extrinsic(signed(1, execute)).unwrap(),
			Err(Error::InvalidNonce.into())
		);
		assert_eq!(System::account(&device).sufficients, 1);
		assert_eq!(System::account_nonce(&device), 1);
	});
}

fn transfer() -> RuntimeCall {
	RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
		dest: account(4).into(),
		value: ARGON,
	})
}

#[test]
fn fee_wallet_refills_are_internal_and_external_spends_require_group_approval() {
	use pallet_account_commitments::{
		Call as CommitmentCall, CommitmentTerms, CommitmentsByDefaultAccount,
	};

	externalities().execute_with(|| {
		set_vault_delegate(1, account(1), account(4));
		enroll(1, 2, 3);

		let proxy = RuntimeCall::Proxy(pallet_proxy::Call::add_proxy {
			delegate: account(7).into(),
			proxy_type: ProxyType::MiningBidRealPaysFee,
			delay: 0,
		});
		assert_ok!(Executive::apply_extrinsic(signed(2, authorized_call(1, proxy))).unwrap());
		assert_eq!(AccountSecurity::default_account(&account(4)), account(4));
		assert_eq!(AccountSecurity::default_account(&account(7)), account(7));
		let consent = sign_call(link_accounts_call(1, &[4, 7]), &[2, 4, 7]);
		assert_ok!(consent.dispatch(RuntimeOrigin::signed(account(1))));
		assert_eq!(AccountSecurity::default_account(&account(4)), account(1));
		assert_eq!(AccountSecurity::default_account(&account(7)), account(1));

		let commitment = RuntimeCall::AccountCommitments(CommitmentCall::set_commitment {
			terms: Some(CommitmentTerms { notice_frames: 30 }),
		});
		assert_ok!(Executive::apply_extrinsic(signed(2, authorized_call(1, commitment))).unwrap());
		let before = CommitmentsByDefaultAccount::<Runtime>::get(account(1));

		for (from, to) in [(1, 4), (4, 1), (1, 7), (7, 1)] {
			let transfer = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
				dest: account(to).into(),
				value: ARGON,
			});
			assert_ok!(Executive::apply_extrinsic(signed(from, transfer)).unwrap());
		}
		assert_eq!(CommitmentsByDefaultAccount::<Runtime>::get(account(1)), before);

		let exit = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(9).into(),
			value: ARGON,
		});
		for wallet in [4, 7] {
			System::set_block_consumed_resources(Weight::zero(), 0);
			assert_eq!(
				Executive::apply_extrinsic(signed(wallet, exit.clone())),
				Err(Error::ApprovalRequired.into())
			);
			assert_ok!(Executive::apply_extrinsic(signed(
				2,
				authorized_call(wallet, exit.clone())
			))
			.unwrap());
			System::assert_has_event(
				pallet_account_security::Event::<Runtime>::Executed {
					account: account(wallet),
					nonce: NextNonce::<Runtime>::get(account(1)) - 1,
					result: Err(
						pallet_account_commitments::Error::<Runtime>::InsufficientNotice.into()
					),
				}
				.into(),
			);
		}
	});
}

#[test]
fn role_assignment_does_not_merge_investment_and_a_failed_opt_in_leaves_it_external() {
	use pallet_account_commitments::{
		CommitmentTerms, CommitmentsByDefaultAccount, Error as CommitmentError,
	};

	externalities().execute_with(|| {
		enroll(1, 2, 3);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(account(7)),
			Some(CommitmentTerms { notice_frames: 30 })
		));
		let original = CommitmentsByDefaultAccount::<Runtime>::get(account(7));
		let proxy = RuntimeCall::Proxy(pallet_proxy::Call::add_proxy {
			delegate: account(7).into(),
			proxy_type: ProxyType::MiningBidRealPaysFee,
			delay: 0,
		});
		assert_ok!(TransactionalCall::from(proxy).dispatch(RuntimeOrigin::signed(account(1))));
		set_vault_delegate(1, account(1), account(8));
		assert_noop!(
			Vaults::set_delegate_account(RuntimeOrigin::signed(account(1)), Some(account(7))),
			pallet_vaults::Error::<Runtime>::DelegateNotAssociated
		);
		assert_eq!(AccountSecurity::default_account(&account(7)), account(7));
		assert_eq!(CommitmentsByDefaultAccount::<Runtime>::get(account(7)), original);

		let nonce = NextNonce::<Runtime>::get(account(1));
		let consent = sign_call(link_accounts_call(1, &[7]), &[2, 7]);
		assert_noop!(
			consent.dispatch(RuntimeOrigin::signed(account(1))),
			CommitmentError::<Runtime>::AccountAlreadyCommitted
		);
		assert_eq!(NextNonce::<Runtime>::get(account(1)), nonce);
		assert_eq!(AccountSecurity::default_account(&account(7)), account(7));
		assert_eq!(CommitmentsByDefaultAccount::<Runtime>::get(account(7)), original);
	});
}

#[test]
fn associated_wallets_keep_withdrawal_and_burn_rules_after_permissions_are_removed() {
	use pallet_account_commitments::{CommitmentTerms, Error as CommitmentError};
	externalities().execute_with(|| {
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(account(1)),
			Some(CommitmentTerms { notice_frames: 30 })
		));
		for seed in [1, 10] {
			pallet_account_commitments::CommitmentsByDefaultAccount::<Runtime>::mutate(
				account(seed),
				|record| {
					record.investment_history_backfilled_to_block = Some(0);
				},
			);
		}
		pallet_account_commitments::InvestmentHistoryBackfilledToBlock::<Runtime>::put(43);

		let funding = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(1).into(),
			value: 10 * ARGON,
		});
		assert_ok!(TransactionalCall::from(funding).dispatch(RuntimeOrigin::signed(account(8))));
		assert_ok!(sign_call(link_accounts_call(1, &[10]), &[10])
			.dispatch(RuntimeOrigin::signed(account(1))));
		let payment = RuntimeCall::Balances(pallet_balances::Call::transfer_allow_death {
			dest: account(10).into(),
			value: 100 * ARGON,
		});
		assert_ok!(TransactionalCall::from(payment).dispatch(RuntimeOrigin::signed(account(1))));
		assert!(AccountSecurity::linked_accounts(&account(1)).contains(&account(10)));
		assert_noop!(
			AccountCommitments::approve_principal_exit(
				RuntimeOrigin::signed(account(1)),
				AssetKind::Argon,
				ARGON,
				0,
				0
			),
			CommitmentError::<Runtime>::InsufficientForfeiture
		);
		let exit = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(8).into(),
			value: ARGON,
		});
		assert_eq!(
			Executive::apply_extrinsic(signed(10, exit)).unwrap(),
			Err(CommitmentError::<Runtime>::InsufficientNotice.into())
		);

		register_proxy(account(1), account(10), ProxyType::MiningBidRealPaysFee, 0);
		let remove = RuntimeCall::Proxy(pallet_proxy::Call::remove_proxy {
			delegate: account(10).into(),
			proxy_type: ProxyType::MiningBidRealPaysFee,
			delay: 0,
		});
		assert_ok!(TransactionalCall::from(remove).dispatch(RuntimeOrigin::signed(account(1))));
		assert_eq!(AccountSecurity::default_account(&account(10)), account(1));
		let unlink = RuntimeCall::AccountSecurity(pallet_account_security::Call::unlink_accounts {
			account: account(1),
			linked_accounts: vec![account(10)].try_into().unwrap(),
			authorization: authorization(&account(1)),
			approvals: Default::default(),
		});
		assert_noop!(
			unlink.clone().dispatch(RuntimeOrigin::signed(account(1))),
			CommitmentError::<Runtime>::WalletNotEmpty
		);
		let return_funds = RuntimeCall::Balances(pallet_balances::Call::transfer_all {
			dest: account(1).into(),
			keep_alive: false,
		});
		assert_ok!(
			TransactionalCall::from(return_funds).dispatch(RuntimeOrigin::signed(account(10)))
		);
		assert_ok!(unlink.dispatch(RuntimeOrigin::signed(account(1))));
		assert_eq!(AccountSecurity::default_account(&account(10)), account(10));
		assert!(!AccountSecurity::linked_accounts(&account(1)).contains(&account(10)));
		assert_eq!(
			pallet_account_commitments::CommitmentsByDefaultAccount::<Runtime>::get(account(10))
				.available_investment_in_microgons(),
			0
		);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(account(10)),
			Some(CommitmentTerms { notice_frames: 15 })
		));
		assert_eq!(
			pallet_account_commitments::CommitmentsByDefaultAccount::<Runtime>::get(account(1))
				.available_investment_in_microgons(),
			10 * ARGON
		);

		let payment = RuntimeCall::Balances(pallet_balances::Call::transfer_allow_death {
			dest: account(10).into(),
			value: ARGON,
		});
		assert_noop!(
			TransactionalCall::from(payment).dispatch(RuntimeOrigin::signed(account(1))),
			CommitmentError::<Runtime>::InsufficientNotice
		);
	});
}

#[test]
fn operator_setup_supports_batched_association_and_vault_creation() {
	use argon_primitives::{
		bitcoin::{BitcoinNetwork, OpaqueBitcoinXpub},
		vault::VaultTerms,
	};
	use pallet_account_commitments::CommitmentTerms;
	for protected in [false, true] {
		externalities().execute_with(|| {
			registration_minimums(account(1));
			assert_ok!(AccountCommitments::set_commitment(
				RuntimeOrigin::signed(account(1)),
				Some(CommitmentTerms { notice_frames: 30 })
			));
			if protected {
				enroll(1, 2, 3);
			}
			let mut signers = vec![5, 6, 4, 10];
			if protected {
				signers.push(2);
			}
			let association = sign_call(link_accounts_call(1, &[5, 6, 4, 10]), &signers);
			let mut xpub = [0u8; 78];
			let version = if <BitcoinUtxos as Get<BitcoinNetwork>>::get() == BitcoinNetwork::Bitcoin
			{
				[0x04, 0x88, 0xb2, 0x1e]
			} else {
				[0x04, 0x35, 0x87, 0xcf]
			};
			xpub[..4].copy_from_slice(&version);
			xpub[4] = 1;
			xpub[9..13].copy_from_slice(&0x80000000u32.to_be_bytes());
			xpub[13..45].fill(1);
			xpub[45..].copy_from_slice(&sp_core::ecdsa::Pair::from_seed(&[12; 32]).public().0);
			let vault_config = pallet_vaults::VaultConfig {
				delegate_account_id: Some(account(10)),
				securitization: ARGON,
				terms: VaultTerms {
					bitcoin_annual_percent_rate: FixedU128::zero(),
					bitcoin_base_fee: 0,
				},
				bitcoin_xpubkey: OpaqueBitcoinXpub(xpub),
			};

			let create = RuntimeCall::Vaults(pallet_vaults::Call::create {
				vault_config: vault_config.clone(),
			});
			if protected {
				assert_ok!(Executive::apply_extrinsic(signed(1, association)).unwrap());
				let signup = RuntimeCall::OperationalAccounts(OperationalCall::register {
					registration: registration(5, 1, 6),
				});
				assert_ok!(Executive::apply_extrinsic(signed(5, sign_call(signup, &[1, 5, 6, 2])))
					.unwrap());
				assert_ok!(
					Executive::apply_extrinsic(signed(1, authorized_call(1, create))).unwrap()
				);
			} else {
				let pallet_operational_accounts::Registration::V2(mut package) =
					registration(5, 1, 6);
				package.consent.authorization.nonce += 1;
				let signup = RuntimeCall::OperationalAccounts(OperationalCall::register {
					registration: pallet_operational_accounts::Registration::V2(package),
				});
				let signup = sign_call(signup, &[1, 5, 6]);
				let mut foreign = vault_config;
				foreign.delegate_account_id = Some(account(11));
				let failed = RuntimeCall::Utility(pallet_utility::Call::batch_all {
					calls: vec![
						association.clone().into(),
						signup.clone().into(),
						RuntimeCall::Vaults(pallet_vaults::Call::create { vault_config: foreign })
							.into(),
					],
				});
				assert_eq!(
					Executive::apply_extrinsic(signed(1, failed)).unwrap(),
					Err(pallet_vaults::Error::<Runtime>::DelegateNotAssociated.into())
				);
				assert!(!LinkedAccounts::<Runtime>::contains_key(account(5)));
				assert_eq!(AccountSecurity::default_account(&account(10)), account(10));
				assert_eq!(
					AccountCommitments::active_commitment(&account(1)),
					Some(CommitmentTerms { notice_frames: 30 })
				);
				let setup = RuntimeCall::Utility(pallet_utility::Call::batch_all {
					calls: vec![association.into(), signup.into(), create.into()],
				});
				assert_ok!(Executive::apply_extrinsic(signed(1, setup)).unwrap());
			}

			for seed in [1, 5, 6, 4, 10] {
				assert_eq!(AccountSecurity::default_account(&account(seed)), account(1));
				assert!(AccountSecurity::linked_accounts(&account(1)).contains(&account(seed)));
				assert_eq!(
					AccountCommitments::active_commitment(&account(seed)),
					Some(CommitmentTerms { notice_frames: CommitmentMaxNoticeFrames::get() })
				);
			}
			let vault_id = pallet_vaults::VaultIdByOperator::<Runtime>::get(account(1)).unwrap();
			assert_eq!(
				pallet_vaults::VaultsById::<Runtime>::get(vault_id).unwrap().delegate_account_id,
				Some(account(10))
			);
			assert_noop!(
				Vaults::set_delegate_account(RuntimeOrigin::signed(account(1)), Some(account(11))),
				pallet_vaults::Error::<Runtime>::DelegateNotAssociated
			);
			let remove = RuntimeCall::Vaults(pallet_vaults::Call::set_delegate_account {
				delegate_account_id: None,
			});
			let remove = if protected { authorized_call(1, remove) } else { remove };
			assert_ok!(Executive::apply_extrinsic(signed(1, remove)).unwrap());
			assert_eq!(AccountSecurity::default_account(&account(10)), account(1));
		});
	}
}

#[test]
fn account_groups_allow_linked_accounts_to_remove_unrelated_proxy_roles() {
	externalities().execute_with(|| {
		register_proxy(account(7), account(8), ProxyType::Any, 0);
		register_proxy(account(1), account(7), ProxyType::MiningBidRealPaysFee, 0);
		let consent = sign_call(link_accounts_call(1, &[7]), &[7]);
		assert_ok!(consent.dispatch(RuntimeOrigin::signed(account(1))));
		enroll(1, 2, 3);
		assert_eq!(AccountSecurity::default_account(&account(7)), account(1));

		let remove = RuntimeCall::Proxy(pallet_proxy::Call::remove_proxies {});
		assert_ok!(TransactionalCall::from(remove).dispatch(RuntimeOrigin::signed(account(7))));
		assert!(pallet_proxy::Proxies::<Runtime>::get(account(7)).0.is_empty());
		assert_eq!(AccountSecurity::default_account(&account(7)), account(1));
	});
}

#[test]
fn account_groups_do_not_initialize_when_unused_commitment_terms_are_cleared() {
	externalities().execute_with(|| {
		assert_ok!(AccountCommitments::set_commitment(RuntimeOrigin::signed(account(1)), None));
		let add = RuntimeCall::Proxy(pallet_proxy::Call::add_proxy {
			delegate: account(7).into(),
			proxy_type: ProxyType::MiningBidRealPaysFee,
			delay: 0,
		});
		assert_ok!(TransactionalCall::from(add).dispatch(RuntimeOrigin::signed(account(1))));
		assert_eq!(AccountSecurity::default_account(&account(7)), account(7));

		let remove = RuntimeCall::Proxy(pallet_proxy::Call::remove_proxies {});
		assert_ok!(TransactionalCall::from(remove).dispatch(RuntimeOrigin::signed(account(1))));
		assert!(pallet_proxy::Proxies::<Runtime>::get(account(1)).0.is_empty());
	});
}

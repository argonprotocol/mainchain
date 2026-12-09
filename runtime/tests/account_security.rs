use super::mock::{
	account, authorized_call, council_approval, enroll, enrollment, execution_call, externalities,
	link_accounts, link_fee_wallets_call, register_proxy, registration, registration_call,
	registration_minimums, set_vault_delegate, sign_call, signed, yubikey_approval,
};
use crate::*;
use argon_primitives::{
	account_security::composite,
	vault::{TreasuryVaultProvider, VaultTreasuryFrameEarnings},
};
use codec::Encode;
use frame_support::{assert_noop, assert_ok, traits::fungible::Balanced};
use pallet_account_security::{
	Authorization, Error as SecurityError, Event as SecurityEvent, NextNonce, Registrations,
};
use pallet_multisig::{Call as MultisigCall, Multisigs};
use pallet_operational_accounts::{
	Call as OperationalCall, OperationalAccountBySubAccount, OperationalAccounts as LinkedAccounts,
};
use sp_core::hashing::blake2_256;
use sp_runtime::traits::{Dispatchable, Verify};

type Error = SecurityError<Runtime>;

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
fn operational_linking_preserves_policies_and_invalidates_precollected_authorizations() {
	externalities().execute_with(|| {
		registration_minimums(account(1));
		enroll(5, 2, 3);
		enroll(1, 2, 3);
		let exit = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(4).into(),
			value: ARGON,
		});
		let stale = authorized_call(5, exit);
		let register = RuntimeCall::OperationalAccounts(OperationalCall::register {
			registration: registration(5, 1, 6),
		});
		assert_eq!(
			Executive::apply_extrinsic(signed(5, register.clone())),
			Err(Error::ApprovalRequired.into())
		);
		let call = authorized_call(5, register);
		assert_ok!(Executive::apply_extrinsic(signed(2, call)).unwrap());
		assert!(!Registrations::<Runtime>::contains_key(account(5)));
		assert!(Registrations::<Runtime>::contains_key(account(1)));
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
		let call = sign_call(execution_call(5, register), &[5, 1]);
		assert_ok!(Executive::apply_extrinsic(signed(1, call)).unwrap());

		assert!(!LinkedAccounts::<Runtime>::contains_key(account(5)));
		assert!(!OperationalAccountBySubAccount::<Runtime>::contains_key(account(1)));
		assert!(Registrations::<Runtime>::contains_key(account(5)));
		assert!(!Registrations::<Runtime>::contains_key(account(1)));
		assert!(System::events().iter().any(|record| matches!(
			&record.event,
			RuntimeEvent::AccountSecurity(SecurityEvent::Executed {
				result: Err(error),
				..
			}) if *error == Error::KeysNotIndependent.into()
		)));
	});
}

#[test]
fn commitment_rejection_rolls_back_security_reconciliation_when_linking() {
	use pallet_account_commitments::{CommitmentTerms, CommitmentsByDefaultAccount};
	externalities().execute_with(|| {
		registration_minimums(account(1));
		enroll(5, 2, 3);
		let terms = CommitmentTerms { notice_frames: 90, exit_circulation: 1_000_000_000 * ARGON };

		assert!(!LinkedAccounts::<Runtime>::contains_key(account(6)));
		assert!(!OperationalAccountBySubAccount::<Runtime>::contains_key(account(6)));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(account(6)),
			Some(terms),
			0,
			0
		));

		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(account(1)),
			Some(terms),
			0,
			0
		));

		let register = RuntimeCall::OperationalAccounts(OperationalCall::register {
			registration: registration(5, 1, 6),
		});
		let call = authorized_call(5, register.clone());
		assert_ok!(Executive::apply_extrinsic(signed(2, call)).unwrap());
		assert!(System::events().iter().any(|record| matches!(
			&record.event,
			RuntimeEvent::AccountSecurity(SecurityEvent::Executed { result: Err(error), .. })
				if *error == pallet_account_commitments::Error::<Runtime>::AccountAlreadyCommitted.into()
		)));
		assert!(!LinkedAccounts::<Runtime>::contains_key(account(5)));
		assert!(Registrations::<Runtime>::contains_key(account(5)));
		assert!(!Registrations::<Runtime>::contains_key(account(1)));
		assert_eq!(
			CommitmentsByDefaultAccount::<Runtime>::get(account(6))
				.commitment
				.unwrap()
				.initial,
			terms
		);

		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(account(6)),
			None,
			0,
			0
		));
		let release_frame = MiningSlot::current_frame_id() + terms.notice_frames;
		pallet_mining_slot::NextFrameId::<Runtime>::put(release_frame + 1);
		let call = authorized_call(5, register);
		assert_ok!(Executive::apply_extrinsic(signed(2, call)).unwrap());
		assert!(LinkedAccounts::<Runtime>::contains_key(account(5)));
		assert!(Registrations::<Runtime>::contains_key(account(1)));
		assert!(!CommitmentsByDefaultAccount::<Runtime>::contains_key(account(6)));
		assert_eq!(
			AccountCommitments::reward_share(&account(6)),
			AccountCommitments::reward_share(&account(1))
		);
		assert_noop!(
			AccountCommitments::set_commitment(RuntimeOrigin::signed(account(5)), None, 0, 0),
			pallet_account_commitments::Error::<Runtime>::NotDefaultAccount
		);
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
fn assigning_a_vault_delegate_does_not_claim_its_wallet() {
	externalities().execute_with(|| {
		set_vault_delegate(1, account(1), account(8));
		enroll(1, 2, 3);
		assert_ok!(Vaults::set_delegate_account(
			RuntimeOrigin::signed(account(1)),
			Some(account(7))
		));
		assert_eq!(AccountSecurity::default_account(&account(7)), account(7));
		let consent = sign_call(link_fee_wallets_call(1, &[7]), &[2, 7]);
		assert_ok!(consent.dispatch(RuntimeOrigin::signed(account(1))));
		assert_eq!(AccountSecurity::default_account(&account(7)), account(1));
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
			signing_context.clone(),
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
		let consent = sign_call(link_fee_wallets_call(1, &[4, 7]), &[2, 4, 7]);
		assert_ok!(consent.dispatch(RuntimeOrigin::signed(account(1))));
		assert_eq!(AccountSecurity::default_account(&account(4)), account(1));
		assert_eq!(AccountSecurity::default_account(&account(7)), account(1));

		let commitment = RuntimeCall::AccountCommitments(CommitmentCall::set_commitment {
			terms: Some(CommitmentTerms {
				notice_frames: 30,
				exit_circulation: 100_000_000 * ARGON,
			}),
			withdrawable_argons: 0,
			withdrawable_argonots: 0,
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
			Some(CommitmentTerms { notice_frames: 30, exit_circulation: 100_000_000 * ARGON }),
			0,
			0
		));
		let original = CommitmentsByDefaultAccount::<Runtime>::get(account(7));
		let proxy = RuntimeCall::Proxy(pallet_proxy::Call::add_proxy {
			delegate: account(7).into(),
			proxy_type: ProxyType::MiningBidRealPaysFee,
			delay: 0,
		});
		assert_ok!(TransactionalCall::from(proxy).dispatch(RuntimeOrigin::signed(account(1))));
		set_vault_delegate(1, account(1), account(8));
		assert_ok!(Vaults::set_delegate_account(
			RuntimeOrigin::signed(account(1)),
			Some(account(7))
		));
		assert_eq!(AccountSecurity::default_account(&account(7)), account(7));
		assert_eq!(CommitmentsByDefaultAccount::<Runtime>::get(account(7)), original);

		let nonce = NextNonce::<Runtime>::get(account(1));
		let consent = sign_call(link_fee_wallets_call(1, &[7]), &[2, 7]);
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
fn fee_wallets_can_leave_with_free_dust_after_returning_funds_and_removing_the_last_role() {
	use pallet_account_commitments::{CommitmentTerms, Error as CommitmentError};

	externalities().execute_with(|| {
		let owner = account(1);
		let fee_wallet = account(7);
		set_vault_delegate(1, owner.clone(), fee_wallet.clone());
		let add = RuntimeCall::Proxy(pallet_proxy::Call::add_proxy {
			delegate: fee_wallet.clone().into(),
			proxy_type: ProxyType::MiningBidRealPaysFee,
			delay: 0,
		});
		assert_ok!(TransactionalCall::from(add).dispatch(RuntimeOrigin::signed(owner.clone())));
		let consent = sign_call(link_fee_wallets_call(1, &[7]), &[7]);
		assert_ok!(consent.dispatch(RuntimeOrigin::signed(owner.clone())));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(owner.clone()),
			Some(CommitmentTerms { notice_frames: 30, exit_circulation: 100_000_000 * ARGON }),
			0,
			0
		));
		assert_eq!(AccountSecurity::default_account(&fee_wallet), owner);
		assert_ok!(Vaults::set_delegate_account(
			RuntimeOrigin::signed(owner.clone()),
			Some(account(8))
		));
		// Still a mining fee proxy after replacing the vault role.
		assert_eq!(AccountSecurity::default_account(&fee_wallet), owner);
		let remove = RuntimeCall::Proxy(pallet_proxy::Call::remove_proxy {
			delegate: fee_wallet.clone().into(),
			proxy_type: ProxyType::MiningBidRealPaysFee,
			delay: 0,
		});
		assert_noop!(
			TransactionalCall::from(remove.clone()).dispatch(RuntimeOrigin::signed(owner.clone())),
			CommitmentError::<Runtime>::WalletNotEmpty
		);
		assert_ok!(TransactionalCall::from(RuntimeCall::Balances(
			pallet_balances::Call::transfer_all { dest: owner.clone().into(), keep_alive: false }
		))
		.dispatch(RuntimeOrigin::signed(fee_wallet.clone())));
		let argon_dust = <Balances as InspectT<AccountId>>::minimum_balance();
		let argonot_dust = <Ownership as InspectT<AccountId>>::minimum_balance();
		assert_ok!(Balances::force_set_balance(
			RuntimeOrigin::root(),
			fee_wallet.clone().into(),
			argon_dust
		));
		assert_ok!(Ownership::force_set_balance(
			RuntimeOrigin::root(),
			fee_wallet.clone().into(),
			argonot_dust + 1
		));
		assert_noop!(
			TransactionalCall::from(remove.clone()).dispatch(RuntimeOrigin::signed(owner.clone())),
			CommitmentError::<Runtime>::WalletNotEmpty
		);
		assert_ok!(Ownership::force_set_balance(
			RuntimeOrigin::root(),
			fee_wallet.clone().into(),
			argonot_dust
		));
		assert_ok!(TransactionalCall::from(remove).dispatch(RuntimeOrigin::signed(owner.clone())));
		assert_eq!(AccountSecurity::default_account(&fee_wallet), fee_wallet);
		assert!(!pallet_account_security::ManagedWalletOwnerByAccount::<Runtime>::contains_key(
			account(7)
		));
	});
}

#[test]
fn operational_linking_preserves_consented_service_wallets_of_new_primary_members() {
	externalities().execute_with(|| {
		registration_minimums(account(1));
		enroll(5, 2, 3);
		set_vault_delegate(1, account(1), account(4));
		let consent = sign_call(link_fee_wallets_call(1, &[4]), &[4]);
		assert_ok!(consent.dispatch(RuntimeOrigin::signed(account(1))));
		let registration = RuntimeCall::OperationalAccounts(OperationalCall::register {
			registration: registration(5, 1, 6),
		});
		let approved = authorized_call(5, registration);
		assert_ok!(Executive::apply_extrinsic(signed(2, approved)).unwrap());
		assert_eq!(AccountSecurity::default_account(&account(4)), account(1));
		assert!(AccountSecurity::linked_accounts(&account(1)).contains(&account(4)));
		let payment = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(9).into(),
			value: ARGON,
		});
		assert_eq!(
			Executive::apply_extrinsic(signed(4, payment)),
			Err(Error::ApprovalRequired.into())
		);
	});
}

#[test]
fn commitment_only_linking_preserves_consented_service_wallets() {
	use pallet_account_commitments::{CommitmentTerms, Error as CommitmentError};
	externalities().execute_with(|| {
		registration_minimums(account(1));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(account(1)),
			Some(CommitmentTerms { notice_frames: 30, exit_circulation: 100_000_000 * ARGON }),
			0,
			0
		));
		set_vault_delegate(1, account(5), account(4));
		let consent = sign_call(link_fee_wallets_call(5, &[4]), &[4]);
		assert_ok!(consent.dispatch(RuntimeOrigin::signed(account(5))));
		let registration = RuntimeCall::OperationalAccounts(OperationalCall::register {
			registration: registration(5, 1, 6),
		});
		assert_ok!(Executive::apply_extrinsic(signed(5, registration)).unwrap());
		assert_eq!(AccountSecurity::default_account(&account(4)), account(1));
		assert!(AccountSecurity::linked_accounts(&account(1)).contains(&account(4)));
		let payment = RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
			dest: account(9).into(),
			value: ARGON,
		});
		assert_eq!(
			Executive::apply_extrinsic(signed(4, payment)).unwrap(),
			Err(CommitmentError::<Runtime>::InsufficientNotice.into())
		);
	});
}

#[test]
fn account_groups_allow_fee_wallets_to_remove_unrelated_proxy_roles() {
	externalities().execute_with(|| {
		register_proxy(account(7), account(8), ProxyType::Any, 0);
		register_proxy(account(1), account(7), ProxyType::MiningBidRealPaysFee, 0);
		let consent = sign_call(link_fee_wallets_call(1, &[7]), &[7]);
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
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(account(1)),
			None,
			0,
			0
		));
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

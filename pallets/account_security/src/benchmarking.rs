use super::*;
use alloc::format;
use argon_primitives::account_security::{
	composite,
	post_quantum::{
		verify_ml_dsa87 as verify_ml_dsa87_signature,
		verify_slh_dsa_sha2_256s as verify_slh_dsa_signature,
	},
	ApprovalSignature, P256Public, P256Signature,
};
use core::{hint::black_box, iter::once};
use fips205::{
	slh_dsa_sha2_256s,
	traits::{KeyGen, SerDes, Signer as SlhSigner},
};
use frame_benchmarking::{account as benchmark_account, v2::*};
use frame_support::{
	instances::Instance1,
	traits::{Currency, Get, IsType},
};
use frame_system::RawOrigin;
use libcrux_ml_dsa::ml_dsa_87;
use p256::ecdsa::{signature::Signer, Signature as DeviceSignature, SigningKey};
use pallet_balances::Call as BalancesCall;
use pallet_multisig::{
	BalanceOf as MultisigBalance, Call as MultisigCall, Config as MultisigConfig, Multisig,
	Multisigs, Pallet as NativeMultisig,
};
use pallet_proxy::{Call as ProxyCall, Config as ProxyConfig};
use pallet_utility::{Call as UtilityCall, Config as UtilityConfig};
use rand_chacha::{rand_core::SeedableRng, ChaCha20Rng};
use sp_core::{
	crypto::KeyTypeId,
	ecdsa,
	hashing::{blake2_256, keccak_256},
	sr25519,
};
use sp_runtime::{
	traits::{Hash, Zero},
	AccountId32, MultiSigner,
};

const BENCH_KEY_TYPE: KeyTypeId = KeyTypeId(*b"asec");
const MAX_CALL_BYTES: u32 = 5_242_880;

#[path = "../../../primitives/src/account_security/test_vectors.rs"]
mod pq_vectors;

#[benchmarks(
	where
		T: Config<AccountId = AccountId32, Signature = ApprovalSignature>
			+ pallet_balances::Config<Instance1, Balance = u128>
			+ ProxyConfig<RuntimeCall: IsType<RuntimeCallOf<T>>>
			+ MultisigConfig<RuntimeCall: IsType<RuntimeCallOf<T>>>
			+ UtilityConfig<RuntimeCall: IsType<RuntimeCallOf<T>>>,
		RuntimeCallOf<T>: From<frame_system::Call<T>>
			+ From<BalancesCall<T, Instance1>> + From<UtilityCall<T>> + From<ProxyCall<T>>
			+ From<MultisigCall<T>>
			+ IsSubType<ProxyCall<T>> + IsSubType<MultisigCall<T>> + IsSubType<UtilityCall<T>>,
)]
mod benchmarks {
	use super::*;

	#[benchmark]
	fn register_account_group() {
		let account = benchmark_account::<AccountId32>("group-default", 0, 0);
		T::CallFilter::prepare_benchmark_account(&account, &account);

		#[block]
		{
			<Pallet<T> as AccountSecurityProvider<T::AccountId>>::register_account_group(&account)
				.unwrap();
		}

		assert_eq!(ManagedWalletOwnerByAccount::<T>::get(&account), Some(account));
	}

	#[benchmark(pov_mode = Measured)]
	fn update_wallets(n: Linear<1, { T::MaxLinkedAccounts::get().saturating_sub(1) }>) {
		let owner = benchmark_account::<AccountId32>("wallet-owner", 0, 0);
		let policy = full_policy::<T>(0);
		T::SecurityCurrency::make_free_balance_be(&owner, u128::MAX / 2);
		Pallet::<T>::store_policy(&owner, policy).unwrap();
		ManagedWalletOwnerByAccount::<T>::insert(&owner, &owner);
		pending_policy::<T>(&owner, full_policy::<T>(T::MaxSigners::get() + 1));
		let previous: Vec<_> = (0..n)
			.map(|i| benchmark_account::<AccountId32>("old-fee-wallet", i, 0))
			.collect();
		for wallet in &previous {
			ManagedWalletOwnerByAccount::<T>::insert(wallet, &owner);
		}
		let current: Vec<_> = (0..n)
			.map(|i| (benchmark_account::<AccountId32>("new-fee-wallet", i, 0), owner.clone()))
			.collect();

		for (index, (wallet, _)) in current.iter().enumerate() {
			T::CallFilter::prepare_benchmark_fee_account(wallet, index as u32);
		}

		#[block]
		{
			let members: BoundedBTreeSet<_, T::MaxLinkedAccounts> = previous
				.iter()
				.cloned()
				.chain(once(owner.clone()))
				.collect::<alloc::collections::BTreeSet<_>>()
				.try_into()
				.unwrap();
			AccountsByDefaultAccount::<T>::insert(&owner, members);
			Pallet::<T>::remove_group_accounts(&owner, &previous).unwrap();
			Pallet::<T>::extend_group(
				&owner,
				&current.iter().map(|(wallet, _)| wallet.clone()).collect::<Vec<_>>(),
				false,
			)
			.unwrap();
		}
		for wallet in previous {
			assert!(!ManagedWalletOwnerByAccount::<T>::contains_key(wallet));
		}
		for (wallet, _) in current {
			assert_eq!(ManagedWalletOwnerByAccount::<T>::get(wallet), Some(owner.clone()));
		}
	}

	#[benchmark]
	fn register() {
		let account = benchmark_account::<AccountId32>("security-main", 0, 0);
		T::CallFilter::prepare_benchmark_account(&account, &account);
		T::SecurityCurrency::make_free_balance_be(&account, u128::MAX / 2);
		let policy = full_policy::<T>(0);
		let linked_accounts = consented_linked_accounts::<T>(&account);
		let mut call: RuntimeCallOf<T> = Call::<T>::register {
			account: account.clone(),
			signers: policy.signers.clone(),
			quorum: policy.quorum,
			recovery_account: policy.recovery_account.clone(),
			recovery_delay: policy.recovery_delay,
			linked_accounts,
			authorization: authorization::<T>(&account),
			approvals: Default::default(),
		}
		.into();
		let proofs = sign_approvals::<T>(&call, ProofKind::Sr25519, 0, T::MaxApprovals::get());
		set_approvals::<T>(&mut call, proofs);

		#[block]
		{
			call.dispatch(RawOrigin::Signed(account.clone()).into()).unwrap();
		}
		assert_eq!(Registrations::<T>::get(&account).unwrap().policy, policy);
		assert_eq!(NextNonce::<T>::get(account), 2);
	}

	#[benchmark]
	fn link_accounts() {
		let account = benchmark_account::<AccountId32>("security-main", 0, 0);
		T::CallFilter::prepare_benchmark_account(&account, &account);
		T::SecurityCurrency::make_free_balance_be(&account, u128::MAX / 2);
		Pallet::<T>::store_policy(&account, full_policy::<T>(0)).unwrap();
		let linked_accounts = consented_linked_accounts::<T>(&account);
		let mut call: RuntimeCallOf<T> = Call::<T>::link_accounts {
			account: account.clone(),
			linked_accounts: linked_accounts.clone(),
			authorization: authorization::<T>(&account),
			approvals: Default::default(),
		}
		.into();
		let proofs = sign_approvals::<T>(&call, ProofKind::Sr25519, 0, T::MaxApprovals::get());
		set_approvals::<T>(&mut call, proofs);

		#[block]
		{
			call.dispatch(RawOrigin::Signed(account.clone()).into()).unwrap();
		}
		for wallet in linked_accounts {
			assert_eq!(ManagedWalletOwnerByAccount::<T>::get(wallet), Some(account.clone()));
		}
		assert_eq!(NextNonce::<T>::get(account), 2);
	}

	#[benchmark]
	fn update_policy() {
		let account = benchmark_account::<AccountId32>("security-main", 0, 0);
		T::CallFilter::prepare_benchmark_account(&account, &account);
		T::SecurityCurrency::make_free_balance_be(&account, u128::MAX / 2);
		let previous = full_policy::<T>(0);
		Pallet::<T>::store_policy(&account, previous.clone()).unwrap();
		pending_policy::<T>(&account, full_policy::<T>(2 * (T::MaxSigners::get() + 1)));
		let policy = full_policy::<T>(T::MaxSigners::get() + 1);
		// Omit the backup proof so the current quorum must authorize replacement.
		let mut call: RuntimeCallOf<T> = Call::<T>::update_policy {
			account: account.clone(),
			signers: policy.signers.clone(),
			quorum: policy.quorum,
			recovery_account: policy.recovery_account.clone(),
			recovery_delay: policy.recovery_delay,
			authorization: authorization::<T>(&account),
			approvals: Default::default(),
		}
		.into();
		let proofs = quorum_approvals::<T>(&call);
		set_approvals::<T>(&mut call, proofs);

		#[block]
		{
			call.dispatch(RawOrigin::Signed(account.clone()).into()).unwrap();
		}
		assert_eq!(Registrations::<T>::get(&account).unwrap().policy, policy);
		assert_eq!(NextNonce::<T>::get(account), 1);
	}

	#[benchmark]
	fn execute(b: Linear<0, MAX_CALL_BYTES>) {
		let account = benchmark_account::<AccountId32>("security-main", 0, 0);
		T::CallFilter::prepare_benchmark_account(&account, &account);
		T::SecurityCurrency::make_free_balance_be(&account, u128::MAX / 2);
		Pallet::<T>::store_policy(&account, full_policy::<T>(0)).unwrap();
		// Exercise quorum authorization, then encode a full-size child. Child execution is
		// retained in this overhead measurement rather than subtracting another weight.
		let child: RuntimeCallOf<T> = UtilityCall::<T>::batch_all {
			calls: vec![
				RuntimeCallOf::<T>::from(ProxyCall::<T>::remove_proxies {}).into(),
				RuntimeCallOf::<T>::from(BalancesCall::<T, Instance1>::burn {
					value: 0,
					keep_alive: true,
				})
				.into(),
				RuntimeCallOf::<T>::from(frame_system::Call::<T>::remark {
					remark: vec![0xff; b as usize],
				})
				.into(),
			],
		}
		.into();
		let mut call = execution_call::<T>(&account, child);
		let proofs = sign_approvals::<T>(&call, ProofKind::Sr25519, 0, T::MaxApprovals::get());
		set_approvals::<T>(&mut call, proofs);

		#[block]
		{
			call.dispatch(RawOrigin::Signed(account.clone()).into()).unwrap();
		}
		assert_eq!(NextNonce::<T>::get(account), 1);
	}

	#[benchmark]
	fn schedule_policy_update() {
		let account = benchmark_account::<AccountId32>("security-main", 0, 0);
		T::CallFilter::prepare_benchmark_account(&account, &account);
		T::SecurityCurrency::make_free_balance_be(&account, u128::MAX / 2);
		let mut previous = full_policy::<T>(0);
		previous.recovery_delay = 10;
		Pallet::<T>::store_policy(&account, previous.clone()).unwrap();
		let mut policy = full_policy::<T>(T::MaxSigners::get() + 1);
		policy.recovery_delay = 20;
		let mut call: RuntimeCallOf<T> = Call::<T>::update_policy {
			account: account.clone(),
			signers: policy.signers.clone(),
			quorum: policy.quorum,
			recovery_account: policy.recovery_account.clone(),
			recovery_delay: policy.recovery_delay,
			authorization: authorization::<T>(&account),
			approvals: Default::default(),
		}
		.into();
		let proofs = quorum_approvals::<T>(&call);
		set_approvals::<T>(&mut call, proofs);

		#[block]
		{
			call.dispatch(RawOrigin::Signed(account.clone()).into()).unwrap();
		}
		assert!(PendingPolicyUpdates::<T>::contains_key(&account));
		assert_eq!(Registrations::<T>::get(&account).unwrap().policy, previous);
		assert_eq!(PendingPolicyUpdates::<T>::get(&account).unwrap().policy, policy);
	}

	#[benchmark]
	fn complete_policy_update() {
		let account = benchmark_account::<AccountId32>("security-main", 0, 0);
		T::CallFilter::prepare_benchmark_account(&account, &account);
		T::SecurityCurrency::make_free_balance_be(&account, u128::MAX / 2);
		Pallet::<T>::store_policy(&account, full_policy::<T>(0)).unwrap();
		let policy = full_policy::<T>(T::MaxSigners::get() + 1);
		pending_policy::<T>(&account, policy.clone());

		#[extrinsic_call]
		_(RawOrigin::Signed(account.clone()), account.clone(), 0);
		assert_eq!(Registrations::<T>::get(&account).unwrap().policy, policy);
		assert!(!PendingPolicyUpdates::<T>::contains_key(account));
	}

	#[benchmark]
	fn cancel_policy_update() {
		let account = benchmark_account::<AccountId32>("security-main", 0, 0);
		T::CallFilter::prepare_benchmark_account(&account, &account);
		T::SecurityCurrency::make_free_balance_be(&account, u128::MAX / 2);
		let policy = full_policy::<T>(0);
		Pallet::<T>::store_policy(&account, policy.clone()).unwrap();
		pending_policy::<T>(&account, full_policy::<T>(T::MaxSigners::get() + 1));
		let mut call: RuntimeCallOf<T> = Call::<T>::cancel_policy_update {
			account: account.clone(),
			update_nonce: 0,
			authorization: authorization::<T>(&account),
			approvals: Default::default(),
		}
		.into();
		let proofs = quorum_approvals::<T>(&call);
		set_approvals::<T>(&mut call, proofs);

		#[block]
		{
			call.dispatch(RawOrigin::Signed(account.clone()).into()).unwrap();
		}
		assert_eq!(Registrations::<T>::get(&account).unwrap().policy, policy);
		assert!(!PendingPolicyUpdates::<T>::contains_key(account));
	}

	#[benchmark]
	fn verify_ed25519(a: Linear<1, { T::MaxApprovals::get() }>) {
		let (call, approvals) = proof_fixture::<T>(ProofKind::Ed25519, a);

		#[block]
		{
			assert_eq!(Pallet::<T>::verify_approvals(&call, &approvals).unwrap().len(), a as usize);
		}
	}

	#[benchmark]
	fn verify_sr25519(a: Linear<1, { T::MaxApprovals::get() }>) {
		let (call, approvals) = proof_fixture::<T>(ProofKind::Sr25519, a);

		#[block]
		{
			assert_eq!(Pallet::<T>::verify_approvals(&call, &approvals).unwrap().len(), a as usize);
		}
	}

	#[benchmark]
	fn verify_ecdsa(a: Linear<1, { T::MaxApprovals::get() }>) {
		let (call, approvals) = proof_fixture::<T>(ProofKind::Ecdsa, a);

		#[block]
		{
			assert_eq!(Pallet::<T>::verify_approvals(&call, &approvals).unwrap().len(), a as usize);
		}
	}

	#[benchmark]
	fn verify_eth(a: Linear<1, { T::MaxApprovals::get() }>) {
		let (call, approvals) = proof_fixture::<T>(ProofKind::Eth, a);

		#[block]
		{
			assert_eq!(Pallet::<T>::verify_approvals(&call, &approvals).unwrap().len(), a as usize);
		}
	}

	#[benchmark]
	fn verify_p256(a: Linear<1, { T::MaxApprovals::get() }>) {
		let (call, approvals) = proof_fixture::<T>(ProofKind::P256, a);

		#[block]
		{
			assert_eq!(Pallet::<T>::verify_approvals(&call, &approvals).unwrap().len(), a as usize);
		}
	}

	#[benchmark]
	fn verify_composite(a: Linear<1, { T::MaxApprovals::get() }>) {
		let (call, approvals) = proof_fixture::<T>(ProofKind::Composite, a);

		#[block]
		{
			assert_eq!(Pallet::<T>::verify_approvals(&call, &approvals).unwrap().len(), a as usize);
		}
	}

	#[benchmark]
	fn verify_ml_dsa87(a: Linear<1, { T::MaxApprovals::get() * composite::MAX_KEYS }>) {
		let public = hex::decode(pq_vectors::ML_PUBLIC_HEX.trim()).unwrap();
		let signature = hex::decode(pq_vectors::ML_SIGNATURE_HEX.trim()).unwrap();
		let message = hex::decode(pq_vectors::MESSAGE_HEX.trim()).unwrap();
		#[block]
		{
			for _ in 0..a {
				assert!(verify_ml_dsa87_signature(
					black_box(&public),
					black_box(&signature),
					black_box(&message)
				));
			}
		}
	}

	#[benchmark]
	fn verify_slh_dsa_sha2_256s(a: Linear<1, { T::MaxApprovals::get() * composite::MAX_KEYS }>) {
		let public = hex::decode(pq_vectors::SLH_PUBLIC_HEX.trim()).unwrap();
		let signature = hex::decode(pq_vectors::SLH_SIGNATURE_HEX.trim()).unwrap();
		let message = hex::decode(pq_vectors::MESSAGE_HEX.trim()).unwrap();
		// Recount WOTS steps if this independent fixture changes.
		assert_eq!(
			sp_core::hashing::sha2_256(&signature),
			[
				0xca, 0xa5, 0x85, 0xcc, 0x36, 0xab, 0x79, 0x42, 0xb7, 0x69, 0x6b, 0xde, 0x98, 0x72,
				0x70, 0x6f, 0xf1, 0x11, 0x3c, 0x11, 0xe3, 0x1d, 0x0e, 0x67, 0x78, 0x5f, 0x7d, 0x22,
				0x05, 0x68, 0x70, 0x3a
			]
		);
		#[block]
		{
			// This fixture performs 4,035 WOTS chain steps; the profile's maximum is 7,920.
			// Two real verifications bound that work plus the fixed FORS and tree work.
			for _ in 0..2 * a {
				assert!(verify_slh_dsa_signature(
					black_box(&public),
					black_box(&signature),
					black_box(&message)
				));
			}
		}
	}

	#[benchmark(extra)]
	fn verify_hybrid(a: Linear<1, { T::MaxApprovals::get() }>) {
		let (call, approvals) = proof_fixture::<T>(ProofKind::Hybrid, a);
		let encoded = approvals.encode();
		#[block]
		{
			let approvals =
				BoundedVec::<Approval<T>, T::MaxApprovals>::decode(&mut encoded.as_slice())
					.unwrap();
			assert_eq!(Pallet::<T>::verify_approvals(&call, &approvals).unwrap().len(), a as usize);
		}
	}

	#[benchmark(extra)]
	fn verify_invalid_hybrid(a: Linear<1, { T::MaxApprovals::get() }>) {
		let (call, mut approvals) = proof_fixture::<T>(ProofKind::Hybrid, a);
		let ApprovalSignature::Composite(proof) = &mut approvals.last_mut().unwrap().signature
		else {
			unreachable!()
		};
		let composite::KeySignature::SlhDsaSha2256s(signature) = &mut proof.signatures[2] else {
			unreachable!()
		};
		signature[0] ^= 1;
		let encoded = approvals.encode();
		#[block]
		{
			let approvals =
				BoundedVec::<Approval<T>, T::MaxApprovals>::decode(&mut encoded.as_slice())
					.unwrap();
			assert!(matches!(
				Pallet::<T>::verify_approvals(&call, &approvals),
				Err(Error::<T>::InvalidSignature)
			));
		}
	}

	#[benchmark]
	fn authorization_leaf() {
		let account = benchmark_account::<AccountId32>("security-main", 0, 0);
		let call = frame_system::Call::<T>::remark { remark: vec![] }.into();

		#[block]
		{
			Pallet::<T>::ensure_authorized(&account, black_box(&call)).unwrap();
		}
	}

	#[benchmark]
	fn authorization_protection() {
		let account = benchmark_account::<AccountId32>("security-member", 0, 0);
		let group = benchmark_account::<AccountId32>("security-group", 0, 0);
		T::CallFilter::prepare_benchmark_account(&account, &group);
		T::SecurityCurrency::make_free_balance_be(&group, u128::MAX / 2);
		Pallet::<T>::store_policy(&group, full_policy::<T>(0)).unwrap();
		let context = AuthorizationContext::<T> {
			account: account.clone(),
			authorized_group: Some(group),
			executes: true,
		};

		#[block]
		{
			assert!(Pallet::<T>::approval_status(&account, &context) == ApprovalStatus::Approved);
		}
	}

	#[benchmark]
	fn authorization_multisig(
		s: Linear<1, { T::MaxSignatories::get() - 1 }>,
		b: Linear<0, MAX_CALL_BYTES>,
	) {
		let account = benchmark_account::<AccountId32>("security-main", 0, 0);
		let others = (0..s)
			.map(|index| benchmark_account::<AccountId32>("security-signatory", index, 0))
			.collect::<Vec<_>>();
		let threshold = (s + 1) as u16;
		let mut signatories = others.clone();
		signatories.push(account.clone());
		signatories.sort();
		let multisig = NativeMultisig::<T>::multi_account_id(&signatories, threshold);
		let group = benchmark_account::<AccountId32>("security-group", 0, 0);
		T::CallFilter::prepare_benchmark_account(&multisig, &group);
		T::SecurityCurrency::make_free_balance_be(&group, u128::MAX / 2);
		Pallet::<T>::store_policy(&group, full_policy::<T>(0)).unwrap();

		let child: RuntimeCallOf<T> =
			frame_system::Call::<T>::remark_with_event { remark: vec![0xff; b as usize] }.into();
		let call_hash = child.using_encoded(blake2_256);
		let when = NativeMultisig::<T>::timepoint();
		let mut approvals = others.clone();
		approvals.sort();
		let pending = Multisig::<_, MultisigBalance<T>, _, T::MaxSignatories> {
			when,
			deposit: Zero::zero(),
			depositor: approvals[0].clone(),
			approvals: approvals.try_into().unwrap(),
		};
		Multisigs::<T>::insert(&multisig, call_hash, pending);
		let max_weight = child.get_dispatch_info().call_weight;
		let call = MultisigCall::<T>::as_multi {
			threshold,
			other_signatories: others,
			maybe_timepoint: Some(when),
			call: Box::new(child.into()),
			max_weight,
		}
		.into();
		let events_before = System::<T>::events().len();
		let context =
			AuthorizationContext::<T> { account, authorized_group: Some(group), executes: true };

		#[block]
		{
			T::CallFilter::ensure_allowed(
				&context.account,
				black_box(&call),
				context.authorized_group.as_ref(),
			)
			.unwrap();
		}
		assert_eq!(Multisigs::<T>::get(multisig, call_hash).unwrap().approvals.len(), s as usize);
		assert_eq!(System::<T>::events().len(), events_before);
	}

	#[benchmark]
	fn authorization_multisig_derivation(s: Linear<1, { T::MaxSignatories::get() - 1 }>) {
		let account = benchmark_account::<AccountId32>("security-main", 0, 0);
		let others = (0..s)
			.map(|index| benchmark_account::<AccountId32>("security-signatory", index, 0))
			.collect::<Vec<_>>();
		let child: RuntimeCallOf<T> =
			frame_system::Call::<T>::remark_with_event { remark: vec![] }.into();
		let call = MultisigCall::<T>::as_multi_threshold_1 {
			other_signatories: others,
			call: Box::new(child.into()),
		}
		.into();
		let context = AuthorizationContext::<T> { account, authorized_group: None, executes: true };

		#[block]
		{
			T::CallFilter::ensure_allowed(
				&context.account,
				black_box(&call),
				context.authorized_group.as_ref(),
			)
			.unwrap();
		}
		assert!(System::<T>::events().is_empty());
	}

	#[benchmark]
	fn authorization_batch() {
		let account = benchmark_account::<AccountId32>("security-main", 0, 0);
		let calls =
			vec![
				RuntimeCallOf::<T>::from(frame_system::Call::<T>::remark { remark: vec![] }).into()
			];
		let call = UtilityCall::<T>::batch_all { calls }.into();
		let context = AuthorizationContext::<T> { account, authorized_group: None, executes: true };

		#[block]
		{
			T::CallFilter::ensure_allowed(
				&context.account,
				black_box(&call),
				context.authorized_group.as_ref(),
			)
			.unwrap();
		}
	}

	#[benchmark]
	fn authorization_derivative() {
		let account = benchmark_account::<AccountId32>("security-main", 0, 0);
		let child: RuntimeCallOf<T> = frame_system::Call::<T>::remark { remark: vec![] }.into();
		let call =
			UtilityCall::<T>::as_derivative { index: 0, call: Box::new(child.into()) }.into();
		let context = AuthorizationContext::<T> { account, authorized_group: None, executes: true };

		#[block]
		{
			T::CallFilter::ensure_allowed(
				&context.account,
				black_box(&call),
				context.authorized_group.as_ref(),
			)
			.unwrap();
		}
	}

	#[benchmark]
	fn on_operational_registration() {
		let default_account = benchmark_account::<AccountId32>("security-default", 0, 0);
		T::CallFilter::prepare_benchmark_account(&default_account, &default_account);
		let participants = (0..3)
			.map(|index| benchmark_account::<AccountId32>("security-link", index, 0))
			.collect::<Vec<_>>();
		let policy = full_policy::<T>(0);
		for (index, participant) in participants.iter().enumerate() {
			T::CallFilter::prepare_benchmark_account(participant, participant);
			T::SecurityCurrency::make_free_balance_be(participant, u128::MAX / 2);
			Pallet::<T>::store_policy(participant, policy.clone()).unwrap();
			let pending = full_policy::<T>((index as u32 + 1) * (T::MaxSigners::get() + 1));
			pending_policy::<T>(participant, pending);
		}
		T::SecurityCurrency::make_free_balance_be(&default_account, u128::MAX / 2);

		#[block]
		{
			<Pallet<T> as OperationalRegistrationHook<T::AccountId>>::on_operational_registration(
				&default_account,
				&participants,
			)
			.unwrap();
		}
		assert_eq!(Registrations::<T>::get(&default_account).unwrap().policy, policy);
		for participant in participants {
			assert!(!Registrations::<T>::contains_key(&participant));
			assert_eq!(NextNonce::<T>::get(participant), 1);
		}
	}

	#[benchmark]
	fn on_operational_registration_existing() {
		let default_account = benchmark_account::<AccountId32>("security-default", 0, 0);
		let participants = (0..3)
			.map(|index| benchmark_account::<AccountId32>("security-link", index, 0))
			.collect::<Vec<_>>();
		let policy = full_policy::<T>(0);
		for (index, participant) in participants.iter().chain(once(&default_account)).enumerate() {
			T::CallFilter::prepare_benchmark_account(participant, participant);
			T::SecurityCurrency::make_free_balance_be(participant, u128::MAX / 2);
			Pallet::<T>::store_policy(participant, policy.clone()).unwrap();
			let pending = full_policy::<T>((index as u32 + 1) * (T::MaxSigners::get() + 1));
			pending_policy::<T>(participant, pending);
		}

		#[block]
		{
			<Pallet<T> as OperationalRegistrationHook<T::AccountId>>::on_operational_registration(
				&default_account,
				&participants,
			)
			.unwrap();
		}
		assert_eq!(Registrations::<T>::get(&default_account).unwrap().policy, policy);
		for participant in participants {
			assert!(!Registrations::<T>::contains_key(&participant));
			assert_eq!(NextNonce::<T>::get(participant), 1);
		}
	}
}

#[derive(Clone, Copy)]
enum ProofKind {
	Ed25519,
	Sr25519,
	Ecdsa,
	Eth,
	P256,
	Composite,
	Hybrid,
}

fn authorization<T: Config>(account: &T::AccountId) -> Authorization<T> {
	// FRAME starts measurement at block one even when setup began without genesis state.
	if System::<T>::block_number().is_zero() {
		System::<T>::set_block_number(1u32.into());
	}
	if !frame_system::BlockHash::<T>::contains_key(BlockNumberFor::<T>::zero()) {
		frame_system::BlockHash::<T>::insert(
			BlockNumberFor::<T>::zero(),
			T::Hashing::hash(b"account-security-benchmark-genesis"),
		);
	}

	let group = Pallet::<T>::default_account(account);
	let policy = Registrations::<T>::get(&group).map(|registration| registration.policy);
	Authorization {
		nonce: NextNonce::<T>::get(&group),
		group,
		expires_at: System::<T>::block_number(),
		policy_hash: policy.using_encoded(blake2_256),
	}
}

fn consented_linked_accounts<T: Config<AccountId = AccountId32>>(
	owner: &AccountId32,
) -> BoundedVec<AccountId32, T::MaxLinkedAccounts> {
	let first = T::MaxSigners::get() + 1;
	let count = T::MaxLinkedAccounts::get()
		.saturating_sub(1)
		.min(T::MaxApprovals::get() - first);
	let wallets: Vec<_> = (first..first + count)
		.map(|index| {
			let wallet = AccountId32::from(native_key(index).0);
			T::CallFilter::prepare_benchmark_fee_account(&wallet, index);
			wallet
		})
		.collect();
	// Index changes have their own composed benchmark. Keep these wallets already accepted
	// so management measures consent/proof handling without charging that work twice.
	for wallet in &wallets {
		ManagedWalletOwnerByAccount::<T>::insert(wallet, owner);
	}
	ManagedWalletOwnerByAccount::<T>::insert(owner, owner);
	let members: BoundedBTreeSet<_, T::MaxLinkedAccounts> = wallets
		.iter()
		.cloned()
		.chain(once(owner.clone()))
		.collect::<alloc::collections::BTreeSet<_>>()
		.try_into()
		.unwrap();
	AccountsByDefaultAccount::<T>::insert(owner, members);
	NextNonce::<T>::insert(owner, 1);
	wallets.try_into().unwrap()
}

fn full_policy<T: Config<AccountId = AccountId32>>(offset: u32) -> Policy<T> {
	let count = T::MaxSigners::get();
	let mut accounts = (offset..offset + count + 1)
		.map(|index| {
			let public = native_key(index);
			let account = AccountId32::from(public.0);
			let group = benchmark_account::<AccountId32>("security-signer-group", index, 0);
			T::CallFilter::prepare_benchmark_account(&account, &group);
			account
		})
		.collect::<Vec<_>>();
	let recovery_account = accounts.pop().unwrap();
	accounts.sort();
	Policy {
		signers: accounts
			.into_iter()
			.map(ApprovalSigner::from)
			.collect::<Vec<_>>()
			.try_into()
			.unwrap(),
		quorum: count as u16,
		recovery_account: recovery_account.into(),
		recovery_delay: 0,
	}
}

fn native_key(index: u32) -> sr25519::Public {
	sp_io::crypto::sr25519_generate(
		BENCH_KEY_TYPE,
		Some(format!("//account-security//{index}").into_bytes()),
	)
}

fn pending_policy<T: Config>(account: &T::AccountId, policy: Policy<T>) {
	let deposit = Pallet::<T>::storage_deposit(policy.signers.len() + 1);
	T::SecurityCurrency::reserve(account, deposit).unwrap();
	Pallet::<T>::retain_policy_accounts(&policy);
	let previous_policy_hash =
		Some(Registrations::<T>::get(account).unwrap().policy).using_encoded(blake2_256);
	PendingPolicyUpdates::<T>::insert(
		account,
		PendingPolicyUpdate {
			policy,
			nonce: 0,
			previous_policy_hash,
			execute_after_tick: T::CurrentTick::get(),
			deposit,
		},
	);
}

fn execution_call<T: Config>(account: &T::AccountId, call: RuntimeCallOf<T>) -> RuntimeCallOf<T> {
	Call::<T>::execute {
		account: account.clone(),
		call: Box::new(call),
		authorization: authorization::<T>(account),
		approvals: Default::default(),
	}
	.into()
}

fn set_approvals<T: Config>(
	call: &mut RuntimeCallOf<T>,
	approvals: BoundedVec<Approval<T>, T::MaxApprovals>,
) {
	let mut security = <RuntimeCallOf<T> as IsSubType<Call<T>>>::is_sub_type(call).unwrap().clone();
	match &mut security {
		Call::register { approvals: stored, .. } |
		Call::link_accounts { approvals: stored, .. } |
		Call::update_policy { approvals: stored, .. } |
		Call::cancel_policy_update { approvals: stored, .. } |
		Call::execute { approvals: stored, .. } => *stored = approvals,
		_ => unreachable!(),
	}
	*call = security.into();
}

fn proof_fixture<T>(
	kind: ProofKind,
	count: u32,
) -> (RuntimeCallOf<T>, BoundedVec<Approval<T>, T::MaxApprovals>)
where
	T: Config<AccountId = AccountId32, Signature = ApprovalSignature>,
	RuntimeCallOf<T>: From<frame_system::Call<T>>,
{
	let account = benchmark_account::<AccountId32>("security-main", 0, 0);
	let child = frame_system::Call::<T>::remark { remark: vec![0xff; 256] }.into();
	let call = execution_call::<T>(&account, child);
	let approvals = sign_approvals::<T>(&call, kind, 0, count);
	(call, approvals)
}

/// Fill the proof bound without the old backup, so quorum scanning cannot short-circuit.
fn quorum_approvals<T>(call: &RuntimeCallOf<T>) -> BoundedVec<Approval<T>, T::MaxApprovals>
where
	T: Config<AccountId = AccountId32, Signature = ApprovalSignature>,
{
	let count = T::MaxSigners::get();
	let mut proofs = sign_approvals::<T>(call, ProofKind::Sr25519, 0, count);
	for proof in
		sign_approvals::<T>(call, ProofKind::Sr25519, count + 1, T::MaxApprovals::get() - count)
	{
		proofs.try_push(proof).unwrap();
	}
	proofs
}

fn sign_approvals<T>(
	call: &RuntimeCallOf<T>,
	kind: ProofKind,
	offset: u32,
	count: u32,
) -> BoundedVec<Approval<T>, T::MaxApprovals>
where
	T: Config<AccountId = AccountId32, Signature = ApprovalSignature>,
{
	let plain_payload = Pallet::<T>::approval_payload(call, false).unwrap();
	let metadata_payload = Pallet::<T>::approval_payload(call, true)
		.expect("AccountSecurity benchmarks require the metadata-hash runtime feature");
	(offset..offset + count)
		.map(|index| {
			let with_metadata_hash = index % 2 == 1;
			let payload = if with_metadata_hash { &metadata_payload } else { &plain_payload };
			let seed = Some(format!("//account-security//{index}").into_bytes());
			let (signer, signature) = match kind {
				ProofKind::Ed25519 => {
					let public = sp_io::crypto::ed25519_generate(BENCH_KEY_TYPE, seed);
					let signature =
						sp_io::crypto::ed25519_sign(BENCH_KEY_TYPE, &public, payload).unwrap();
					(
						MultiSigner::Ed25519(public).into_account(),
						ApprovalSignature::Ed25519(signature),
					)
				},
				ProofKind::Sr25519 => {
					let public = native_key(index);
					let signature =
						sp_io::crypto::sr25519_sign(BENCH_KEY_TYPE, &public, payload).unwrap();
					(
						MultiSigner::Sr25519(public).into_account(),
						ApprovalSignature::Sr25519(signature),
					)
				},
				ProofKind::Ecdsa => {
					let public = sp_io::crypto::ecdsa_generate(BENCH_KEY_TYPE, seed);
					let signature =
						sp_io::crypto::ecdsa_sign(BENCH_KEY_TYPE, &public, payload).unwrap();
					(MultiSigner::Ecdsa(public).into_account(), ApprovalSignature::Ecdsa(signature))
				},
				ProofKind::Eth => {
					let public = sp_io::crypto::ecdsa_generate(BENCH_KEY_TYPE, seed);
					let signature = sp_io::crypto::ecdsa_sign_prehashed(
						BENCH_KEY_TYPE,
						&public,
						&keccak_256(payload),
					)
					.unwrap();
					(
						MultiSigner::Eth(ecdsa::KeccakPublic::from_raw(public.0)).into_account(),
						ApprovalSignature::Eth(ecdsa::KeccakSignature::from_raw(signature.0)),
					)
				},
				ProofKind::P256 => p256_proof(payload, index),
				ProofKind::Hybrid => hybrid_proof(payload, index),
				ProofKind::Composite => {
					let keys: Vec<_> = (0..composite::MAX_KEYS)
						.map(|component| p256_key(index * composite::MAX_KEYS + component))
						.collect();
					let public = composite::Public::try_from(
						keys.iter()
							.map(|(_, public)| composite::PublicKey::P256(*public))
							.collect::<Vec<_>>(),
					)
					.unwrap();
					let signer = public.signer_id().unwrap();
					let payload = composite::signing_payload(&signer, payload);
					let mut signatures = vec![];
					for (key, public) in keys {
						let signature = p256_signature(&payload, &key, &public);
						signatures.push(composite::KeySignature::P256(signature));
					}
					let signature =
						composite::Signature { public, signatures: signatures.try_into().unwrap() };
					(signer, ApprovalSignature::Composite(signature))
				},
			};
			Approval { signer, signature, with_metadata_hash }
		})
		.collect::<Vec<_>>()
		.try_into()
		.unwrap()
}

fn p256_proof(payload: &[u8], index: u32) -> (AccountId32, ApprovalSignature) {
	let (key, public) = p256_key(index);
	let signature = p256_signature(payload, &key, &public);
	(public.signer_id(), ApprovalSignature::P256(signature))
}

fn hybrid_proof(approval_payload: &[u8], index: u32) -> (AccountId32, ApprovalSignature) {
	let (device, device_public) = p256_key(index);
	let seed = (b"account-security-pq", index).using_encoded(blake2_256);
	let ml = ml_dsa_87::portable::generate_key_pair(seed);
	let (slh_public, slh_secret) =
		slh_dsa_sha2_256s::KG::keygen_from_seed(&seed, &blake2_256(&seed), &[42; 32]);
	let public = composite::Public::try_from(vec![
		composite::PublicKey::P256(device_public),
		composite::PublicKey::MlDsa87(ml.verification_key.as_slice().to_vec().try_into().unwrap()),
		composite::PublicKey::SlhDsaSha2256s(slh_public.into_bytes().to_vec().try_into().unwrap()),
	])
	.unwrap();
	let signer = public.signer_id().unwrap();
	let payload = composite::signing_payload(&signer, approval_payload);
	let ml_signature = ml_dsa_87::portable::sign(&ml.signing_key, &payload, b"", seed).unwrap();
	let slh_signature = slh_secret
		.try_sign_with_rng(&mut ChaCha20Rng::from_seed(seed), &payload, b"", true)
		.unwrap();
	let signatures = vec![
		composite::KeySignature::P256(p256_signature(&payload, &device, &device_public)),
		composite::KeySignature::MlDsa87(ml_signature.as_slice().to_vec().try_into().unwrap()),
		composite::KeySignature::SlhDsaSha2256s(slh_signature.to_vec().try_into().unwrap()),
	]
	.try_into()
	.unwrap();
	(signer, ApprovalSignature::Composite(composite::Signature { public, signatures }))
}

fn p256_key(index: u32) -> (SigningKey, P256Public) {
	let seed = (b"account-security-p256", index).using_encoded(blake2_256);
	let key = SigningKey::from_bytes((&seed).into()).unwrap();
	let public =
		P256Public::from_sec1_bytes(key.verifying_key().to_encoded_point(true).as_bytes()).unwrap();
	(key, public)
}

fn p256_signature(payload: &[u8], key: &SigningKey, public: &P256Public) -> P256Signature {
	let signature: DeviceSignature = key.sign(payload);
	P256Signature::from_device_signature(payload, &signature.to_bytes().into(), public).unwrap()
}

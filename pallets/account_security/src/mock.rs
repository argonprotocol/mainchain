use crate::{self as pallet_account_security, *};
use argon_primitives::{account_security::composite, Signature};
use frame_metadata_hash_extension::CheckMetadataHash;
use frame_support::{derive_impl, traits::InstanceFilter};
use sp_core::{hashing::blake2_256, sr25519, Pair};
use sp_runtime::{
	generic,
	traits::{ConstU128, IdentityLookup},
	AccountId32, MultiSigner,
};

pub type AccountId = AccountId32;
type SignedExtra =
	(frame_system::CheckNonce<Test>, CheckAccountSecurity<Test>, CheckMetadataHash<Test>);
pub type UncheckedExtrinsic =
	generic::UncheckedExtrinsic<AccountId, RuntimeCall, Signature, SignedExtra>;
type Block = generic::Block<generic::Header<u64, BlakeTwo256>, UncheckedExtrinsic>;
pub type Executive = frame_executive::Executive<
	Test,
	Block,
	frame_system::ChainContext<Test>,
	Test,
	AllPalletsWithSystem,
>;
pub const ARGON: u128 = 1_000_000;

frame_support::construct_runtime!(
	pub enum Test {
		System: frame_system,
		Balances: pallet_balances,
		Proxy: pallet_proxy,
		Multisig: pallet_multisig,
		Utility: pallet_utility,
		AccountSecurity: pallet_account_security,
	}
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
	type AccountId = AccountId;
	type Lookup = IdentityLookup<AccountId>;
	type Block = Block;
	type AccountData = pallet_balances::AccountData<u128>;
}

#[derive_impl(pallet_balances::config_preludes::TestDefaultConfig)]
impl pallet_balances::Config for Test {
	type Balance = u128;
	type AccountStore = System;
	type ExistentialDeposit = ConstU128<1>;
}

#[derive(
	Clone,
	Copy,
	Debug,
	Default,
	Encode,
	Decode,
	DecodeWithMemTracking,
	Eq,
	PartialEq,
	Ord,
	PartialOrd,
	TypeInfo,
	MaxEncodedLen,
)]
pub enum ProxyType {
	#[default]
	Any,
	Mining,
}

impl InstanceFilter<RuntimeCall> for ProxyType {
	fn filter(&self, _: &RuntimeCall) -> bool {
		*self == Self::Any
	}
	fn is_superset(&self, other: &Self) -> bool {
		self == other || *self == Self::Any
	}
}

impl pallet_proxy::Config for Test {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeCall = RuntimeCall;
	type Currency = Balances;
	type ProxyType = ProxyType;
	type ProxyDepositBase = ConstU128<1>;
	type ProxyDepositFactor = ConstU128<1>;
	type MaxProxies = ConstU32<8>;
	type WeightInfo = ();
	type MaxPending = ConstU32<8>;
	type CallHasher = BlakeTwo256;
	type AnnouncementDepositBase = ConstU128<1>;
	type AnnouncementDepositFactor = ConstU128<1>;
	type BlockNumberProvider = System;
}

impl pallet_multisig::Config for Test {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeCall = RuntimeCall;
	type Currency = Balances;
	type DepositBase = ConstU128<1>;
	type DepositFactor = ConstU128<1>;
	type MaxSignatories = ConstU32<8>;
	type WeightInfo = ();
	type BlockNumberProvider = System;
}

impl pallet_utility::Config for Test {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeCall = RuntimeCall;
	type PalletsOrigin = OriginCaller;
	type WeightInfo = ();
}

impl Config for Test {
	type CallDispatcher = ();
	type AccountCommitments = MockCommitments;
	type CurrentTick = CurrentTick;
	type CallFilter = TestPolicy;
	type Signature = ApprovalSignature;
	type SigningPayload = SigningPayload;
	type MaxSigners = ConstU32<8>;
	type MaxLinkedAccounts = ConstU32<9>;
	type MaxApprovals = ConstU32<26>;
	type MaxApprovalLifetime = ConstU64<100>;
	type SecurityCurrency = Balances;
	type DepositBase = SecurityDepositBase;
	type DepositPerSigner = ConstU128<2>;
	type WeightInfo = ();
}

pub struct SigningPayload;

pub struct MockCommitments;
impl argon_primitives::AccountCommitmentsProvider<AccountId, RuntimeCall> for MockCommitments {
	type Weights = ();
	fn ensure_wallet_is_empty(account: &AccountId) -> DispatchResult {
		ensure!(
			Balances::total_balance(account) == 0,
			polkadot_sdk::sp_runtime::TokenError::FundsUnavailable
		);
		Ok(())
	}
}

parameter_types! {
	pub static CurrentTick: Tick = 0;
	pub static SecurityDepositBase: u128 = 10;
}

impl ApprovalPayloadProvider<RuntimeCall> for SigningPayload {
	fn signing_payload(
		call: RuntimeCall,
		with_metadata_hash: bool,
	) -> Result<Vec<u8>, TransactionValidityError> {
		let metadata = if with_metadata_hash {
			CheckMetadataHash::<Test>::new_with_custom_hash([0x77; 32])
		} else {
			CheckMetadataHash::<Test>::new(false)
		};
		let extra = (
			frame_system::CheckNonce::<Test>::from(0),
			CheckAccountSecurity::<Test>::new(),
			metadata,
		);
		generic::SignedPayload::new(call, extra)
			.map(|payload| payload.using_encoded(|bytes| bytes.to_vec()))
	}
}

/// A minimal policy marks native balance movement and proxy changes as sensitive.
/// Argon's business rules and linked-account lookups are tested against the real runtimes.
pub struct TestPolicy;

parameter_types! { pub static PrimaryGroups: Vec<(AccountId, Vec<AccountId>)> = Vec::new(); }

impl AccountCallFilter<Test> for TestPolicy {
	fn operational_registration(
		_: &RuntimeCall,
	) -> Option<([AccountId; 3], &OperationalRegistrationConsent<Test>)> {
		None
	}
	fn canonical_operational_registration(_: &RuntimeCall) -> Option<RuntimeCall> {
		None
	}
	fn ensure_allowed(
		account: &AccountId,
		call: &RuntimeCall,
		authorization_group: Option<&AccountId>,
	) -> Result<(), Error<Test>> {
		use argon_call_access::{CallTraversal, InspectionError};
		let mut inspection = AuthorizationInspection::default();
		CallTraversal::new(16, 128)
			.inspect::<Test, _>(
				call,
				account,
				true,
				0,
				&mut |call, account, executes, depth, structure| {
					let context = AuthorizationContext {
						account: account.clone(),
						authorized_group: authorization_group.cloned(),
						executes,
					};
					let mut requirements = Self::requirements(call, &context)?;
					if let Some(voter) = structure.voting_account(account) {
						requirements.insert(0, CallRequirement::ChangesMultisigApprovals(voter));
					}
					AccountSecurity::check_call_requirements(
						call,
						&context,
						depth,
						structure.is_leaf(),
						requirements,
						&mut inspection,
					)
				},
			)
			.map_err(|error| match error {
				InspectionError::CallLimitExceeded => Error::<Test>::CallLimitExceeded,
				InspectionError::InvalidLookup => Error::<Test>::InvalidProxy,
				InspectionError::Policy(error) => error,
			})?;
		AccountSecurity::ensure_inspection_authorized(&inspection)
	}
	fn weight(_: &RuntimeCall) -> Weight {
		Weight::zero()
	}
	fn primary_account(account: &AccountId) -> AccountId {
		PrimaryGroups::get()
			.into_iter()
			.find(|(_, members)| members.contains(account))
			.map(|(default, _)| default)
			.unwrap_or_else(|| account.clone())
	}

	fn primary_accounts(account: &AccountId) -> Vec<AccountId> {
		PrimaryGroups::get()
			.into_iter()
			.find(|(default, _)| default == account)
			.map(|(_, members)| members)
			.unwrap_or_else(|| vec![account.clone()])
	}

	fn primary_account_weight() -> Weight {
		Weight::zero()
	}

	fn primary_accounts_weight() -> Weight {
		Weight::zero()
	}

	#[cfg(feature = "runtime-benchmarks")]
	fn prepare_benchmark_fee_account(_: &AccountId, _: u32) {}

	#[cfg(feature = "runtime-benchmarks")]
	fn prepare_benchmark_fee_roles(owner: &AccountId, wallets: &[AccountId]) {
		use pallet_proxy::{Proxies, ProxyDefinition};

		let mut proxies = wallets
			.iter()
			.map(|wallet| ProxyDefinition {
				delegate: wallet.clone(),
				proxy_type: ProxyType::Mining,
				delay: 0,
			})
			.collect::<Vec<_>>();
		proxies.sort_unstable();
		Proxies::<Test>::mutate(owner, |(definitions, _)| {
			*definitions = proxies.try_into().unwrap();
		});
	}

	#[cfg(feature = "runtime-benchmarks")]
	fn prepare_benchmark_account(_: &AccountId, _: &AccountId) {}
}

impl TestPolicy {
	fn requirements(
		call: &RuntimeCall,
		context: &AuthorizationContext<Test>,
	) -> Result<Vec<CallRequirement<AccountId>>, Error<Test>> {
		use CallRequirement::{ChangesAuthorization, RequireApproval};
		let account = context.account.clone();
		Ok(match call {
			RuntimeCall::Balances(
				pallet_balances::Call::transfer_allow_death { .. } |
				pallet_balances::Call::transfer_keep_alive { .. } |
				pallet_balances::Call::transfer_all { .. } |
				pallet_balances::Call::burn { .. },
			) => vec![RequireApproval(account)],
			RuntimeCall::Proxy(
				pallet_proxy::Call::add_proxy { .. } |
				pallet_proxy::Call::remove_proxy { .. } |
				pallet_proxy::Call::remove_proxies { .. },
			) => vec![RequireApproval(account), ChangesAuthorization],
			_ => vec![],
		})
	}
}

pub fn externalities() -> TestState {
	let mut ext = new_test_with_genesis::<Test>(|_| {});
	ext.execute_with(|| {
		CurrentTick::set(0);
		PrimaryGroups::set(Vec::new());
		SecurityDepositBase::set(10);
		System::set_block_number(1);
		for seed in 1..=8 {
			assert_ok!(Balances::force_set_balance(
				RuntimeOrigin::root(),
				account(seed),
				100 * ARGON
			));
		}
	});
	ext
}

pub fn signed(seed: u8, call: RuntimeCall) -> UncheckedExtrinsic {
	let pair = sr25519::Pair::from_seed(&[seed; 32]);
	let signer = account(seed);
	let extra = (
		frame_system::CheckNonce::<Test>::from(System::account_nonce(&signer)),
		CheckAccountSecurity::<Test>::new(),
		CheckMetadataHash::<Test>::new(false),
	);
	let payload = generic::SignedPayload::new(call.clone(), extra.clone()).unwrap();
	let signature = payload.using_encoded(|bytes| pair.sign(bytes));
	UncheckedExtrinsic::new_signed(call, signer, signature.into(), extra)
}

pub fn account(seed: u8) -> AccountId {
	sr25519::Pair::from_seed(&[seed; 32]).public().0.into()
}

pub fn policy(seeds: &[u8], quorum: u16, recovery: u8) -> Policy<Test> {
	let mut signers: Vec<_> =
		seeds.iter().map(|seed| ApprovalSigner::from(account(*seed))).collect();
	signers.sort_by(|a, b| a.id.cmp(&b.id));
	Policy {
		signers: signers.try_into().unwrap(),
		quorum,
		recovery_account: account(recovery).into(),
		recovery_delay: 0,
	}
}

pub fn authorization(account: &AccountId) -> Authorization<Test> {
	let group = AccountSecurity::default_account(account);
	let policy = Registrations::<Test>::get(&group).map(|registration| registration.policy);
	Authorization {
		nonce: NextNonce::<Test>::get(&group),
		group,
		expires_at: 100,
		policy_hash: policy.using_encoded(blake2_256),
	}
}

pub fn enrollment(exit: u8, recovery: u8) -> Policy<Test> {
	policy(&[exit], 1, recovery)
}

pub fn registration_call(main: u8, policy: Policy<Test>) -> RuntimeCall {
	RuntimeCall::AccountSecurity(Call::register {
		account: account(main),
		signers: policy.signers,
		quorum: policy.quorum,
		recovery_account: policy.recovery_account,
		recovery_delay: policy.recovery_delay,
		linked_accounts: Default::default(),
		authorization: authorization(&account(main)),
		approvals: Default::default(),
	})
}

pub fn link_accounts_call(main: u8, wallets: &[u8]) -> RuntimeCall {
	RuntimeCall::AccountSecurity(Call::link_accounts {
		account: account(main),
		linked_accounts: wallets
			.iter()
			.map(|wallet| account(*wallet))
			.collect::<Vec<_>>()
			.try_into()
			.unwrap(),
		authorization: authorization(&account(main)),
		approvals: Default::default(),
	})
}

pub fn update_call(main: u8, policy: Policy<Test>) -> RuntimeCall {
	RuntimeCall::AccountSecurity(Call::update_policy {
		account: account(main),
		signers: policy.signers,
		quorum: policy.quorum,
		recovery_account: policy.recovery_account,
		recovery_delay: policy.recovery_delay,
		authorization: authorization(&account(main)),
		approvals: Default::default(),
	})
}

pub fn execution_call(main: u8, call: RuntimeCall) -> RuntimeCall {
	RuntimeCall::AccountSecurity(Call::execute {
		account: account(main),
		call: Box::new(call),
		authorization: authorization(&account(main)),
		approvals: Default::default(),
	})
}

pub fn cancel_call(main: u8, update_nonce: u64) -> RuntimeCall {
	RuntimeCall::AccountSecurity(Call::cancel_policy_update {
		account: account(main),
		update_nonce,
		authorization: authorization(&account(main)),
		approvals: Default::default(),
	})
}

pub fn sign_call(mut call: RuntimeCall, seeds: &[u8]) -> RuntimeCall {
	let payload = AccountSecurity::approval_payload(&call, false).unwrap();
	let signatures = seeds
		.iter()
		.map(|seed| {
			let pair = sr25519::Pair::from_seed(&[*seed; 32]);
			Approval {
				signer: account(*seed),
				signature: pair.sign(&payload).into(),
				with_metadata_hash: false,
			}
		})
		.collect::<Vec<_>>()
		.try_into()
		.unwrap();
	let RuntimeCall::AccountSecurity(security) = &mut call else {
		panic!("expected security call")
	};
	match security {
		Call::register { approvals, .. } |
		Call::link_accounts { approvals, .. } |
		Call::unlink_accounts { approvals, .. } |
		Call::update_policy { approvals, .. } |
		Call::cancel_policy_update { approvals, .. } |
		Call::execute { approvals, .. } => *approvals = signatures,
		_ => panic!("expected security entrypoint"),
	}
	call
}

pub fn composite_public(seeds: &[u8]) -> composite::Public {
	let keys = seeds.iter().map(|seed| {
		let public = sr25519::Pair::from_seed(&[*seed; 32]).public();
		composite::PublicKey::Account(MultiSigner::from(public))
	});
	composite::Public::try_from(keys.collect::<Vec<_>>()).unwrap()
}

pub fn sign_composite(mut call: RuntimeCall, seeds: &[u8]) -> RuntimeCall {
	let public = composite_public(seeds);
	let signer = public.signer_id().unwrap();
	let approval_payload = AccountSecurity::approval_payload(&call, false).unwrap();
	let payload = composite::signing_payload(&signer, &approval_payload);
	let signatures = seeds.iter().map(|seed| {
		let pair = sr25519::Pair::from_seed(&[*seed; 32]);
		composite::KeySignature::Account(pair.sign(&payload).into())
	});
	let proof = Approval {
		signer,
		with_metadata_hash: false,
		signature: composite::Signature {
			public,
			signatures: signatures.collect::<Vec<_>>().try_into().unwrap(),
		}
		.into(),
	};
	let RuntimeCall::AccountSecurity(security) = &mut call else {
		panic!("expected security call")
	};
	match security {
		Call::register { approvals, .. } |
		Call::update_policy { approvals, .. } |
		Call::cancel_policy_update { approvals, .. } |
		Call::execute { approvals, .. } => approvals.try_push(proof).unwrap(),
		_ => panic!("expected security entrypoint"),
	}
	call
}

pub fn enroll(main: u8, exit: u8, recovery: u8) {
	let call = sign_call(registration_call(main, enrollment(exit, recovery)), &[exit, recovery]);
	assert_ok!(Executive::apply_extrinsic(signed(main, call)).unwrap());
}

pub fn register_proxy(real: AccountId, delegate: AccountId, proxy_type: ProxyType, delay: u64) {
	assert_ok!(Proxy::add_proxy(RuntimeOrigin::signed(real), delegate, proxy_type, delay));
}

pub fn transfer() -> RuntimeCall {
	RuntimeCall::Balances(pallet_balances::Call::transfer_keep_alive {
		dest: account(4),
		value: ARGON,
	})
}

use argon_call_access::{CallStructure, CallTraversal};
use argon_primitives::{
	CallFeeRefundProvider, CallTxPoolKeyProvider, CallTxValidityProvider,
	TransactionSponsorProvider,
};
use pallet_prelude::*;

use super::*;
use crate as pallet_fee_control;
use frame_support::{derive_impl, dispatch::Pays, parameter_types, traits::InstanceFilter};
use pallet_prelude::{
	frame_support::traits::{Imbalance, OnUnbalanced},
	pallet_balances::AccountData,
};
use polkadot_sdk::{
	frame_support::{traits::fungible, weights::IdentityFee},
	pallet_balances::Instance1,
	sp_core::{ConstU128, ConstU8},
};
use sp_runtime::{
	traits::{DispatchOriginOf, PostDispatchInfoOf, TransactionExtension},
	transaction_validity::ValidTransaction,
};

type Block = frame_system::mocking::MockBlock<Test>;

// Configure a mock Test to test the pallet.
frame_support::construct_runtime!(
	pub enum Test
	{
		System: frame_system,
		Balances: pallet_balances::<Instance1>::{Pallet, Call, Storage, Config<T>, Event<T>},
		TransactionPayment: pallet_transaction_payment,
		Proxy: pallet_proxy,
		Multisig: pallet_multisig,
		Utility: pallet_utility,
		FeeControl: pallet_fee_control,
		DummyPallet: pallet_dummy,
	}
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig as frame_system::DefaultConfig)]
impl frame_system::Config for Test {
	type Block = Block;
	type DbWeight = RocksDbWeight;
	type AccountData = AccountData<Balance>;
}

impl pallet_fee_control::Config for Test {
	type WeightInfo = ();
	type FeelessCallWeights = ();
	type Balance = Balance;
	type FeelessCallTxPoolKeyProviders = DummyPallet;
	type CallTxPoolKeyProviders = DummyPallet;
	type CallTxValidityProviders = DummyPallet;
	type CallFilter = RuntimeCallAccess;
}
// The runtime adapter supplies whole-transaction queries; DummyPallet owns leaf policy/state.
pub struct RuntimeCallAccess;

impl FeeCallFilter<Test> for RuntimeCallAccess {
	fn ensure_fresh(
		call: &RuntimeCall,
		signer: Option<&u64>,
	) -> Result<(), TransactionValidityError> {
		type Providers = <Test as Config>::CallTxValidityProviders;
		CallTraversal::validate_proxy_batches::<Test>(call, signer, &mut Providers::validate)
	}
	fn pool_key(call: &RuntimeCall, signer: Option<&u64>) -> Option<Vec<u8>> {
		let (call, signer) = CallStructure::<Test>::validated_proxy_context(call, signer.copied());
		type Providers = <Test as Config>::CallTxPoolKeyProviders;
		Providers::key_for(call, signer.as_ref())
	}
	fn sponsor(
		signer: &u64,
		call: &RuntimeCall,
	) -> Option<argon_primitives::TxSponsor<u64, Balance>> {
		if let Some(sponsor) = DummyPallet::get_transaction_sponsor(signer, call) {
			return Some(sponsor)
		}
		let inner = CallStructure::<Test>::unwrapped_proxy_call(call)?;
		DummyPallet::get_transaction_sponsor(signer, inner)
	}
	fn refund_fee_on_success(call: &RuntimeCall) -> bool {
		let inner = CallStructure::<Test>::unwrapped_proxy_call(call).unwrap_or(call);
		DummyPallet::refund_fee_on_success(inner)
	}
	fn weight(_call: &RuntimeCall) -> Weight {
		Weight::zero()
	}

	#[cfg(feature = "runtime-benchmarks")]
	fn benchmark_sponsor_call(signer: &u64, real: &u64, calls: u32) -> Option<RuntimeCall> {
		pallet_proxy::Proxies::<Test>::mutate(real, |(proxies, _)| {
			proxies.iter_mut().find(|proxy| &proxy.delegate == signer).unwrap().proxy_type =
				ProxyType::DummyWrapper;
		});
		Some(
			pallet_proxy::Call::<Test>::proxy {
				real: *real,
				force_proxy_type: Some(ProxyType::DummyWrapper),
				call: Box::new(
					pallet_utility::Call::<Test>::batch_all {
						calls: (0..calls)
							.map(|key| pallet_dummy::Call::<Test>::pooled { key }.into())
							.collect(),
					}
					.into(),
				),
			}
			.into(),
		)
	}
}

impl pallet_multisig::Config for Test {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeCall = RuntimeCall;
	type Currency = Balances;
	type DepositBase = ProxyDepositBase;
	type DepositFactor = ProxyDepositFactor;
	type MaxSignatories = ConstU32<16>;
	type WeightInfo = ();
	type BlockNumberProvider = System;
}

parameter_types! {
	pub(crate) static TipUnbalancedAmount: Balance = 0;
	pub(crate) static FeeUnbalancedAmount: Balance = 0;
}

pub struct DealWithFees;
impl OnUnbalanced<fungible::Credit<<Test as frame_system::Config>::AccountId, Balances>>
	for DealWithFees
{
	fn on_unbalanceds(
		mut fees_then_tips: impl Iterator<
			Item = fungible::Credit<<Test as frame_system::Config>::AccountId, Balances>,
		>,
	) {
		if let Some(fees) = fees_then_tips.next() {
			FeeUnbalancedAmount::mutate(|a| *a += fees.peek());
			if let Some(tips) = fees_then_tips.next() {
				TipUnbalancedAmount::mutate(|a| *a += tips.peek());
			}
		}
	}
}
#[derive(
	Copy,
	Clone,
	Eq,
	PartialEq,
	Ord,
	PartialOrd,
	TypeInfo,
	Encode,
	Decode,
	DecodeWithMemTracking,
	Default,
	Debug,
	MaxEncodedLen,
)]
pub enum ProxyType {
	#[default]
	Any,
	DummyWrapper,
}
impl InstanceFilter<RuntimeCall> for ProxyType {
	fn filter(&self, c: &RuntimeCall) -> bool {
		match self {
			ProxyType::Any => true,
			ProxyType::DummyWrapper => match c {
				RuntimeCall::DummyPallet(
					pallet_dummy::Call::sponsored { .. } |
					pallet_dummy::Call::pooled { .. } |
					pallet_dummy::Call::pooled_fail { .. },
				) => true,
				RuntimeCall::Utility(
					pallet_utility::Call::batch { calls } |
					pallet_utility::Call::batch_all { calls } |
					pallet_utility::Call::force_batch { calls },
				) => calls.iter().all(|call| {
					matches!(
						call,
						RuntimeCall::DummyPallet(
							pallet_dummy::Call::pooled { .. } |
								pallet_dummy::Call::pooled_fail { .. }
						)
					)
				}),
				_ => false,
			},
		}
	}
	fn is_superset(&self, o: &Self) -> bool {
		match (self, o) {
			(x, y) if x == y => true,
			(ProxyType::Any, _) => true,
			(_, ProxyType::Any) => false,
			_ => false,
		}
	}
}
parameter_types! {
	pub const MaxProxies: u16 = 32;
	pub const MaxPending: u16 = 32;
	pub const ProxyDepositBase: Balance = deposit(1, 40);
	// Additional storage item size of 33 bytes.
	pub const ProxyDepositFactor: Balance = deposit(0, 33);
	// One storage item; key size 32, value size 16
	pub const AnnouncementDepositBase: Balance = deposit(1, 48);
	pub const AnnouncementDepositFactor: Balance = deposit(0, 66);
}
const fn deposit(items: u32, bytes: u32) -> Balance {
	items as Balance * 100 * 100 + (bytes as Balance) * 5
}
impl pallet_proxy::Config for Test {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeCall = RuntimeCall;
	type Currency = Balances;
	type ProxyType = ProxyType;
	type ProxyDepositBase = ProxyDepositBase;
	type ProxyDepositFactor = ProxyDepositFactor;
	type MaxProxies = MaxProxies;
	type WeightInfo = pallet_proxy::weights::SubstrateWeight<Test>;
	type MaxPending = MaxPending;
	type CallHasher = BlakeTwo256;
	type AnnouncementDepositBase = AnnouncementDepositBase;
	type AnnouncementDepositFactor = AnnouncementDepositFactor;
	type BlockNumberProvider = frame_system::Pallet<Test>;
}

impl pallet_utility::Config for Test {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeCall = RuntimeCall;
	type PalletsOrigin = OriginCaller;
	type WeightInfo = ();
}

impl pallet_transaction_payment::Config for Test {
	type OnChargeTransaction = pallet_transaction_payment::FungibleAdapter<Balances, DealWithFees>;
	type OperationalFeeMultiplier = ConstU8<5>;
	type WeightToFee = IdentityFee<Balance>;
	type LengthToFee = IdentityFee<Balance>;
	type FeeMultiplierUpdate = ();
	type RuntimeEvent = RuntimeEvent;
	type WeightInfo = ();
}

impl pallet_balances::Config<Instance1> for Test {
	type Balance = Balance;
	type RuntimeEvent = RuntimeEvent;
	type DustRemoval = ();
	type ExistentialDeposit = ConstU128<10_000>;
	type AccountStore = System;
	type MaxLocks = ();
	type WeightInfo = ();
	type DoneSlashHandler = ();
	type ReserveIdentifier = [u8; 8];
	type FreezeIdentifier = ();
	type MaxFreezes = ();
	type MaxReserves = ();
	type RuntimeFreezeReason = RuntimeFreezeReason;
	type RuntimeHoldReason = RuntimeHoldReason;
}

parameter_types! {
	pub static PrepareCount: u32 = 0;
	pub static ValidateCount: u32 = 0;
	pub static TxId: Vec<u8> = vec![];
	pub static TipAmount: Balance = 500;
	pub static FeeAmount: Balance = 1000;
	pub static LastPayer: Option<u64> = None;
	pub static LastPostDispatchPaysFee: Option<Pays> = None;
}

#[derive(Clone, Eq, PartialEq, Debug, Encode, Decode, DecodeWithMemTracking, TypeInfo)]
pub struct MockChargePaymentExtension;

impl TransactionExtension<RuntimeCall> for MockChargePaymentExtension {
	const IDENTIFIER: &'static str = "MockChargePaymentExtension";
	type Implicit = ();
	type Val = pallet_transaction_payment::Val<Test>;
	type Pre = pallet_transaction_payment::Pre<Test>;

	fn weight(&self, _: &RuntimeCall) -> Weight {
		Weight::from_parts(5, 0)
	}

	fn validate(
		&self,
		origin: DispatchOriginOf<RuntimeCall>,
		_call: &RuntimeCall,
		_info: &DispatchInfoOf<RuntimeCall>,
		_len: usize,
		_self_implicit: Self::Implicit,
		_inherited_implication: &impl Encode,
		_source: TransactionSource,
	) -> ValidateResult<Self::Val, RuntimeCall> {
		ValidateCount::mutate(|c| *c += 1);
		let who = origin.clone().into_signer().unwrap();
		ensure!(
			Balances::free_balance(who) >= TipAmount::get() + FeeAmount::get(),
			InvalidTransaction::Payment
		);
		Ok((
			ValidTransaction::default(),
			pallet_transaction_payment::Val::Charge {
				tip: TipAmount::get(),
				who,
				fee_with_tip: FeeAmount::get().saturating_add(TipAmount::get()),
			},
			origin,
		))
	}

	fn prepare(
		self,
		val: Self::Val,
		_origin: &DispatchOriginOf<RuntimeCall>,
		_call: &RuntimeCall,
		_info: &DispatchInfoOf<RuntimeCall>,
		_len: usize,
	) -> Result<Self::Pre, TransactionValidityError> {
		PrepareCount::mutate(|c| *c += 1);

		match val {
			pallet_transaction_payment::Val::Charge { tip, who, fee_with_tip } => {
				let total_fee_with_tip: Balance = fee_with_tip;
				Balances::burn_from(
					&who,
					total_fee_with_tip,
					Preservation::Expendable,
					Precision::BestEffort,
					Fortitude::Force,
				)
				.unwrap();
				LastPayer::mutate(|c| *c = Some(who));
				let imbalance =
					fungible::Credit::<u64, Balances>::default().split(total_fee_with_tip).1;
				Ok(pallet_transaction_payment::Pre::Charge {
					tip,
					who,
					liquidity_info: Some(imbalance),
				})
			},
			pallet_transaction_payment::Val::NoCharge => {
				LastPayer::set(None);
				Ok(pallet_transaction_payment::Pre::NoCharge { refund: Default::default() })
			},
		}
	}

	fn post_dispatch_details(
		_pre: Self::Pre,
		_info: &DispatchInfoOf<RuntimeCall>,
		post_info: &PostDispatchInfoOf<RuntimeCall>,
		_len: usize,
		_result: &DispatchResult,
	) -> Result<Weight, TransactionValidityError> {
		LastPostDispatchPaysFee::set(Some(post_info.pays_fee));
		Ok(Weight::zero())
	}
}

#[frame_support::pallet(dev_mode)]
pub mod pallet_dummy {
	use crate::mock::{pallet_dummy, RuntimeCall};
	use pallet_prelude::{
		argon_primitives::{
			CallFeeRefundProvider, CallTxPoolKeyProvider, CallTxValidityProvider,
			FeelessCallTxPoolKeyProvider, TransactionSponsorProvider, TxSponsor,
		},
		*,
	};

	#[pallet::pallet]
	pub struct Pallet<T>(_);

	#[pallet::storage]
	pub type OneUseCodes<T> = StorageMap<_, Blake2_128Concat, u32, (u64, Balance), OptionQuery>;

	#[pallet::storage]
	pub type ConsumedPoolKeys<T> = StorageMap<_, Blake2_128Concat, u32, (), OptionQuery>;

	#[pallet::storage]
	pub type DispatchedPoolKeys<T> = StorageMap<_, Blake2_128Concat, u32, (), OptionQuery>;

	#[pallet::config]
	pub trait Config: polkadot_sdk::frame_system::Config {}

	#[pallet::call]
	impl<T: Config> Pallet<T> {
		#[pallet::feeless_if(|_origin: &OriginFor<T>, is_feeless: &bool, _key: &u32| -> bool {
			*is_feeless
		})]
		pub fn aux(_origin: OriginFor<T>, _is_feeless: bool, _key: u32) -> DispatchResult {
			unreachable!()
		}

		pub fn sponsored(_origin: OriginFor<T>, _key: u32) -> DispatchResult {
			let _who = ensure_signed(_origin)?;
			Ok(())
		}

		#[pallet::feeless_if(|_origin: &OriginFor<T>, _key: &u32| -> bool { true })]
		pub fn stacked(_origin: OriginFor<T>, _key: u32) -> DispatchResult {
			let _who = ensure_signed(_origin)?;
			Ok(())
		}

		#[pallet::weight((Weight::zero(), DispatchClass::Operational))]
		#[pallet::feeless_if(|_origin: &OriginFor<T>, _key: &u32| -> bool { true })]
		pub fn stacked_operational(_origin: OriginFor<T>, _key: u32) -> DispatchResult {
			let _who = ensure_signed(_origin)?;
			Ok(())
		}

		pub fn pooled(_origin: OriginFor<T>, _key: u32) -> DispatchResult {
			let _who = ensure_signed(_origin)?;
			DispatchedPoolKeys::<T>::insert(_key, ());
			Ok(())
		}

		pub fn pooled_fail(_origin: OriginFor<T>, _key: u32) -> DispatchResult {
			let _who = ensure_signed(_origin)?;
			Err(DispatchError::Other("pooled failed"))
		}

		pub fn sponsored_pooled(_origin: OriginFor<T>, _key: u32) -> DispatchResult {
			let _who = ensure_signed(_origin)?;
			Ok(())
		}

		pub fn combo_paid(_origin: OriginFor<T>, should_fail: bool) -> DispatchResult {
			let _who = ensure_signed(_origin)?;
			ensure!(!should_fail, DispatchError::Other("combo failed"));
			Ok(())
		}
	}
	impl<T: Config> FeelessCallTxPoolKeyProvider<RuntimeCall> for Pallet<T> {
		fn key_for(call: &RuntimeCall) -> Option<Vec<u8>> {
			match call {
				RuntimeCall::DummyPallet(pallet_dummy::Call::aux { key, .. }) => Some(key.encode()),
				RuntimeCall::DummyPallet(pallet_dummy::Call::stacked { key }) =>
					Some((b"feeless", key).encode()),
				RuntimeCall::DummyPallet(pallet_dummy::Call::stacked_operational { key }) =>
					Some((b"feeless", key).encode()),
				_ => None,
			}
		}
	}
	impl<T: Config> CallTxPoolKeyProvider<RuntimeCall, u64> for Pallet<T> {
		type Weights = ();

		fn key_for(call: &RuntimeCall, _signer: Option<&u64>) -> Option<Vec<u8>> {
			match call {
				RuntimeCall::DummyPallet(pallet_dummy::Call::pooled { key }) =>
					Some((b"general", key).encode()),
				RuntimeCall::DummyPallet(pallet_dummy::Call::pooled_fail { key }) =>
					Some((b"general", key).encode()),
				RuntimeCall::DummyPallet(pallet_dummy::Call::stacked { key }) =>
					Some((b"general", key).encode()),
				RuntimeCall::DummyPallet(pallet_dummy::Call::stacked_operational { key }) =>
					Some((b"general", key).encode()),
				RuntimeCall::DummyPallet(pallet_dummy::Call::sponsored_pooled { key }) =>
					Some((b"general", key).encode()),
				_ => None,
			}
		}
	}
	impl<T: Config> CallTxValidityProvider<RuntimeCall, u64> for Pallet<T> {
		type Weights = ();

		fn validate(
			call: &RuntimeCall,
			_signer: Option<&u64>,
		) -> Result<(), TransactionValidityError> {
			match call {
				RuntimeCall::DummyPallet(
					pallet_dummy::Call::pooled { key } |
					pallet_dummy::Call::pooled_fail { key } |
					pallet_dummy::Call::sponsored_pooled { key } |
					pallet_dummy::Call::stacked { key },
				) if ConsumedPoolKeys::<T>::contains_key(key) =>
					Err(TransactionValidityError::Invalid(InvalidTransaction::Stale)),
				_ => Ok(()),
			}
		}
	}
	impl<T> TransactionSponsorProvider<u64, RuntimeCall, Balance> for Pallet<T>
	where
		T: Config
			+ pallet_proxy::Config<
				AccountId = u64,
				RuntimeCall = RuntimeCall,
				ProxyType = crate::mock::ProxyType,
			>,
	{
		fn get_transaction_sponsor(
			signer: &u64,
			call: &RuntimeCall,
		) -> Option<TxSponsor<u64, Balance>> {
			if let RuntimeCall::Proxy(pallet_proxy::Call::proxy { real, force_proxy_type, call }) =
				call
			{
				let Ok(def) =
					pallet_proxy::Pallet::<T>::find_proxy(real, signer, *force_proxy_type)
				else {
					return None;
				};
				if def.proxy_type != crate::mock::ProxyType::DummyWrapper {
					return None;
				}

				let unique_tx_key = match call.as_ref() {
					RuntimeCall::DummyPallet(
						pallet_dummy::Call::pooled { key } |
						pallet_dummy::Call::pooled_fail { key },
					) => Some((b"proxy", key).encode()),
					RuntimeCall::Utility(
						pallet_utility::Call::batch { calls } |
						pallet_utility::Call::batch_all { calls } |
						pallet_utility::Call::force_batch { calls },
					) if calls.iter().all(|inner| {
						matches!(
							inner,
							RuntimeCall::DummyPallet(
								pallet_dummy::Call::pooled { .. } |
									pallet_dummy::Call::pooled_fail { .. }
							)
						)
					}) =>
						Some((b"proxy-batch", calls).encode()),
					_ => None,
				};

				if let Some(unique_tx_key) = unique_tx_key {
					return Some(TxSponsor {
						payer: *real,
						max_fee_with_tip: Some(1_000_000_000_000),
						unique_tx_key: Some(unique_tx_key),
					});
				}
			}

			if let RuntimeCall::DummyPallet(
				pallet_dummy::Call::sponsored { key } |
				pallet_dummy::Call::sponsored_pooled { key },
			) = call
			{
				return OneUseCodes::<T>::get(key).map(|(sponsor, max_fee_with_tip)| TxSponsor {
					payer: sponsor,
					max_fee_with_tip: Some(max_fee_with_tip),
					unique_tx_key: Some(key.encode()),
				});
			}
			None
		}
	}
	impl<T: Config> CallFeeRefundProvider<RuntimeCall> for Pallet<T> {
		type Weights = ();

		fn refund_fee_on_success(call: &RuntimeCall) -> bool {
			matches!(
				call,
				RuntimeCall::Utility(pallet_utility::Call::batch_all { calls })
					if matches!(
						calls.as_slice(),
						[
							RuntimeCall::DummyPallet(pallet_dummy::Call::stacked { .. }),
							RuntimeCall::DummyPallet(pallet_dummy::Call::combo_paid { should_fail: false })
						]
					)
			)
		}
	}
}

impl pallet_dummy::Config for Test {}

// Build genesis storage according to the mock runtime.
pub fn new_test_ext() -> TestState {
	new_test_with_genesis::<Test>(|_t| {})
}

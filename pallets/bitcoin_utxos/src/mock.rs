use pallet_prelude::*;

use crate as pallet_bitcoin_utxos;
use argon_primitives::{
	bitcoin::{BitcoinHeight, BitcoinLockId},
	BitcoinUtxoEvents, BitcoinUtxoTracker, UtxoDetection,
};
use pallet_prelude::argon_primitives::bitcoin::{Satoshis, UtxoRef};

type UtxoDetectedCallbackFn = fn((BitcoinLockId, UtxoRef, Satoshis)) -> DispatchResult;
type SpentCallbackFn = fn((BitcoinLockId, UtxoRef, BitcoinHeight)) -> DispatchResult;

// Configure a mock runtime to test the pallet.
frame_support::construct_runtime!(
	pub enum Test
	{
		System: frame_system,
		BitcoinUtxos: pallet_bitcoin_utxos
	}
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig as frame_system::DefaultConfig)]
impl frame_system::Config for Test {
	type Block = frame_system::mocking::MockBlock<Test>;
}

parameter_types! {
	pub const BitcoinBondDuration: u32 = 60 * 24 * 365; // 1 year
	pub static MinimumSatoshisPerUtxo: u64 = 100_000_000; // 1 bitcoin minimum
	pub const MaxUtxosPerLock: u32 = 10;
	pub static UtxoDetectedCallback: Option<UtxoDetectedCallbackFn> = None;
	pub static UtxoDetectionCount: u32 = 0;
	pub static SpentCallback: Option<SpentCallbackFn> = None;
	pub static LastSpent: Option<(BitcoinLockId, UtxoRef, BitcoinHeight)> = None;
}

pub struct StaticEventHandler;
pub struct EventHandlerWeights;
impl argon_primitives::BitcoinUtxoEventsWeightInfo for EventHandlerWeights {
	fn utxo_detected() -> Weight {
		Weight::from_parts(100, 10)
	}
	fn spent() -> Weight {
		Weight::from_parts(100, 10)
	}
}

impl BitcoinUtxoEvents<u64> for StaticEventHandler {
	type Weights = EventHandlerWeights;

	fn utxo_detected(
		lock_id: BitcoinLockId,
		utxo_ref: UtxoRef,
		received_satoshis: Satoshis,
		_bitcoin_height: u64,
	) -> Result<UtxoDetection, DispatchError> {
		UtxoDetectionCount::mutate(|count| *count = count.saturating_add(1));
		if let Some(callback) = UtxoDetectedCallback::get() {
			callback((lock_id, utxo_ref, received_satoshis))?;
		} else {
			let mut funding = crate::UtxoRefsByLockId::<Test>::get(lock_id);
			if funding.try_insert(utxo_ref).is_ok() {
				BitcoinUtxos::set_funding_utxos(lock_id, funding.into_iter().collect())?;
			}
		}
		Ok(UtxoDetection::New(Weight::from_parts(25, 2)))
	}
	fn spent(
		lock_id: BitcoinLockId,
		utxo_ref: UtxoRef,
		bitcoin_height: BitcoinHeight,
	) -> Result<Weight, DispatchError> {
		LastSpent::set(Some((lock_id, utxo_ref.clone(), bitcoin_height)));
		if let Some(callback) = SpentCallback::get() {
			callback((lock_id, utxo_ref, bitcoin_height)).map(|_| Weight::from_parts(25, 2))
		} else {
			BitcoinUtxos::unwatch_utxo(lock_id, &utxo_ref);
			Ok(Weight::from_parts(25, 2))
		}
	}
}

impl pallet_bitcoin_utxos::Config for Test {
	type WeightInfo = crate::weights::WithProviderWeights<Test, ()>;
	type MaxUtxosPerLock = MaxUtxosPerLock;
	type MaxIgnoredUtxos = ConstU32<10>;
	type EventHandler = StaticEventHandler;
	type MinimumSatoshisPerUtxo = MinimumSatoshisPerUtxo;
}

pub fn new_test_ext() -> TestState {
	new_test_with_genesis::<Test>(|_t| {})
}

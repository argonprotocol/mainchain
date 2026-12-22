//! Responses owned by Fissions while the Locks pallet measures its own work.

use super::*;
use argon_primitives::{
	bitcoin::FissionId, vault::BitcoinSecuritizationBasis, BitcoinFissionsProvider,
};
use codec::{HasCompact, MaxEncodedLen};
use frame_benchmarking::benchmarking::add_to_whitelist;
use frame_support::{storage::unhashed, traits::Get};

const GUARANTEES_KEY: &[u8] = b"benchmark:bitcoin-fission-guarantees";

type LockFissionGuarantees<Balance> =
	BTreeMap<BitcoinLockId, Vec<(BitcoinSecuritizationBasis<Balance>, CosignerGuarantee<Balance>)>>;

pub fn set_benchmark_lock_fission_guarantees<Balance>(
	lock_id: BitcoinLockId,
	guarantees: &[(BitcoinSecuritizationBasis<Balance>, CosignerGuarantee<Balance>)],
) where
	Balance: Codec + MaxEncodedLen + HasCompact + Clone,
{
	let mut state: LockFissionGuarantees<Balance> = unhashed::get_or_default(GUARANTEES_KEY);
	state.insert(lock_id, guarantees.to_vec());
	unhashed::put(GUARANTEES_KEY, &state);
	add_to_whitelist(GUARANTEES_KEY.to_vec().into());
}

pub struct BenchmarkBitcoinFissionsProvider<Balance, MaxFissions>(
	PhantomData<(Balance, MaxFissions)>,
);

impl<AccountId, Balance, MaxFissions> BitcoinFissionsProvider<AccountId, Balance>
	for BenchmarkBitcoinFissionsProvider<Balance, MaxFissions>
where
	Balance: Codec + MaxEncodedLen + HasCompact + Default + Clone,
	MaxFissions: Get<u32>,
{
	type Weights = ();
	fn max_fissions_per_lock() -> u32 {
		MaxFissions::get()
	}
	fn get_account_fission_liquidity(_: &AccountId) -> Balance {
		Balance::default()
	}
	fn get_lock_fission_guarantees(
		_: &AccountId,
		lock_id: BitcoinLockId,
	) -> Vec<(BitcoinSecuritizationBasis<Balance>, CosignerGuarantee<Balance>, FissionId)> {
		let mut state: LockFissionGuarantees<Balance> = unhashed::get_or_default(GUARANTEES_KEY);
		state
			.remove(&lock_id)
			.unwrap_or_default()
			.into_iter()
			.enumerate()
			.map(|(id, (basis, guarantee))| (basis, guarantee, id as FissionId))
			.collect()
	}
	fn redeem_lock_satoshis(
		_: &AccountId,
		_: BitcoinLockId,
		_: Satoshis,
		_: Balance,
		_: Balance,
	) -> Result<Balance, DispatchError> {
		Ok(Balance::default())
	}
	fn extend_lock_guarantees(_: &AccountId, _: BitcoinLockId, _: BitcoinHeight) -> DispatchResult {
		Ok(())
	}
	fn move_to_lock(
		_: &AccountId,
		predecessor: BitcoinLockId,
		successor: BitcoinLockId,
	) -> DispatchResult {
		let mut state: LockFissionGuarantees<Balance> = unhashed::get_or_default(GUARANTEES_KEY);
		let guarantees = state.remove(&predecessor).unwrap_or_default();
		state.insert(successor, guarantees);
		unhashed::put(GUARANTEES_KEY, &state);
		Ok(())
	}
}

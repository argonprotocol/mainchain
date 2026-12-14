#![allow(clippy::inconsistent_digit_grouping)]
use argon_primitives::{
	tick::Ticker, CrosschainGatewayProvider, GatewayState, SourceChain, TickProvider,
	VotingSchedule,
};
use core::time::Duration;
use frame_support::traits::UnixTime;
use std::collections::{BTreeMap, BTreeSet};

use bitcoin::PublicKey;
use pallet_prelude::*;

use crate as pallet_bitcoin_locks;
use crate::{BitcoinVerifier, LocksById};
use argon_bitcoin::CosignReleaser;
use argon_primitives::{
	bitcoin::{
		BitcoinCosignScriptPubkey, BitcoinHeight, BitcoinLockId, BitcoinNetwork, BitcoinSignature,
		BitcoinXPub, CompressedBitcoinPubkey, H256Le, NetworkKind, Satoshis, UtxoRef,
	},
	vault::{
		BitcoinLockFunding, BitcoinVaultProvider, CosignRequest, CosignerGuarantee,
		LostBitcoinCompensation, ReserveSecuritizationRequest, Vault, VaultError, VaultTerms,
	},
	ArgonCPI, BitcoinUtxoEvents, BitcoinUtxoTracker, BlockRewardAccountsProvider,
	MiningFrameProvider, MiningFrameTransitionProvider, OperationalAccountsHook, PriceProvider,
};
use frame_support::traits::Currency;

type Block = frame_system::mocking::MockBlock<Test>;

// Configure a mock runtime to test the pallet.
frame_support::construct_runtime!(
	pub enum Test
	{
		System: frame_system,
		Balances: pallet_balances,
		BitcoinUtxos: pallet_bitcoin_utxos,
		BitcoinLocks: pallet_bitcoin_locks,
		BitcoinFissions: pallet_bitcoin_fissions,
		Mint: pallet_mint,
	}
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig as frame_system::DefaultConfig)]
impl frame_system::Config for Test {
	type Block = Block;
	type AccountData = pallet_balances::AccountData<Balance>;
	type DbWeight = RocksDbWeight;
}

parameter_types! {
	pub static ExistentialDeposit: Balance = 10;
	pub const BlocksPerYear:u32 = 1440*365;
}

impl pallet_balances::Config for Test {
	type MaxLocks = ConstU32<0>;
	type MaxReserves = ConstU32<0>;
	type ReserveIdentifier = ();
	type Balance = Balance;
	type RuntimeEvent = RuntimeEvent;
	type DustRemoval = ();
	type ExistentialDeposit = ExistentialDeposit;
	type AccountStore = System;
	type WeightInfo = ();
	type FreezeIdentifier = ();
	type MaxFreezes = ();
	type RuntimeHoldReason = RuntimeHoldReason;
	type RuntimeFreezeReason = RuntimeFreezeReason;
	type DoneSlashHandler = ();
}

pub fn set_argons(account_id: u64, amount: Balance) {
	let _ = Balances::make_free_balance_be(&account_id, amount);
	drop(Balances::issue(amount));
}

parameter_types! {
	pub static MaxConcurrentlyReleasingLocks: u32 = 10;
	pub static BitcoinPriceInUsd: Option<FixedU128> = Some(FixedU128::from_rational(62_000_00, 100));
	pub static ArgonPriceInUsd: Option<FixedU128> = Some(FixedU128::from_rational(100, 100));
	pub static ArgonTargetPriceInUsd: Option<FixedU128> = Some(FixedU128::from_rational(100, 100));
	pub static LockReleaseCosignDeadlineFrames: FrameId = 5;
	pub static OrphanedUtxoReleaseExpiryFrames: FrameId = 5;
	pub static LockReclamationBlocks: BitcoinHeight = 30;
	pub static LockDurationBlocks: BitcoinHeight = 144 * 365;
	pub static SecuritizationHoldBlocks: BitcoinHeight = 144;
	pub static BitcoinBlockHeightChange: (BitcoinHeight, BitcoinHeight) = (0, 0);
	pub static MinimumLockSatoshis: Satoshis = 10_000_000;
	pub storage DefaultVault: Vault<u64, Balance> = Vault {
		operator_account_id: 1,
		delegate_account_id: None,
		securitization:  200_000_000_000,
		securitization_target: 200_000_000_000,
		securitization_locked: 0,
		flexible_securitization_locked: 0,
		reserved_securitization_space: 0,
		total_satoshis: 0,
		securitized_satoshis: 0,
		terms: VaultTerms {
			bitcoin_annual_percent_rate: FixedU128::from_float(0.1),
			bitcoin_base_fee: 0,
		},
		opened_tick: 1,
		securitization_release_schedule: BoundedBTreeMap::new(),
		committed_microgons: 0,
		is_closed: false,
		pending_terms: None,
		securitization_pending_activation: 0,
	};

	pub static NextBitcoinLockId: BitcoinLockId = 1;
	pub static WatchedUtxosById: BTreeMap<BitcoinLockId, BitcoinCosignScriptPubkey> = BTreeMap::new();

	pub static GetBitcoinNetwork: BitcoinNetwork = BitcoinNetwork::Regtest;

	pub static DefaultVaultBitcoinPubkey: PublicKey = "02e3af28965693b9ce1228f9d468149b831d6a0540b25e8a9900f71372c11fb277".parse::<PublicKey>().unwrap();
	pub static DefaultVaultReclaimBitcoinPubkey: PublicKey = "026c468be64d22761c30cd2f12cbc7de255d592d7904b1bab07236897cc4c2e766".parse::<PublicKey>().unwrap();

	pub static CurrentFrameId: FrameId = 1;

	pub static CanceledLocks: Vec<(VaultId, Balance)> = Vec::new();

	pub static ChargeFee: bool = false;
	pub static FailReturnSecuritization: bool = false;

	pub static VaultViewOfCosignPendingLocks: BTreeMap<VaultId,  BTreeSet<BitcoinLockId>> = BTreeMap::new();
	pub static VaultViewOfOrphanedUtxoCosigns: BTreeMap<VaultId,  BTreeMap<u64, u32>> = BTreeMap::new();
	pub const TicksPerBitcoinBlock: u64 = 10;
	pub static TicksPerFrame: Tick = 1440;
	pub static CurrentTick: Tick = 1;
	pub static DidStartNewFrame: bool = true;
	pub static UseRealBitcoinVerifier: bool = false;
	pub static UseRealBitcoinUtxoTracker: bool = false;
	pub static MinimumRatchetPercent: Percent = Percent::from_percent(10);
	pub static MaxPendingMintsPerUtxo: u32 = 50;
	pub static MaxPendingMintPayoutWindowSize: u32 = 1_000;
	pub static BitcoinMintPayoutPercentPerFrame: Percent = Percent::from_percent(10);
	pub static AccountBitcoinChanges: Vec<(u64, Balance, bool)> = Vec::new();
}

pub struct StaticMiningFrameProvider;
impl MiningFrameTransitionProvider for StaticMiningFrameProvider {
	type Weights = ();

	fn is_new_frame_started() -> Option<FrameId> {
		None
	}

	fn get_current_frame_id() -> FrameId {
		CurrentFrameId::get()
	}
}

impl MiningFrameProvider for StaticMiningFrameProvider {
	fn get_next_frame_tick() -> Tick {
		CurrentTick::get().saturating_add(1)
	}

	fn is_seat_bidding_started() -> bool {
		true
	}

	fn get_tick_range_for_frame(_frame_id: FrameId) -> Option<(Tick, Tick)> {
		Some((0, CurrentTick::get()))
	}
}

pub struct StaticBlockRewardAccountsProvider;
impl BlockRewardAccountsProvider<u64> for StaticBlockRewardAccountsProvider {
	type Weights = ();

	fn get_block_rewards_account(_author: &u64) -> Option<(u64, FrameId)> {
		None
	}

	fn get_mint_rewards_accounts() -> Vec<(u64, FrameId)> {
		Vec::new()
	}

	fn is_compute_block_eligible_for_rewards() -> bool {
		false
	}
}

pub struct MockOperationalAccounts;
impl OperationalAccountsHook<u64, Balance> for MockOperationalAccounts {
	type Weights = ();
	fn account_bitcoin_amount_changed(account_id: &u64, amount: Balance, is_increase: bool) {
		AccountBitcoinChanges::mutate(|changes| changes.push((*account_id, amount, is_increase)));
	}
}

pub struct StaticPriceProvider;
impl PriceProvider<Balance> for StaticPriceProvider {
	type Weights = ();

	fn get_latest_btc_price_in_usd() -> Option<FixedU128> {
		BitcoinPriceInUsd::get()
	}
	fn get_latest_argon_price_in_usd() -> Option<FixedU128> {
		ArgonPriceInUsd::get()
	}
	fn get_argonot_price_in_usd() -> Option<FixedU128> {
		ArgonPriceInUsd::get()
	}
	fn get_target_argon_price_in_usd() -> Option<FixedU128> {
		ArgonTargetPriceInUsd::get()
	}
	fn get_argon_cpi() -> Option<ArgonCPI> {
		let ratio = ArgonTargetPriceInUsd::get()? / ArgonPriceInUsd::get()?;
		let ratio_as_cpi = ArgonCPI::from_inner(ratio.into_inner() as i128);
		Some(ratio_as_cpi - One::one())
	}
	fn get_redemption_r_value() -> Option<FixedU128> {
		Some(ArgonPriceInUsd::get()? / ArgonTargetPriceInUsd::get()?)
	}
	fn get_circulation() -> Balance {
		1000
	}
	fn get_average_cpi_for_ticks(_tick_range: (Tick, Tick)) -> ArgonCPI {
		Self::get_argon_cpi().unwrap_or_default()
	}
}

// Keep mock Vault accounting inside FRAME's storage rollback boundary.
impl DefaultVault {
	pub fn mutate<R>(change: impl FnOnce(&mut Vault<u64, Balance>) -> R) -> R {
		let mut vault = Self::get();
		let result = change(&mut vault);
		Self::set(&vault);
		result
	}
}

pub struct StaticVaultProvider;

impl BitcoinVaultProvider for StaticVaultProvider {
	type Weights = ();
	type Balance = Balance;
	type AccountId = u64;

	fn is_owner(vault_id: VaultId, account_id: &Self::AccountId) -> bool {
		if vault_id == 1 {
			return DefaultVault::get().operator_account_id == *account_id;
		}
		false
	}

	fn get_vault_operator(vault_id: VaultId) -> Option<Self::AccountId> {
		if vault_id == 1 {
			return Some(DefaultVault::get().operator_account_id);
		}
		None
	}

	fn get_vault_delegate(vault_id: VaultId) -> Option<Self::AccountId> {
		if vault_id == 1 {
			return DefaultVault::get().delegate_account_id;
		}
		None
	}

	fn get_vault_id(account_id: &Self::AccountId) -> Option<VaultId> {
		if DefaultVault::get().operator_account_id == *account_id {
			return Some(1);
		}
		None
	}

	fn get_locked_securitization(vault_id: VaultId) -> Option<Self::Balance> {
		(vault_id == 1).then(|| DefaultVault::get().securitization_locked)
	}

	fn get_registration_vault_data(
		account_id: &Self::AccountId,
	) -> Option<argon_primitives::vault::RegistrationVaultData<Self::Balance>> {
		Self::get_vault_id(account_id).map(|vault_id| {
			let vault = DefaultVault::get();
			argon_primitives::vault::RegistrationVaultData {
				vault_id,
				activated_securitization: vault.get_activated_securitization(),
				securitization: vault.securitization,
			}
		})
	}

	fn get_committed_securitization(
		account_id: &Self::AccountId,
		_min_frames_remaining: FrameId,
	) -> Option<Self::Balance> {
		Self::get_vault_id(account_id).map(|_| {
			let vault = DefaultVault::get();
			vault.get_activated_securitization().saturating_add(vault.get_relock_capacity())
		})
	}

	fn get_held_argonots(account_id: &Self::AccountId) -> Option<Self::Balance> {
		Self::get_vault_id(account_id).map(|_| Default::default())
	}

	fn encumber_argonots(
		_account_id: &Self::AccountId,
		_amount: Self::Balance,
	) -> Result<(), argon_primitives::vault::VaultError> {
		Ok(())
	}

	fn release_encumbered_argonots(
		_account_id: &Self::AccountId,
		_amount: Self::Balance,
	) -> Result<(), argon_primitives::vault::VaultError> {
		Ok(())
	}

	fn burn_encumbered_argonots(
		_account_id: &Self::AccountId,
		_amount: Self::Balance,
	) -> Result<(), argon_primitives::vault::VaultError> {
		Ok(())
	}

	fn reserve_securitization(
		_vault_id: VaultId,
		locker: &Self::AccountId,
		securitization: &CosignerGuarantee<Balance>,
		request: ReserveSecuritizationRequest<Self::Balance>,
	) -> Result<(Self::Balance, Self::Balance), VaultError> {
		let ReserveSecuritizationRequest {
			fee_discount,
			lock_expiration,
			securitization_space_to_unreserve,
			..
		} = request;
		let is_operator = DefaultVault::get().operator_account_id == *locker;
		let may_use_flexible_space = !is_operator;
		DefaultVault::mutate(|vault| {
			vault
				.reserved_securitization_space
				.saturating_reduce(securitization_space_to_unreserve);
			vault.reserve_securitization(securitization, may_use_flexible_space, lock_expiration)
		})?;
		let terms = DefaultVault::get().terms.clone();
		let total_fee = terms
			.bitcoin_annual_percent_rate
			.saturating_mul_int(securitization.guaranteed_microgons)
			.saturating_add(terms.bitcoin_base_fee);
		let fee_discount = if is_operator { total_fee } else { fee_discount.min(total_fee) };
		if ChargeFee::get() {
			Balances::burn_from(
				locker,
				total_fee.saturating_sub(fee_discount),
				Preservation::Expendable,
				Precision::Exact,
				Fortitude::Force,
			)
			.map_err(|_| VaultError::InsufficientFunds)?;
		}
		Ok((total_fee, fee_discount))
	}

	fn resecuritize(
		_vault_id: VaultId,
		locker: &Self::AccountId,
		current: &CosignerGuarantee<Balance>,
		replacement: &mut CosignerGuarantee<Balance>,
		funded_satoshis: Satoshis,
		request: ReserveSecuritizationRequest<Balance>,
	) -> Result<(Self::Balance, Self::Balance), VaultError> {
		let mut vault = DefaultVault::get();
		let is_operator = vault.operator_account_id == *locker;
		let current_microgons = current.guaranteed_microgons;
		let additional_microgons =
			replacement.guaranteed_microgons.saturating_sub(current_microgons);
		let total_fee = if additional_microgons.is_zero() {
			Balance::zero()
		} else {
			vault
				.terms
				.bitcoin_annual_percent_rate
				.saturating_mul(request.remaining_term)
				.saturating_mul_int(additional_microgons)
				.saturating_add(vault.terms.bitcoin_base_fee)
		};
		let fee_discount =
			if is_operator { total_fee } else { request.fee_discount.min(total_fee) };

		vault
			.reserved_securitization_space
			.saturating_reduce(request.securitization_space_to_unreserve);

		vault.unwind_bitcoin_lock_securitization(
			current,
			current.unactivated_securitization(funded_satoshis),
			request.lock_expiration,
			request.is_flexible,
		)?;

		if replacement.basis.satoshis > 0 {
			vault.extend_lock(
				replacement,
				request.lock_expiration,
				request.is_flexible,
				!is_operator,
			)?;
		}

		let unactivated = replacement.unactivated_securitization(funded_satoshis);
		vault.securitization_pending_activation = vault
			.securitization_pending_activation
			.checked_add(unactivated)
			.ok_or(VaultError::InternalError)?;
		vault.securitized_satoshis = vault
			.securitized_satoshis
			.checked_sub(current.securitized_satoshis(funded_satoshis))
			.and_then(|sats| sats.checked_add(replacement.securitized_satoshis(funded_satoshis)))
			.ok_or(VaultError::InternalError)?;
		if request.is_flexible {
			vault.flexible_securitization_locked = vault
				.flexible_securitization_locked
				.checked_sub(unactivated)
				.ok_or(VaultError::InternalError)?;
		}
		ensure!(vault.securitized_satoshis <= vault.total_satoshis, VaultError::InternalError);

		if ChargeFee::get() && !is_operator {
			Balances::burn_from(
				locker,
				total_fee.saturating_sub(fee_discount),
				Preservation::Expendable,
				Precision::Exact,
				Fortitude::Force,
			)
			.map_err(|_| VaultError::InsufficientFunds)?;
		}
		DefaultVault::set(&vault);
		Ok((total_fee, fee_discount))
	}

	fn extend_securitization_hold(
		_vault_id: VaultId,
		guarantees: &[CosignerGuarantee<Balance>],
		previous_expiration: BitcoinHeight,
		expiration: BitcoinHeight,
	) -> Result<(), VaultError> {
		DefaultVault::mutate(|vault| {
			vault.extend_securitization_hold(guarantees, previous_expiration, expiration)
		})
	}

	fn shrink_securitization(
		vault_id: VaultId,
		released: &CosignerGuarantee<Balance>,
		lock_expiration: BitcoinHeight,
		release_unused_immediately: bool,
	) -> Result<(), VaultError> {
		if FailReturnSecuritization::get() {
			return Err(VaultError::InternalError);
		}
		let amount = released.guaranteed_microgons;
		let held = if release_unused_immediately {
			released.fund_hold_extensions.values().sum()
		} else {
			amount
		};
		DefaultVault::mutate(|vault| {
			ensure!(held <= amount, VaultError::InternalError);
			ensure!(amount <= vault.securitization_pending_activation, VaultError::InternalError);
			vault.update_locked_commitments(
				released,
				lock_expiration,
				Balance::zero(),
				amount,
				false,
			)?;
			vault.securitization_pending_activation.saturating_reduce(held);
			vault.schedule_release(
				held,
				released.fund_hold_extensions.iter().map(|(height, amount)| (*height, *amount)),
				lock_expiration,
				false,
			)?;
			vault.release_unactivated_securitization(amount.saturating_sub(held))
		})?;
		CanceledLocks::mutate(|locks| locks.push((vault_id, amount)));
		Ok(())
	}

	fn release_bitcoin_lock_securitization(
		_vault_id: VaultId,
		current_securitization: &CosignerGuarantee<Self::Balance>,
		lock_funded_satoshis: Satoshis,
		lock_expiration: BitcoinHeight,
		is_flexible: bool,
	) -> Result<(), VaultError> {
		DefaultVault::mutate(|vault| {
			vault.release_bitcoin_lock_securitization(
				current_securitization,
				lock_funded_satoshis,
				lock_expiration,
				is_flexible,
			)
		})?;
		Ok(())
	}

	fn compensate_lost_bitcoin(
		_vault_id: VaultId,
		_beneficiary: &Self::AccountId,
		securitization: &CosignerGuarantee<Self::Balance>,
		satoshis: Satoshis,
		lock_expiration: BitcoinHeight,
		is_flexible: bool,
		redemption_amount: Self::Balance,
	) -> Result<LostBitcoinCompensation<Self::Balance>, VaultError> {
		let compensation_amount =
			redemption_amount.min(securitization.securitization_for_satoshis(satoshis));
		let result = DefaultVault::mutate(|a| {
			a.burn(&[(securitization, satoshis)], compensation_amount, lock_expiration, is_flexible)
		})?;
		Ok(LostBitcoinCompensation { to_beneficiary: result.burned_amount, burned: 0 })
	}

	fn burn(
		_vault_id: VaultId,
		guarantees: &[(&CosignerGuarantee<Self::Balance>, Satoshis)],
		lock_expiration: BitcoinHeight,
		is_flexible: bool,
		redemption_amount: Self::Balance,
	) -> Result<Self::Balance, VaultError> {
		let result = DefaultVault::mutate(|a| {
			a.burn(guarantees, redemption_amount, lock_expiration, is_flexible)
		})?;
		Ok(result.burned_amount)
	}

	fn create_utxo_script_pubkey(
		_vault_id: VaultId,
		_owner_pubkey: CompressedBitcoinPubkey,
		_vault_claim_height: BitcoinHeight,
		_open_claim_height: BitcoinHeight,
		_current_height: BitcoinHeight,
	) -> Result<(BitcoinXPub, BitcoinXPub, BitcoinCosignScriptPubkey), VaultError> {
		Ok((
			BitcoinXPub {
				public_key: DefaultVaultBitcoinPubkey::get().into(),
				chain_code: [0; 32],
				depth: 0,
				parent_fingerprint: [0; 4],
				child_number: 0,
				network: NetworkKind::Test,
			},
			BitcoinXPub {
				public_key: DefaultVaultReclaimBitcoinPubkey::get().into(),
				chain_code: [0; 32],
				depth: 0,
				parent_fingerprint: [0; 4],
				child_number: 1,
				network: NetworkKind::Test,
			},
			BitcoinCosignScriptPubkey::P2WSH { wscript_hash: H256::from([0; 32]) },
		))
	}

	fn update_pending_cosign(
		vault_id: VaultId,
		_collect_due_frame: FrameId,
		request: CosignRequest<Self::AccountId>,
		should_remove: bool,
	) {
		match request {
			CosignRequest::Lock(lock_id) => {
				VaultViewOfCosignPendingLocks::mutate(|pending| {
					let entries = pending.entry(vault_id).or_default();
					if should_remove {
						entries.remove(&lock_id);
					} else {
						entries.insert(lock_id);
					}
				});
			},
			CosignRequest::Orphan { owner, .. } => {
				VaultViewOfOrphanedUtxoCosigns::mutate(|pending| {
					let entries = pending.entry(vault_id).or_default();
					let count = entries.entry(owner).or_default();
					if should_remove {
						*count = count.saturating_sub(1);
					} else {
						*count = count.saturating_add(1);
					}
					if *count == 0 {
						entries.remove(&owner);
					}
					if entries.is_empty() {
						pending.remove(&vault_id);
					}
				});
			},
		}
	}

	fn record_bitcoin_lock_funding(
		_vault_id: VaultId,
		before: BitcoinLockFunding<Self::Balance>,
		after: BitcoinLockFunding<Self::Balance>,
	) -> Result<(), VaultError> {
		DefaultVault::mutate(|vault| vault.record_bitcoin_lock_funding(before, after))
	}

	fn set_bitcoin_lock_flexible(
		_vault_id: VaultId,
		activated_securitization: Self::Balance,
		is_flexible: bool,
	) -> Result<(), VaultError> {
		DefaultVault::mutate(|vault| {
			vault.set_bitcoin_lock_flexible(activated_securitization, is_flexible)
		})
	}
}

pub struct StaticBitcoinVerifier;
impl BitcoinVerifier<Test> for StaticBitcoinVerifier {
	fn verify_signatures(
		utxo_releaseer: CosignReleaser,
		pubkey: CompressedBitcoinPubkey,
		signatures: &[BitcoinSignature],
	) -> Result<bool, DispatchError> {
		if UseRealBitcoinVerifier::get() {
			return utxo_releaseer.verify_signatures_raw(pubkey, signatures).map_err(|e| {
				match e {
					argon_bitcoin::Error::InvalidCompressPubkeyBytes =>
						pallet_bitcoin_locks::Error::<Test>::BitcoinPubkeyUnableToBeDecoded,
					argon_bitcoin::Error::InvalidSignatureBytes =>
						pallet_bitcoin_locks::Error::<Test>::BitcoinSignatureUnableToBeDecoded,
					_ => pallet_bitcoin_locks::Error::<Test>::BitcoinInvalidCosignature,
				}
				.into()
			});
		}
		Ok(true)
	}
}

pub struct StaticBitcoinUtxoTracker;
impl BitcoinUtxoTracker for StaticBitcoinUtxoTracker {
	type Weights = ();
	fn get_confirmed_height() -> Option<BitcoinHeight> {
		Some(BitcoinBlockHeightChange::get().1)
	}

	fn get_synched_height() -> BitcoinHeight {
		pallet_bitcoin_utxos::SynchedBitcoinBlock::<Test>::get()
			.map(|block| block.block_height)
			.unwrap_or_else(|| BitcoinBlockHeightChange::get().1)
	}

	fn set_funding_utxos(lock_id: BitcoinLockId, utxo_refs: Vec<UtxoRef>) -> DispatchResult {
		if UseRealBitcoinUtxoTracker::get() {
			<BitcoinUtxos as BitcoinUtxoTracker>::set_funding_utxos(lock_id, utxo_refs)?;
		}
		Ok(())
	}

	fn ignore_orphaned_utxo(utxo_ref: UtxoRef) -> DispatchResult {
		if UseRealBitcoinUtxoTracker::get() {
			<BitcoinUtxos as BitcoinUtxoTracker>::ignore_orphaned_utxo(utxo_ref)?;
		}
		Ok(())
	}

	fn unwatch_utxo(lock_id: BitcoinLockId, utxo_ref: &UtxoRef) {
		if UseRealBitcoinUtxoTracker::get() {
			<BitcoinUtxos as BitcoinUtxoTracker>::unwatch_utxo(lock_id, utxo_ref);
		}
	}

	fn watch_for_utxo(
		lock_id: BitcoinLockId,
		script_pubkey: BitcoinCosignScriptPubkey,
	) -> Result<(), DispatchError> {
		if UseRealBitcoinUtxoTracker::get() {
			<BitcoinUtxos as BitcoinUtxoTracker>::watch_for_utxo(lock_id, script_pubkey)?;
		}
		WatchedUtxosById::mutate(|watched_utxos| {
			watched_utxos.insert(lock_id, script_pubkey);
		});
		Ok(())
	}

	fn unwatch(lock_id: BitcoinLockId) {
		if UseRealBitcoinUtxoTracker::get() {
			<BitcoinUtxos as BitcoinUtxoTracker>::unwatch(lock_id);
		}
		WatchedUtxosById::mutate(|watched_utxos| {
			watched_utxos.remove(&lock_id);
		});
	}
}

impl pallet_bitcoin_utxos::Config for Test {
	type WeightInfo = ();
	type MaxUtxosPerLock = ConstU32<10>;
	type MaxIgnoredUtxos = ConstU32<10>;
	type EventHandler = BitcoinLocks;
	type MinimumSatoshisPerUtxo = MinimumLockSatoshis;
}

pub(crate) fn set_bitcoin_height(height: BitcoinHeight) {
	BitcoinBlockHeightChange::set((height, height));
}

impl pallet_bitcoin_locks::Config for Test {
	type PositionProvider = MockTreasuryPositionProvider;
	type WeightInfo = crate::weights::WithProviderWeights<Test, ()>;
	type Balance = Balance;
	type FissionsProvider = BitcoinFissions;
	type Currency = Balances;
	type RuntimeHoldReason = RuntimeHoldReason;
	type BitcoinUtxoTracker = StaticBitcoinUtxoTracker;
	type PriceProvider = StaticPriceProvider;
	type BitcoinSignatureVerifier = StaticBitcoinVerifier;
	type FeeCouponSigner = polkadot_sdk::sp_runtime::testing::UintAuthorityId;
	type FeeCouponSignature = polkadot_sdk::sp_runtime::testing::TestSignature;
	type GetBitcoinNetwork = GetBitcoinNetwork;
	type VaultProvider = StaticVaultProvider;
	type TicksPerFrame = TicksPerFrame;
	type MaxConcurrentlyReleasingLocks = MaxConcurrentlyReleasingLocks;
	type LockDurationBlocks = LockDurationBlocks;
	type RolloverHeightToleranceBlocks = ConstU64<6>;
	type RolloverRequestLifetimeBlocks = ConstU64<144>;
	type SecuritizationHoldBlocks = SecuritizationHoldBlocks;
	type MaxUtxosPerLock = ConstU32<10>;
	type LockReclamationBlocks = LockReclamationBlocks;
	type LockReleaseCosignDeadlineFrames = LockReleaseCosignDeadlineFrames;
	type OrphanedUtxoReleaseExpiryFrames = OrphanedUtxoReleaseExpiryFrames;
	type BitcoinBlockHeightChange = BitcoinBlockHeightChange;
	type MaxConcurrentlyExpiringLocks = ConstU32<100>;
	type CurrentFrameId = CurrentFrameId;
	type TicksPerBitcoinBlock = TicksPerBitcoinBlock;
	type CurrentTick = CurrentTick;
	type MaxBtcPriceTickAge = ConstU32<10>;
	type DidStartNewFrame = DidStartNewFrame;
}

impl pallet_bitcoin_fissions::Config for Test {
	type FeeCoupon = crate::FeeCoupon<Self>;
	type PositionProvider = MockTreasuryPositionProvider;
	type WeightInfo = pallet_bitcoin_fissions::WithProviderWeights<Test, ()>;
	type Balance = Balance;
	type LockProvider = BitcoinLocks;
	type Minting = Mint;
	type OperationalAccountsHook = MockOperationalAccounts;
	type Currency = Balances;
	type LiquidRepaymentProvider = ();
	type MaxFissionsPerLock = ConstU32<10>;
	type MaxExpectedFissionsPerLiquid = ConstU32<50>;
	type MinimumRatchetPercent = MinimumRatchetPercent;
	type MiningFrameTransitionProvider = StaticMiningFrameProvider;
	type TickProvider = CurrentTick;
	type TimeProvider = CurrentTick;
	type CrosschainGatewayProvider = Test;
	type RValueHistoryFrames = ConstU32<30>;
	type MaxRValueHistoryPrunesPerBlock = ConstU32<16>;
}

impl pallet_mint::Config for Test {
	type AccountCommitments = ();
	type MaxBelowTargetBitcoinMintWeightPerBlock = ();
	type PositionProvider = MockTreasuryPositionProvider;
	type WeightInfo = ();
	type Currency = Balances;
	type Balance = Balance;
	type MaxPendingMintsPerUtxo = MaxPendingMintsPerUtxo;
	type MaxPendingMintPayoutWindowSize = MaxPendingMintPayoutWindowSize;
	type PriceProvider = StaticPriceProvider;
	type BlockRewardAccountsProvider = StaticBlockRewardAccountsProvider;
	type MaxMintHistoryToMaintain = ConstU32<10>;
	type MaxPossibleMiners = ConstU32<100>;
	type MiningFrameProvider = StaticMiningFrameProvider;
	type BitcoinMintPayoutPercentPerFrame = BitcoinMintPayoutPercentPerFrame;
}

// Build genesis storage according to the mock runtime.
pub fn new_test_ext() -> TestState {
	TicksPerFrame::set(1440);
	FailReturnSecuritization::set(false);
	UseRealBitcoinVerifier::set(false);
	UseRealBitcoinUtxoTracker::set(false);
	AccountBitcoinChanges::set(Vec::new());
	new_test_with_genesis::<Test>(|t: &mut Storage| {
		pallet_bitcoin_locks::GenesisConfig::<Test> {
			minimum_bitcoin_lock_satoshis: MinimumLockSatoshis::get(),
			_phantom: Default::default(),
		}
		.assimilate_storage(t)
		.unwrap();
	})
}

pub(crate) fn funding_received(lock_id: BitcoinLockId, satoshis: Satoshis) -> DispatchResult {
	let lock = LocksById::<Test>::get(lock_id);
	let utxo_ref = lock
		.as_ref()
		.and_then(|lock| lock.funding_utxos.keys().next().cloned())
		.unwrap_or(UtxoRef { txid: H256Le([0; 32]), output_index: 0 });
	let bitcoin_height = lock.map(|lock| lock.created_at_height).unwrap_or_default();
	<BitcoinLocks as BitcoinUtxoEvents<u64>>::utxo_detected(
		lock_id,
		utxo_ref,
		satoshis,
		bitcoin_height,
	)
	.map(|_| ())
}

/// Establish a funded Lock with real owner keys for rollover lifecycle tests.
pub(crate) fn rollover_lock() -> bitcoin::PrivateKey {
	System::set_block_number(1);
	set_bitcoin_height(12);
	UseRealBitcoinVerifier::set(true);
	let private_key = bitcoin::PrivateKey::generate(bitcoin::Network::Regtest);
	let secp = bitcoin::secp256k1::Secp256k1::new();
	set_argons(2, 2_000_000);
	assert_ok!(BitcoinLocks::create_receive_address(
		RuntimeOrigin::signed(2),
		1,
		argon_primitives::bitcoin::SATOSHIS_PER_BITCOIN,
		private_key.public_key(&secp).into(),
		None,
	));
	assert_ok!(funding_received(1, argon_primitives::bitcoin::SATOSHIS_PER_BITCOIN));
	BitcoinLocks::on_finalize(1);
	set_bitcoin_height(24);
	private_key
}

/// Sign the actual all-input rollover using the same Bitcoin builder as ordinary releases.
pub(crate) fn rollover_signatures(
	lock_id: BitcoinLockId,
	vault_claim_height: BitcoinHeight,
	bitcoin_network_fee: Satoshis,
	private_key: bitcoin::PrivateKey,
) -> (H256Le, BoundedVec<BitcoinSignature, ConstU32<10>>) {
	let lock = LocksById::<Test>::get(lock_id).unwrap();
	let created_at_height = crate::LockRolloverAcceptancesById::<Test>::get(lock_id)
		.and_then(|entry| LocksById::<Test>::get(entry.request.successor_lock_id))
		.map(|successor| successor.created_at_height)
		.unwrap_or(BitcoinBlockHeightChange::get().1);
	let script = argon_bitcoin::CosignScript::new(
		argon_bitcoin::CosignScriptArgs {
			vault_pubkey: lock.vault_pubkey,
			vault_claim_pubkey: lock.vault_claim_pubkey,
			owner_pubkey: lock.owner_pubkey,
			vault_claim_height,
			open_claim_height: vault_claim_height + LockReclamationBlocks::get(),
			created_at_height,
		},
		GetBitcoinNetwork::get().into(),
	)
	.unwrap();
	let mut releaser = BitcoinLocks::create_rollover_releaser(
		&lock,
		script.get_script_pubkey(),
		bitcoin_network_fee,
	)
	.unwrap();
	let transaction_id = releaser.psbt.unsigned_tx.compute_txid().into();
	let signatures = releaser
		.sign(private_key)
		.unwrap()
		.into_iter()
		.map(|(signature, _)| signature.try_into().unwrap())
		.collect::<Vec<_>>()
		.try_into()
		.unwrap();
	(transaction_id, signatures)
}

parameter_types! { pub static LastGatewayState: Option<GatewayState<u128>> = None;
pub HistoryTicker: Ticker = Ticker::new(1_000, 2); }

impl CrosschainGatewayProvider<u128> for Test {
	type Weights = ();

	fn last_state_by_chain(_source_chain: SourceChain) -> Option<GatewayState<u128>> {
		LastGatewayState::get()
	}
}

impl TickProvider<Block> for CurrentTick {
	type Weights = ();
	fn current_tick() -> Tick {
		CurrentTick::get()
	}
	fn previous_tick() -> Tick {
		CurrentTick::get().saturating_sub(1)
	}
	fn elapsed_ticks() -> Tick {
		CurrentTick::get()
	}
	fn voting_schedule() -> VotingSchedule {
		VotingSchedule::from_runtime_current_tick(CurrentTick::get())
	}
	fn ticker() -> Ticker {
		HistoryTicker::get()
	}
	fn blocks_at_tick(_tick: Tick) -> Vec<H256> {
		Vec::new()
	}
}

impl UnixTime for CurrentTick {
	fn now() -> Duration {
		Duration::from_millis(CurrentTick::get() * HistoryTicker::get().tick_duration_millis)
	}
}

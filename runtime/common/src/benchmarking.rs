//! Benchmark-only runtime stubs and helpers.
pub use pallet_prelude::benchmarking::BenchmarkAccountCommitmentsProvider;

use alloc::{vec, vec::Vec};
use core::{hint::black_box, marker::PhantomData};
use polkadot_sdk::{
	frame_benchmarking::account,
	sp_core::{H160, H256},
	sp_runtime::{
		traits::{AtLeast32BitUnsigned, Get, SaturatedConversion},
		ArithmeticError, DispatchError, FixedU128,
	},
};

use argon_primitives::{
	bitcoin::{
		BitcoinCosignScriptPubkey, BitcoinHeight, BitcoinLockId, BitcoinXPub,
		CompressedBitcoinPubkey, FissionId, LiquidId, LiquidRepayPrices, Satoshis,
	},
	block_seal::FrameId,
	ethereum::{
		EthereumAccountStorageWitnessRef, EthereumBlockNumber, EthereumExecutionBlockProof,
		EthereumProofBlock, EthereumReceiptLogProofBatch, EthereumVerifyError,
	},
	prelude::Tick,
	treasury::{
		BondLotId, StabilizerPoolFrameClaim, StabilizerPoolRewardProvider, TreasuryPositionProvider,
	},
	vault::{
		BitcoinLockFunding, BitcoinSecuritizationBasis, BitcoinVaultProvider, CosignRequest,
		CosignerGuarantee, LostBitcoinCompensation, RegistrationVaultData,
		ReserveSecuritizationRequest, VaultError,
	},
	AccountSecurityProvider, AccountTransferTotals, Balance, BitcoinFissionLockError,
	BitcoinFissionLockProvider, BitcoinFissionMinting, BitcoinFissionsProvider,
	CrosschainTransferProvider, EthereumVerifyProvider, MiningSlotProvider, Moment,
	OperationalAccountProvider, RValueHighWaterMark, StabilizerPoolPriceSource,
	StabilizerPoolPriceSourceProvider, TreasuryPoolProvider, UniswapPoolIdentity, VaultId,
};
use pallet_bitcoin_locks::BitcoinVerifier;
pub use pallet_prelude::benchmarking::{
	benchmark_operational_accounts_provider_state, benchmark_operational_rewards_provider_state,
	reset_benchmark_bitcoin_utxo_tracker_state, reset_benchmark_bitcoin_vault_provider_state,
	reset_benchmark_mining_clock, reset_benchmark_operational_rewards_provider_state,
	reset_benchmark_price_provider_state, set_benchmark_bitcoin_utxo_tracker_state,
	set_benchmark_bitcoin_vault_provider_state, set_benchmark_mining_clock,
	set_benchmark_operational_accounts_provider_state,
	set_benchmark_operational_rewards_provider_state, set_benchmark_price_provider_state,
	BenchmarkAuthorityProvider, BenchmarkBitcoinBlockHeightChange,
	BenchmarkBitcoinFissionsProvider, BenchmarkBitcoinNetwork, BenchmarkBitcoinUtxoTracker,
	BenchmarkBitcoinUtxoTrackerState, BenchmarkBitcoinVaultProvider,
	BenchmarkBitcoinVaultProviderState, BenchmarkBlockRewardAccountsProvider,
	BenchmarkBlockSealerProvider, BenchmarkCrosschainGatewayProvider, BenchmarkCurrentFrameId,
	BenchmarkCurrentTick, BenchmarkDidStartNewFrame, BenchmarkMiningClock, BenchmarkNotaryProvider,
	BenchmarkNotebookProvider, BenchmarkOperationalAccountsProviderState,
	BenchmarkOperationalRewardsPayer, BenchmarkOperationalRewardsProvider,
	BenchmarkOperationalRewardsProviderState, BenchmarkPriceProvider, BenchmarkPriceProviderState,
	BenchmarkTickProvider, BenchmarkTreasuryPositionProvider, BenchmarkTreasuryRewardProvider,
	BenchmarkVaultEarningsProvider,
};
use pallet_prelude::DispatchResult;

pub struct BenchmarkStabilizerPoolPriceSource;
impl StabilizerPoolPriceSourceProvider for BenchmarkStabilizerPoolPriceSource {
	type Weights = ();

	fn price_source() -> Option<StabilizerPoolPriceSource> {
		Some(StabilizerPoolPriceSource {
			revision: 1,
			pool: UniswapPoolIdentity {
				chain_id: 1,
				pool_manager: H160::repeat_byte(1),
				pool_id: H256::repeat_byte(2),
			},
			argon_is_token0: true,
		})
	}
}

pub struct BenchmarkStabilizerPoolRewards;
impl StabilizerPoolRewardProvider for BenchmarkStabilizerPoolRewards {
	type Weights = ();

	fn finalize_frame_rewards(_: FrameId, eligible_value: Balance) {
		// Keep source valuation in the benchmark even though this provider has no storage.
		black_box(eligible_value);
	}

	fn frame_reward_rate(_: FrameId) -> Option<FixedU128> {
		Some(FixedU128::from_u32(1))
	}

	fn claim_rewards(frames: &[StabilizerPoolFrameClaim]) -> Result<Balance, DispatchError> {
		frames.iter().try_fold(0u128, |sum, frame| {
			sum.checked_add(frame.amount)
				.ok_or(DispatchError::Arithmetic(ArithmeticError::Overflow))
		})
	}
}

pub struct BenchmarkBitcoinSignatureVerifier;
impl<T: pallet_bitcoin_locks::Config> BitcoinVerifier<T> for BenchmarkBitcoinSignatureVerifier {}

pub struct BenchmarkBitcoinFissionLockProvider<AccountId, Balance, FeeCoupon>(
	PhantomData<(AccountId, Balance, FeeCoupon)>,
);
impl<AccountId, Balance, FeeCoupon> BitcoinFissionLockProvider<AccountId, Balance>
	for BenchmarkBitcoinFissionLockProvider<AccountId, Balance, FeeCoupon>
where
	Balance: codec::Codec + codec::MaxEncodedLen + Copy + Default + AtLeast32BitUnsigned,
{
	type Weights = ();
	type FeeCoupon = FeeCoupon;

	fn fission_satoshis(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
		satoshis: Satoshis,
		microgons_at_target_per_btc: Balance,
		_fee_coupon: Option<Self::FeeCoupon>,
	) -> Result<(Balance, Tick, CosignerGuarantee<Balance>), BitcoinFissionLockError> {
		let amount = Self::calculate_liquidity_promised(satoshis, microgons_at_target_per_btc)?;
		Ok((
			amount,
			0,
			CosignerGuarantee {
				basis: BitcoinSecuritizationBasis {
					satoshis,
					microgons_at_target_per_btc,
					tick: 0,
				},
				guaranteed_microgons: amount,
				fund_hold_extensions: Default::default(),
			},
		))
	}

	fn update_fission_guarantee(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
		_satoshis: Satoshis,
		_guarantee: &mut CosignerGuarantee<Balance>,
		_microgons_at_target_per_btc: Balance,
		minimum_last_ratchet_price_tick: Tick,
		_fee_coupon: Option<Self::FeeCoupon>,
	) -> Result<Tick, BitcoinFissionLockError> {
		Ok(minimum_last_ratchet_price_tick)
	}

	fn calculate_liquidity_promised(
		satoshis: Satoshis,
		microgons_at_target_per_btc: Balance,
	) -> Result<Balance, BitcoinFissionLockError> {
		Ok(BitcoinSecuritizationBasis { satoshis, microgons_at_target_per_btc, tick: 0 }
			.btc_value_in_microgons())
	}

	fn can_repay_before_expiry(_: BitcoinLockId, _: FrameId) -> bool {
		true
	}

	fn get_lock_expiration(
		lock_id: BitcoinLockId,
	) -> Result<BitcoinHeight, BitcoinFissionLockError> {
		Ok(lock_id)
	}
	fn calculate_redemption_amount(
		satoshis: Satoshis,
		microgons_at_target_per_btc: Balance,
		requested_microgons_at_target_per_btc: Option<Balance>,
	) -> Result<Balance, BitcoinFissionLockError> {
		let microgons_at_target_per_btc = requested_microgons_at_target_per_btc
			.unwrap_or(microgons_at_target_per_btc)
			.min(microgons_at_target_per_btc);
		Ok(BitcoinSecuritizationBasis { satoshis, microgons_at_target_per_btc, tick: 0 }
			.btc_value_in_microgons())
	}

	fn fuse_satoshis(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
		_satoshis: Satoshis,
		_guarantee: CosignerGuarantee<Balance>,
	) -> Result<(), BitcoinFissionLockError> {
		Ok(())
	}
}

pub struct BenchmarkBitcoinFissionMinting<AccountId, Balance>(PhantomData<(AccountId, Balance)>);
impl<AccountId, Balance> BitcoinFissionMinting<AccountId, Balance>
	for BenchmarkBitcoinFissionMinting<AccountId, Balance>
where
	AccountId: codec::Codec,
	Balance: codec::Codec + Copy,
{
	type Weights = ();

	fn request_mint(
		_account_id: &AccountId,
		_fission_id: FissionId,
		_lock_id: BitcoinLockId,
		_amount: Balance,
	) -> DispatchResult {
		Ok(())
	}

	fn record_mint_repayment(_amount: Balance) {}
}

pub struct BenchmarkCrosschainTransferEthereumVerifier;

impl EthereumVerifyProvider for BenchmarkCrosschainTransferEthereumVerifier {
	type Weights = ();

	fn verify_receipt_logs<MaxProofBlocks, MaxReceiptLogs>(
		_proof_batch: &EthereumReceiptLogProofBatch<MaxProofBlocks, MaxReceiptLogs>,
	) -> Result<(), EthereumVerifyError>
	where
		MaxProofBlocks: Get<u32>,
		MaxReceiptLogs: Get<u32>,
	{
		Ok(())
	}

	fn verify_storage_at_block<'a>(
		block: &EthereumExecutionBlockProof,
		_accounts: impl IntoIterator<Item = (H160, EthereumAccountStorageWitnessRef<'a>)>,
	) -> Result<EthereumProofBlock, EthereumVerifyError> {
		Ok(EthereumProofBlock {
			hash: block.anchor_block_hash,
			number: Self::latest_execution_block_number().unwrap_or_default(),
			timestamp_millis: Self::latest_execution_block_timestamp().unwrap_or_default(),
		})
	}

	fn latest_execution_block_number() -> Option<EthereumBlockNumber> {
		Some(0)
	}

	fn latest_execution_block_timestamp() -> Option<Moment> {
		Some(0)
	}
}

pub struct BenchmarkOperationalAccountsVaultProvider<Balance, AccountId>(
	PhantomData<(Balance, AccountId)>,
);

impl<Balance, AccountId> BitcoinVaultProvider
	for BenchmarkOperationalAccountsVaultProvider<Balance, AccountId>
where
	Balance: codec::Codec
		+ Copy
		+ scale_info::TypeInfo
		+ codec::MaxEncodedLen
		+ Default
		+ AtLeast32BitUnsigned,
	AccountId: codec::Codec,
{
	type Weights = ();
	type Balance = Balance;
	type AccountId = AccountId;

	fn is_owner(_vault_id: VaultId, _account_id: &Self::AccountId) -> bool {
		false
	}

	fn get_vault_operator(_vault_id: VaultId) -> Option<Self::AccountId> {
		None
	}

	fn get_vault_delegate(_vault_id: VaultId) -> Option<Self::AccountId> {
		None
	}

	fn get_vault_id(_account_id: &Self::AccountId) -> Option<VaultId> {
		None
	}

	fn get_registration_vault_data(
		_account_id: &Self::AccountId,
	) -> Option<RegistrationVaultData<Self::Balance>> {
		let mut state = benchmark_operational_accounts_provider_state();
		state.call_counters.get_registration_vault_data =
			state.call_counters.get_registration_vault_data.saturating_add(1);
		let result = state.vault_registration_data.clone().map(|data| RegistrationVaultData {
			vault_id: data.vault_id,
			activated_securitization: data.activated_securitization.saturated_into(),
			securitization: data.securitization.saturated_into(),
		});
		set_benchmark_operational_accounts_provider_state(state);
		result
	}

	fn get_committed_securitization(
		_account_id: &Self::AccountId,
		_min_frames_remaining: FrameId,
	) -> Option<Self::Balance> {
		benchmark_operational_accounts_provider_state()
			.vault_registration_data
			.map(|data| data.activated_securitization.saturated_into())
	}

	fn get_held_argonots(account_id: &Self::AccountId) -> Option<Self::Balance> {
		Self::get_vault_id(account_id).map(|_| Balance::default())
	}

	fn encumber_argonots(
		_account_id: &Self::AccountId,
		_amount: Self::Balance,
	) -> Result<(), VaultError> {
		Ok(())
	}

	fn release_encumbered_argonots(
		_account_id: &Self::AccountId,
		_amount: Self::Balance,
	) -> Result<(), VaultError> {
		Ok(())
	}

	fn burn_encumbered_argonots(
		_account_id: &Self::AccountId,
		_amount: Self::Balance,
	) -> Result<(), VaultError> {
		Ok(())
	}

	fn account_became_operational(_vault_operator_account: &Self::AccountId) {
		let mut state = benchmark_operational_accounts_provider_state();
		state.call_counters.account_became_operational =
			state.call_counters.account_became_operational.saturating_add(1);
		set_benchmark_operational_accounts_provider_state(state);
	}

	fn record_bitcoin_lock_funding(
		_vault_id: VaultId,
		_before: BitcoinLockFunding<Self::Balance>,
		_after: BitcoinLockFunding<Self::Balance>,
	) -> Result<(), VaultError> {
		Err(VaultError::VaultNotFound)
	}

	fn set_bitcoin_lock_flexible(
		_vault_id: VaultId,
		_activated_securitization: Self::Balance,
		_is_flexible: bool,
	) -> Result<(), VaultError> {
		Err(VaultError::VaultNotFound)
	}

	fn reserve_securitization(
		_vault_id: VaultId,
		_locker: &Self::AccountId,
		_securitization: &CosignerGuarantee<Self::Balance>,
		_request: ReserveSecuritizationRequest<Self::Balance>,
	) -> Result<(Self::Balance, Self::Balance), VaultError> {
		Err(VaultError::VaultNotFound)
	}

	fn release_bitcoin_lock_securitization(
		_vault_id: VaultId,
		_securitization: &CosignerGuarantee<Self::Balance>,
		_funded_satoshis: Satoshis,
		_lock_expiration: BitcoinHeight,
		_is_flexible: bool,
	) -> Result<(), VaultError> {
		Err(VaultError::VaultNotFound)
	}

	fn burn(
		_vault_id: VaultId,
		_guarantees: &[(&CosignerGuarantee<Self::Balance>, Satoshis)],
		_lock_expiration: BitcoinHeight,
		_is_flexible: bool,
		_market_rate: Self::Balance,
	) -> Result<Self::Balance, VaultError> {
		Err(VaultError::VaultNotFound)
	}

	fn compensate_lost_bitcoin(
		_vault_id: VaultId,
		_beneficiary: &Self::AccountId,
		_securitization: &CosignerGuarantee<Self::Balance>,
		_funded_satoshis: Satoshis,
		_lock_expiration: BitcoinHeight,
		_is_flexible: bool,
		_market_rate: Self::Balance,
	) -> Result<LostBitcoinCompensation<Self::Balance>, VaultError> {
		Err(VaultError::VaultNotFound)
	}

	fn create_utxo_script_pubkey(
		_vault_id: VaultId,
		_owner_pubkey: CompressedBitcoinPubkey,
		_vault_claim_height: BitcoinHeight,
		_open_claim_height: BitcoinHeight,
		_current_height: BitcoinHeight,
	) -> Result<(BitcoinXPub, BitcoinXPub, BitcoinCosignScriptPubkey), VaultError> {
		Err(VaultError::VaultNotFound)
	}

	fn update_pending_cosign(
		_vault_id: VaultId,
		_collect_due_frame: FrameId,
		_request: CosignRequest<Self::AccountId>,
		_should_remove: bool,
	) {
	}
}

pub struct BenchmarkOperationalAccountsMiningSlotProvider<AccountId>(PhantomData<AccountId>);

impl<AccountId> MiningSlotProvider<AccountId>
	for BenchmarkOperationalAccountsMiningSlotProvider<AccountId>
{
	type Weights = ();

	fn has_outstanding_bids(_: &[AccountId]) -> bool {
		false
	}

	fn has_active_rewards_account_seat(_account_id: &AccountId) -> bool {
		let mut state = benchmark_operational_accounts_provider_state();
		state.call_counters.has_active_rewards_account_seat =
			state.call_counters.has_active_rewards_account_seat.saturating_add(1);
		let result = state.has_active_rewards_account_seat;
		set_benchmark_operational_accounts_provider_state(state);
		result
	}
}

pub struct BenchmarkOperationalAccountsBitcoinFissionsProvider<AccountId, Balance>(
	PhantomData<(AccountId, Balance)>,
);

impl<AccountId, Balance> BitcoinFissionsProvider<AccountId, Balance>
	for BenchmarkOperationalAccountsBitcoinFissionsProvider<AccountId, Balance>
where
	Balance: From<u128>,
{
	type Weights = ();

	fn get_account_fission_liquidity(_account_id: &AccountId) -> Balance {
		let mut state = benchmark_operational_accounts_provider_state();
		state.call_counters.get_account_fission_liquidity =
			state.call_counters.get_account_fission_liquidity.saturating_add(1);
		let result = state.account_bitcoin_amount.into();
		set_benchmark_operational_accounts_provider_state(state);
		result
	}
}

pub struct BenchmarkOperationalAccountProvider<AccountId>(PhantomData<AccountId>);

impl<AccountId> OperationalAccountProvider<AccountId>
	for BenchmarkOperationalAccountProvider<AccountId>
where
	AccountId: Clone + codec::Codec,
{
	fn upstream_vault(account: &AccountId) -> Option<(AccountId, VaultId)> {
		BenchmarkTreasuryPositionProvider::<AccountId, Balance>::upstream_position(account)
			.map(|position| (account.clone(), position.vault_id))
	}

	type Weights = ();

	fn is_eligible(_account_id: &AccountId) -> bool {
		let mut state = benchmark_operational_accounts_provider_state();
		state.call_counters.is_eligible = state.call_counters.is_eligible.saturating_add(1);
		let result = state.is_eligible;
		set_benchmark_operational_accounts_provider_state(state);
		result
	}
}

/// Preserve the real registration consent shape while isolating operator benchmark execution.
pub struct BenchmarkOperationalRegistrationProvider<T>(PhantomData<T>);
impl<T: pallet_account_security::Config>
	argon_primitives::OperationalRegistrationProvider<T::AccountId, T::RuntimeCall>
	for BenchmarkOperationalRegistrationProvider<T>
{
	type Consent = pallet_account_security::OperationalRegistrationConsent<T>;
	fn registration_weight(_: &Self::Consent) -> polkadot_sdk::frame_support::weights::Weight {
		polkadot_sdk::frame_support::weights::Weight::zero()
	}
	fn register_group(_: &T::RuntimeCall) -> Result<(), DispatchError> {
		Ok(())
	}
	fn benchmark_consent(default: &T::AccountId) -> Self::Consent {
		<pallet_account_security::Pallet<T> as argon_primitives::OperationalRegistrationProvider<
			T::AccountId,
			T::RuntimeCall,
		>>::benchmark_consent(default)
	}
}

pub struct BenchmarkAccountSecurityProvider<T>(PhantomData<T>);

impl<T: pallet_account_security::Config> AccountSecurityProvider<T::AccountId>
	for BenchmarkAccountSecurityProvider<T>
{
	type Weights = ();

	fn max_linked_accounts() -> u32 {
		T::MaxLinkedAccounts::get()
	}

	fn default_account(account: &T::AccountId) -> T::AccountId {
		account.clone()
	}
	fn register_account_group(_: &T::AccountId) -> DispatchResult {
		Ok(())
	}

	fn linked_accounts(default_account: &T::AccountId) -> Vec<T::AccountId> {
		if let Some(wallets) =
			pallet_prelude::benchmarking::benchmark_account_security_wallets(default_account)
		{
			return wallets
		}
		let mut wallets = vec![default_account.clone()];
		wallets
			.extend((1..Self::max_linked_accounts()).map(|i| account("commitment-linked", i, 0)));
		wallets
	}
}

pub struct BenchmarkOperationalAccountsTreasuryPoolProvider<AccountId, Balance>(
	PhantomData<(AccountId, Balance)>,
);

impl<AccountId, Balance> TreasuryPoolProvider<AccountId>
	for BenchmarkOperationalAccountsTreasuryPoolProvider<AccountId, Balance>
where
	Balance: From<u128>,
{
	type MaxBondCollateralLots = crate::config::MaxBondCollateralLots;
	type Weights = ();
	type Balance = Balance;

	fn vault_securitization_changed(
		_vault_id: VaultId,
		_securitization: Self::Balance,
	) -> DispatchResult {
		Ok(())
	}

	fn has_vault_bond_participation(_vault_id: VaultId, _account_id: &AccountId) -> bool {
		let mut state = benchmark_operational_accounts_provider_state();
		state.call_counters.has_vault_bond_participation =
			state.call_counters.has_vault_bond_participation.saturating_add(1);
		let result = state.active_account_vault_bond_amount > 0;
		set_benchmark_operational_accounts_provider_state(state);
		result
	}

	fn active_vault_bond_amount(_vault_id: VaultId, _account_id: &AccountId) -> Self::Balance {
		let mut state = benchmark_operational_accounts_provider_state();
		state.call_counters.active_vault_bond_amount =
			state.call_counters.active_vault_bond_amount.saturating_add(1);
		let result = state.active_account_vault_bond_amount.into();
		set_benchmark_operational_accounts_provider_state(state);
		result
	}

	fn active_account_vault_bond_amount(_account_id: &AccountId) -> Self::Balance {
		let mut state = benchmark_operational_accounts_provider_state();
		state.call_counters.active_account_vault_bond_amount =
			state.call_counters.active_account_vault_bond_amount.saturating_add(1);
		let result = state.active_account_vault_bond_amount.into();
		set_benchmark_operational_accounts_provider_state(state);
		result
	}

	fn encumber_bond_microgons(
		_account_id: &AccountId,
		_microgon_amount: Self::Balance,
		_bond_lot_ids: Option<&[BondLotId]>,
	) -> DispatchResult {
		Ok(())
	}

	fn release_encumbered_bond_microgons(
		_account_id: &AccountId,
		_microgon_amount: Self::Balance,
	) -> DispatchResult {
		Ok(())
	}

	fn burn_encumbered_bond_microgons(
		_account_id: &AccountId,
		_microgon_amount: Self::Balance,
	) -> DispatchResult {
		Ok(())
	}
}

pub struct BenchmarkOperationalAccountsCrosschainTransferProvider;

impl<AccountId> CrosschainTransferProvider<AccountId>
	for BenchmarkOperationalAccountsCrosschainTransferProvider
{
	type Weights = ();
	type Balance = u128;

	fn is_crosschain_activated() -> bool {
		let mut state = benchmark_operational_accounts_provider_state();
		state.call_counters.is_crosschain_activated =
			state.call_counters.is_crosschain_activated.saturating_add(1);
		let result = state.is_crosschain_activated;
		set_benchmark_operational_accounts_provider_state(state);
		result
	}

	fn account_transfer_totals(_account_id: &AccountId) -> AccountTransferTotals<Self::Balance> {
		let mut state = benchmark_operational_accounts_provider_state();
		state.call_counters.account_uniswap_argon_transfers_in_amount =
			state.call_counters.account_uniswap_argon_transfers_in_amount.saturating_add(1);
		let microgons_in = state.account_uniswap_argon_transfers_in_amount;
		set_benchmark_operational_accounts_provider_state(state);
		AccountTransferTotals { microgons_in, ..Default::default() }
	}
}

/// Isolate Fission accounting while measuring the buys pallet's held burn and settlement writes.
pub struct BenchmarkLiquidRepayment<AccountId, Balance>(PhantomData<(AccountId, Balance)>);
impl<AccountId, Balance> BitcoinFissionsProvider<AccountId, Balance>
	for BenchmarkLiquidRepayment<AccountId, Balance>
where
	Balance: From<u128> + Into<u128> + Copy,
{
	type Weights = ();
	fn is_liquid_repayment_valid(_: &AccountId, _: LiquidId, _: Tick, _: FrameId) -> bool {
		true
	}

	fn reserve_liquid_repayment(
		_: &AccountId,
		_: LiquidId,
		_: u64,
		_: Balance,
		_: LiquidRepayPrices,
	) -> Result<bool, DispatchError> {
		Ok(true)
	}

	fn next_r_value_high_water(from_frame: FrameId) -> Option<(FrameId, RValueHighWaterMark)> {
		if from_frame > 0 {
			return None;
		}
		Some((
			0,
			RValueHighWaterMark {
				r_value: polkadot_sdk::sp_runtime::FixedU128::from_u32(2),
				first_tick: 0,
				end_tick: Some(Tick::MAX),
			},
		))
	}
	fn get_account_fission_liquidity(_: &AccountId) -> Balance {
		0u128.into()
	}
	fn repay_liquid<BurnCallback: FnMut(Balance) -> DispatchResult>(
		_: &AccountId,
		_: LiquidId,
		budget: Balance,
		_prices: LiquidRepayPrices,
		mut burn_callback: BurnCallback,
	) -> Result<Balance, DispatchError> {
		let amount: Balance = (budget.into() / 2).into();
		burn_callback(amount)?;
		Ok(amount)
	}
}

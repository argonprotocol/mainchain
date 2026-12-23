//! Cross-pallet contracts for Bitcoin tracking, Lock allocations, and Fission minting.

use alloc::vec::Vec;
use codec::{Codec, MaxEncodedLen};
use polkadot_sdk::{
	frame_support::weights::Weight,
	sp_runtime::{DispatchError, DispatchResult},
};

use crate::{
	bitcoin::{
		BitcoinCosignScriptPubkey, BitcoinHeight, BitcoinLockId, FissionId, LiquidId,
		LiquidRepayPrices, Satoshis, UtxoRef,
	},
	block_seal::FrameId,
	gateway::GatewayActivityNonce,
	tick::Tick,
	vault::{BitcoinSecuritizationBasis, CosignerGuarantee},
	RValueHighWaterMark,
};

pub trait BitcoinUtxoTrackerWeightInfo {
	fn get_block_height_change() -> Weight;
	fn get_confirmed_height() -> Weight;
	fn watch_for_utxo() -> Weight;
	fn unwatch_utxo() -> Weight;
	fn unwatch() -> Weight;
	fn set_funding_utxos() -> Weight;
	fn ignore_orphaned_utxo() -> Weight;
}

impl BitcoinUtxoTrackerWeightInfo for () {
	fn get_block_height_change() -> Weight {
		Weight::zero()
	}
	fn get_confirmed_height() -> Weight {
		Weight::zero()
	}
	fn watch_for_utxo() -> Weight {
		Weight::zero()
	}

	fn unwatch_utxo() -> Weight {
		Weight::zero()
	}

	fn set_funding_utxos() -> Weight {
		Weight::zero()
	}
	fn ignore_orphaned_utxo() -> Weight {
		Weight::zero()
	}

	fn unwatch() -> Weight {
		Weight::zero()
	}
}

pub trait BitcoinUtxoTracker {
	type Weights: BitcoinUtxoTrackerWeightInfo;

	/// Latest confirmed Bitcoin tip, even if its watched UTXO changes are not yet processed.
	/// None means a claim-deadline safety check cannot establish remaining Bitcoin time.
	fn get_confirmed_height() -> Option<BitcoinHeight> {
		None
	}

	/// Highest Bitcoin block whose UTXO changes have been processed by the tracker.
	fn get_synched_height() -> BitcoinHeight;

	fn watch_for_utxo(
		lock_id: BitcoinLockId,
		script_pubkey: BitcoinCosignScriptPubkey,
	) -> Result<(), DispatchError>;
	/// Replace the spend-watch set with the consumer's complete backing input set.
	/// Orphans do not occupy funding slots. Preserve the receive address and its scan history.
	fn set_funding_utxos(lock_id: BitcoinLockId, funding_utxos: Vec<UtxoRef>) -> DispatchResult;
	/// Suppress replay of a cosigned orphan until sync advances beyond its current Bitcoin block.
	fn ignore_orphaned_utxo(utxo_ref: UtxoRef) -> DispatchResult;

	fn unwatch_utxo(lock_id: BitcoinLockId, utxo_ref: &UtxoRef);
	fn unwatch(lock_id: BitcoinLockId);
}

pub trait BitcoinUtxoEventsWeightInfo {
	fn utxo_detected() -> Weight;
	fn spent() -> Weight;
}

impl BitcoinUtxoEventsWeightInfo for () {
	fn utxo_detected() -> Weight {
		Weight::zero()
	}

	fn spent() -> Weight {
		Weight::zero()
	}
}

/// Whether the consumer recognized a previously reported outpoint, with the callback weight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UtxoDetection {
	/// The consumer processed the output for the first time.
	New(Weight),
	/// The consumer already knows the output. Suppress the tracker detection event.
	Duplicate(Weight),
}

pub trait BitcoinUtxoEvents<AccountId> {
	type Weights: BitcoinUtxoEventsWeightInfo;

	/// Report the weight of the path taken, bounded by `Weights::utxo_detected()`.
	/// Errors consume that full bound, including work rolled back by the caller.
	fn utxo_detected(
		lock_id: BitcoinLockId,
		utxo_ref: UtxoRef,
		satoshis: Satoshis,
		bitcoin_height: BitcoinHeight,
	) -> Result<UtxoDetection, DispatchError>;
	/// Apply consumer policy for a spent output, including removing the exact output or its entire
	/// watched address from the UTXO tracker. Return the branch weight, bounded by
	/// `Weights::spent()`; errors retain the full bound.
	fn spent(
		lock_id: BitcoinLockId,
		utxo_ref: UtxoRef,
		bitcoin_height: BitcoinHeight,
	) -> Result<Weight, DispatchError>;
}

#[impl_trait_for_tuples::impl_for_tuples(1, 5)]
impl BitcoinUtxoEventsWeightInfo for Tuple {
	fn utxo_detected() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::utxo_detected()); )* );
		weight
	}

	fn spent() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::spent()); )* );
		weight
	}
}

#[impl_trait_for_tuples::impl_for_tuples(0, 5)]
#[tuple_types_custom_trait_bound(BitcoinUtxoEvents<AccountId>)]
impl<AccountId> BitcoinUtxoEvents<AccountId> for Tuple {
	for_tuples!( type Weights = ( #( Tuple::Weights ),* ); );

	fn utxo_detected(
		lock_id: BitcoinLockId,
		utxo_ref: UtxoRef,
		satoshis: Satoshis,
		bitcoin_height: BitcoinHeight,
	) -> Result<UtxoDetection, DispatchError> {
		let mut weight = Weight::zero();
		let mut duplicate = false;
		for_tuples!( #(
			match Tuple::utxo_detected(lock_id, utxo_ref.clone(), satoshis, bitcoin_height)? {
				UtxoDetection::New(used) => weight.saturating_accrue(used),
				UtxoDetection::Duplicate(used) => {
					duplicate = true;
					weight.saturating_accrue(used);
				},
			}
		)* );
		Ok(if duplicate { UtxoDetection::Duplicate(weight) } else { UtxoDetection::New(weight) })
	}

	fn spent(
		lock_id: BitcoinLockId,
		utxo_ref: UtxoRef,
		bitcoin_height: BitcoinHeight,
	) -> Result<Weight, DispatchError> {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::spent(lock_id, utxo_ref.clone(), bitcoin_height)?); )* );
		Ok(weight)
	}
}

pub trait LiquidRepaymentProviderWeightInfo {
	fn has_pending_repayment() -> Weight;
	fn oldest_pending_purchase_tick() -> Weight;
}

impl LiquidRepaymentProviderWeightInfo for () {
	fn oldest_pending_purchase_tick() -> Weight {
		Weight::zero()
	}
	fn has_pending_repayment() -> Weight {
		Weight::zero()
	}
}

/// Purchase commitments remain pending until their held principal settles successfully.
pub trait LiquidRepaymentProvider<AccountId> {
	type Weights: LiquidRepaymentProviderWeightInfo;

	/// Whether this owner's Liquid has any unsettled repayment purchases.
	fn has_pending_repayment(account: &AccountId, liquid_id: LiquidId) -> bool;

	/// Earliest purchase tick whose recovery window still needs shared price history.
	fn oldest_pending_purchase_tick() -> Option<Tick> {
		None
	}
}

impl<AccountId> LiquidRepaymentProvider<AccountId> for () {
	type Weights = ();

	fn has_pending_repayment(_account: &AccountId, _liquid_id: LiquidId) -> bool {
		false
	}
}

pub trait BitcoinFissionsProviderWeightInfo {
	fn has_repayment_window() -> Weight;
	fn reserve_liquid_repayment() -> Weight {
		Weight::zero()
	}
	fn next_r_value_high_water() -> Weight;
	fn repay_liquid(_burn_callback_weight: Weight) -> Weight;
	fn get_account_fission_liquidity() -> Weight;
	fn get_lock_fission_guarantees() -> Weight;
	fn close_for_lock() -> Weight;
	fn redeem_lock_satoshis() -> Weight;
	fn move_to_lock() -> Weight;
	fn extend_lock_guarantees() -> Weight;
}

impl BitcoinFissionsProviderWeightInfo for () {
	fn has_repayment_window() -> Weight {
		Weight::zero()
	}
	fn next_r_value_high_water() -> Weight {
		Weight::zero()
	}
	fn repay_liquid(_burn_callback_weight: Weight) -> Weight {
		Weight::zero()
	}
	fn get_account_fission_liquidity() -> Weight {
		Weight::zero()
	}

	fn get_lock_fission_guarantees() -> Weight {
		Weight::zero()
	}

	fn close_for_lock() -> Weight {
		Weight::zero()
	}
	fn move_to_lock() -> Weight {
		Weight::zero()
	}
	fn extend_lock_guarantees() -> Weight {
		Weight::zero()
	}

	fn redeem_lock_satoshis() -> Weight {
		Weight::zero()
	}
}

pub trait BitcoinFissionsProvider<AccountId, Balance> {
	/// Extend paid collateral holds before a Vault authorizes a rollover, preserving all debt.
	/// The caller updates the Vault's matching commitments in the same storage transaction.
	fn extend_lock_guarantees(
		_account: &AccountId,
		_lock_id: BitcoinLockId,
		_expiration: BitcoinHeight,
	) -> DispatchResult {
		Err(DispatchError::Other("Fission guarantee extension unavailable"))
	}

	/// Upper bound on active Fissions for one Bitcoin Lock, used to price worst-case work.
	/// A provider that returns Fission guarantees must supply its configured bound.
	fn max_fissions_per_lock() -> u32 {
		0
	}

	/// Checks that the Liquid has active Fissions, its creation and latest ratchet precede the
	/// purchase by more than one tick, and unreserved source Locks outlive the hold and release
	/// notice. Creation timing is unavailable for Liquids migrated before this tracking was
	/// introduced.
	fn is_liquid_repayment_valid(
		_account: &AccountId,
		_liquid_id: LiquidId,
		_purchase_tick: Tick,
		_hold_frames: FrameId,
	) -> bool {
		false
	}

	/// First retained frame at or after `from_frame`, without loading the complete history.
	fn next_r_value_high_water(_from_frame: FrameId) -> Option<(FrameId, RValueHighWaterMark)> {
		None
	}

	/// Reserve Bitcoin in the purchase admission transaction. Returns false if the requested
	/// repayment cannot be admitted and the purchase must follow the ordinary buy rules.
	fn reserve_liquid_repayment(
		_account: &AccountId,
		_liquid_id: LiquidId,
		_gateway_activity_nonce: GatewayActivityNonce,
		_budget: Balance,
		_prices: LiquidRepayPrices,
	) -> Result<bool, DispatchError> {
		Ok(false)
	}

	/// Preserve the legacy quote when reserving Bitcoin for an already-admitted purchase.
	/// The upgrade caller must ensure this is the only pending purchase for the Liquid and
	/// isolate the reservation so any failure leaves the purchase on legacy settlement.
	fn reserve_existing_liquid_repayment(
		_account: &AccountId,
		_liquid_id: LiquidId,
		_gateway_activity_nonce: GatewayActivityNonce,
		_budget: Balance,
		_prices: LiquidRepayPrices,
	) -> Result<bool, DispatchError> {
		Ok(false)
	}

	/// Settle the Bitcoin selected for this purchase, including purchases admitted before
	/// reservations.
	fn settle_liquid_repayment<BurnCallback: FnMut(Balance) -> DispatchResult>(
		account: &AccountId,
		liquid_id: LiquidId,
		_gateway_activity_nonce: GatewayActivityNonce,
		budget: Balance,
		prices: LiquidRepayPrices,
		burn_callback: BurnCallback,
	) -> Result<Balance, DispatchError> {
		Self::repay_liquid(account, liquid_id, budget, prices, burn_callback)
	}

	/// Select Bitcoin against the captured purchase commitment, then return the recovery-adjusted
	/// microgons burned for that same Bitcoin. Purchase-time prices are required.
	/// The caller owns the storage transaction and supplies funding through `burn_callback`.
	/// Invoke `burn_callback` once for the aggregate amount. A Liquid with no remaining Fissions
	/// returns zero. Propagate failures to that boundary so all repayment and funding effects roll
	/// back together.
	fn repay_liquid<BurnCallback: FnMut(Balance) -> DispatchResult>(
		_account: &AccountId,
		_liquid_id: LiquidId,
		_budget: Balance,
		_prices: LiquidRepayPrices,
		_burn_callback: BurnCallback,
	) -> Result<Balance, DispatchError> {
		Err(DispatchError::Other("Liquid repayment unavailable"))
	}
	/// Redeem exactly this many allocated satoshis at the caller's validated BTC price and the
	/// current redemption multiplier, preserving each Fission's original price cap.
	/// Burn the owner's ARGON within their signed spending limit and retire the matching debt.
	/// The caller must propagate errors to its storage transaction, including failed burns.
	fn redeem_lock_satoshis(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
		_satoshis: Satoshis,
		_microgons_at_target_per_btc: Balance,
		_max_redemption_amount: Balance,
	) -> Result<Balance, DispatchError> {
		Err(DispatchError::Other("Lock redemption unavailable"))
	}

	type Weights: BitcoinFissionsProviderWeightInfo;

	fn get_account_fission_liquidity(_account_id: &AccountId) -> Balance;

	/// Return each active Fission's redemption basis, cosigner guarantee and original
	/// owner-local Fission ID. An untouched reservation and its remainder share an ID for
	/// terminal pricing, but contribute their own guarantees.
	fn get_lock_fission_guarantees(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
	) -> Vec<(BitcoinSecuritizationBasis<Balance>, CosignerGuarantee<Balance>, FissionId)>
	where
		Balance: Codec + MaxEncodedLen,
	{
		Vec::new()
	}

	/// Move active Fissions to a successor Lock owned by the same account and Vault. Preserve
	/// Liquid identities, liabilities, guarantees, mint entitlements, and account quantities.
	/// The caller owns the transaction and the Lock/Vault position updates.
	fn move_to_lock(
		_account_id: &AccountId,
		_predecessor_lock_id: BitcoinLockId,
		_successor_lock_id: BitcoinLockId,
	) -> DispatchResult {
		Err(DispatchError::Other("Fission Lock transfer unavailable"))
	}

	/// Close every active Fission sourced from a terminal Lock and record only the
	/// Argons actually burned by the vault as mint repayment.
	fn close_for_lock(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
		_burned_argons: Balance,
	) -> DispatchResult {
		Ok(())
	}
}

impl<AccountId, Balance: Default> BitcoinFissionsProvider<AccountId, Balance> for () {
	type Weights = ();

	fn get_account_fission_liquidity(_account_id: &AccountId) -> Balance {
		Balance::default()
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitcoinFissionLockError {
	/// The requested source Lock does not exist.
	LockNotFound,
	/// The Fission owner does not own the source Lock.
	NoPermissions,
	/// The source Lock has no confirmed funding satoshis.
	LockNotFunded,
	/// The source Lock is already in the release process.
	LockReleasePending,
	/// The source Lock does not have enough unallocated funded satoshis.
	InsufficientFundedSatoshis,
	/// The source Lock's securitization does not cover the requested allocation and liability.
	InsufficientSecuritization,
	/// The requested target-normalized BTC value is not present in recent price history.
	IneligibleMicrogonsAtTargetPerBtc,
	/// The requested price-history entry predates the Fission's last ratchet.
	MicrogonsAtTargetPerBtcTickOlderThanCurrent,
	/// The Lock has fewer active Fission satoshis than the position being settled.
	InsufficientFissionedSatoshis,
	/// No current Bitcoin price is available to calculate the redemption amount.
	NoBitcoinPricesAvailable,
	/// The Lock allocation or resulting liability overflowed.
	Overflow,
	/// The owner could not pay for a required guarantee upgrade.
	InsufficientFunds,
	/// The Vault could not resecuritize the assigned guarantee.
	ResecuritizationFailed,
	/// The fee coupon is invalid, expired, or already consumed.
	InvalidFeeCoupon,
	/// The source Lock is a predecessor or successor in a pending rollover.
	LockRolloverPending,
}

pub trait BitcoinFissionLockProviderWeightInfo {
	fn has_repayment_window() -> Weight;
	fn get_lock_expiration() -> Weight;
	fn calculate_redemption_amount() -> Weight;
	fn fission_satoshis() -> Weight;
	fn update_fission_guarantee() -> Weight;
	fn calculate_liquidity_promised() -> Weight;
	fn fuse_satoshis() -> Weight;
}

impl BitcoinFissionLockProviderWeightInfo for () {
	fn has_repayment_window() -> Weight {
		Weight::zero()
	}
	fn calculate_redemption_amount() -> Weight {
		Weight::zero()
	}
	fn get_lock_expiration() -> Weight {
		Weight::zero()
	}
	fn fission_satoshis() -> Weight {
		Weight::zero()
	}

	fn update_fission_guarantee() -> Weight {
		Weight::zero()
	}

	fn calculate_liquidity_promised() -> Weight {
		Weight::zero()
	}

	fn fuse_satoshis() -> Weight {
		Weight::zero()
	}
}

/// Lock-side validation and accounting required when funded satoshis are fissioned or fused.
pub trait BitcoinFissionLockProvider<AccountId, Balance: Codec + MaxEncodedLen> {
	type Weights: BitcoinFissionLockProviderWeightInfo;
	type FeeCoupon;

	/// Allocate Bitcoin from a Lock, transferring available coverage and purchasing any shortfall.
	/// Return the Fission liability, price-history tick, and its cosigner guarantee.
	fn fission_satoshis(
		account_id: &AccountId,
		lock_id: BitcoinLockId,
		satoshis: Satoshis,
		microgons_at_target_per_btc: Balance,
		fee_coupon: Option<Self::FeeCoupon>,
	) -> Result<(Balance, Tick, CosignerGuarantee<Balance>), BitcoinFissionLockError>;

	/// Validate the proposed Fission basis and purchase a replacement guarantee when needed.
	fn update_fission_guarantee(
		account_id: &AccountId,
		lock_id: BitcoinLockId,
		satoshis: Satoshis,
		guarantee: &mut CosignerGuarantee<Balance>,
		microgons_at_target_per_btc: Balance,
		minimum_last_ratchet_price_tick: Tick,
		fee_coupon: Option<Self::FeeCoupon>,
	) -> Result<Tick, BitcoinFissionLockError>;

	/// Calculate the formula-derived liability for satoshis at a target-normalized BTC value.
	fn calculate_liquidity_promised(
		satoshis: Satoshis,
		microgons_at_target_per_btc: Balance,
	) -> Result<Balance, BitcoinFissionLockError>;

	/// Whether the Lock outlives the purchase hold plus its required release-notice window.
	/// Use current confirmed Bitcoin height; an unknown/missing Lock or tip is ineligible.
	fn can_repay_before_expiry(_lock_id: BitcoinLockId, _hold_frames: FrameId) -> bool {
		false
	}

	/// Vault claim height determining repayment priority for an existing Lock.
	fn get_lock_expiration(
		_lock_id: BitcoinLockId,
	) -> Result<BitcoinHeight, BitcoinFissionLockError> {
		Err(BitcoinFissionLockError::LockNotFound)
	}

	/// Redemption quote for a Bitcoin allocation, capped at its original target-normalized BTC
	/// price. Use the caller's validated BTC price when supplied, otherwise the current price.
	/// Both paths apply the current redemption multiplier.
	fn calculate_redemption_amount(
		_satoshis: Satoshis,
		_original_microgons_at_target_per_btc: Balance,
		_microgons_at_target_per_btc: Option<Balance>,
	) -> Result<Balance, BitcoinFissionLockError> {
		Err(BitcoinFissionLockError::NoBitcoinPricesAvailable)
	}

	/// Return a Fission's Bitcoin and guarantee to its Lock. The caller owns pricing and burn.
	fn fuse_satoshis(
		account_id: &AccountId,
		lock_id: BitcoinLockId,
		satoshis: Satoshis,
		guarantee: CosignerGuarantee<Balance>,
	) -> Result<(), BitcoinFissionLockError>;
}

impl<AccountId, Balance: Codec + MaxEncodedLen> BitcoinFissionLockProvider<AccountId, Balance>
	for ()
{
	type Weights = ();
	type FeeCoupon = ();

	fn fission_satoshis(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
		_satoshis: Satoshis,
		_microgons_at_target_per_btc: Balance,
		_fee_coupon: Option<Self::FeeCoupon>,
	) -> Result<(Balance, Tick, CosignerGuarantee<Balance>), BitcoinFissionLockError> {
		Err(BitcoinFissionLockError::LockNotFound)
	}

	fn update_fission_guarantee(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
		_satoshis: Satoshis,
		_guarantee: &mut CosignerGuarantee<Balance>,
		_microgons_at_target_per_btc: Balance,
		_minimum_last_ratchet_price_tick: Tick,
		_fee_coupon: Option<Self::FeeCoupon>,
	) -> Result<Tick, BitcoinFissionLockError> {
		Err(BitcoinFissionLockError::LockNotFound)
	}

	fn calculate_liquidity_promised(
		_satoshis: Satoshis,
		_microgons_at_target_per_btc: Balance,
	) -> Result<Balance, BitcoinFissionLockError> {
		Err(BitcoinFissionLockError::LockNotFound)
	}

	fn fuse_satoshis(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
		_satoshis: Satoshis,
		_guarantee: CosignerGuarantee<Balance>,
	) -> Result<(), BitcoinFissionLockError> {
		Err(BitcoinFissionLockError::LockNotFound)
	}
}

pub trait BitcoinFissionMintingWeightInfo {
	fn request_mint() -> Weight;
	fn record_mint_repayment() -> Weight;
}

impl BitcoinFissionMintingWeightInfo for () {
	fn request_mint() -> Weight {
		Weight::zero()
	}

	fn record_mint_repayment() -> Weight {
		Weight::zero()
	}
}

/// Mint requests and repayment accounting produced by owner-scoped Fissions.
pub trait BitcoinFissionMinting<AccountId: Codec, Balance: Codec + Copy> {
	type Weights: BitcoinFissionMintingWeightInfo;

	/// Queue a Fission's mint entitlement without minting it immediately.
	fn request_mint(
		account_id: &AccountId,
		fission_id: FissionId,
		lock_id: BitcoinLockId,
		amount: Balance,
	) -> DispatchResult;

	/// Reduce the global Bitcoin-minted total after Argons are burned to settle Fission liability.
	fn record_mint_repayment(amount: Balance);
}

#[impl_trait_for_tuples::impl_for_tuples(1, 5)]
impl BitcoinFissionMintingWeightInfo for Tuple {
	fn request_mint() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::request_mint()); )* );
		weight
	}

	fn record_mint_repayment() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::record_mint_repayment()); )* );
		weight
	}
}

#[impl_trait_for_tuples::impl_for_tuples(1, 5)]
#[tuple_types_custom_trait_bound(BitcoinFissionMinting<AccountId, Balance>)]
impl<AccountId: Codec, Balance: Codec + Copy> BitcoinFissionMinting<AccountId, Balance> for Tuple {
	for_tuples!( type Weights = ( #( Tuple::Weights ),* ); );

	fn request_mint(
		account_id: &AccountId,
		fission_id: FissionId,
		lock_id: BitcoinLockId,
		amount: Balance,
	) -> DispatchResult {
		for_tuples!( #( Tuple::request_mint(account_id, fission_id, lock_id, amount)?; )* );
		Ok(())
	}

	fn record_mint_repayment(amount: Balance) {
		for_tuples!( #( Tuple::record_mint_repayment(amount); )* );
	}
}

/// Provides the Bitcoin-minted Argons that have not been explicitly repaid.
pub trait BitcoinMintedProvider<Balance> {
	fn minted_bitcoin_microgons() -> Balance;
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::bitcoin::H256Le;

	struct First;
	struct Second;
	struct FirstWeights;
	struct SecondWeights;

	impl BitcoinUtxoEventsWeightInfo for FirstWeights {
		fn utxo_detected() -> Weight {
			Weight::from_parts(10, 1)
		}

		fn spent() -> Weight {
			Weight::from_parts(11, 1)
		}
	}

	impl BitcoinUtxoEventsWeightInfo for SecondWeights {
		fn utxo_detected() -> Weight {
			Weight::from_parts(20, 2)
		}

		fn spent() -> Weight {
			Weight::from_parts(21, 2)
		}
	}

	impl BitcoinUtxoEvents<u64> for First {
		type Weights = FirstWeights;

		fn utxo_detected(
			_lock_id: BitcoinLockId,
			_utxo_ref: UtxoRef,
			_received_satoshis: Satoshis,
			_bitcoin_height: BitcoinHeight,
		) -> Result<UtxoDetection, DispatchError> {
			Ok(UtxoDetection::New(Self::Weights::utxo_detected()))
		}

		fn spent(
			_lock_id: BitcoinLockId,
			_utxo_ref: UtxoRef,
			_bitcoin_height: BitcoinHeight,
		) -> Result<Weight, DispatchError> {
			Ok(Self::Weights::spent())
		}
	}

	impl BitcoinUtxoEvents<u64> for Second {
		type Weights = SecondWeights;

		fn utxo_detected(
			_lock_id: BitcoinLockId,
			_utxo_ref: UtxoRef,
			_received_satoshis: Satoshis,
			_bitcoin_height: BitcoinHeight,
		) -> Result<UtxoDetection, DispatchError> {
			Ok(UtxoDetection::New(Self::Weights::utxo_detected()))
		}

		fn spent(
			_lock_id: BitcoinLockId,
			_utxo_ref: UtxoRef,
			_bitcoin_height: BitcoinHeight,
		) -> Result<Weight, DispatchError> {
			Ok(Self::Weights::spent())
		}
	}

	#[test]
	fn tuple_bitcoin_utxo_event_weights_sum_member_weights() {
		type Weights = <(First, Second) as BitcoinUtxoEvents<u64>>::Weights;
		assert_eq!(Weights::utxo_detected(), Weight::from_parts(30, 3));
		assert_eq!(Weights::spent(), Weight::from_parts(32, 3));
		assert_eq!(
			<(First, Second) as BitcoinUtxoEvents<u64>>::spent(
				1,
				UtxoRef { txid: H256Le([1; 32]), output_index: 0 },
				100,
			)
			.unwrap(),
			Weight::from_parts(32, 3),
		);
	}
}

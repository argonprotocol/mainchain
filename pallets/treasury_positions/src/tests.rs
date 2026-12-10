use super::*;
use crate::mock::*;
use alloc::collections::BTreeMap;
use frame_support::{assert_noop, assert_storage_noop, traits::Hooks};

#[test]
fn collecting_two_frames_together_only_shares_profit_from_the_profitable_day() {
	new_test_ext().execute_with(|| {
		ActiveMiningAccounts::set(vec![9]);
		// A returning miner's existing wallet balance has no bearing on today's bid cost.
		assert_ok!(Balances::mint_into(&9, 70));
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 1, 0, 100));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 7));
		CurrentFrame::set(2);
		assert_ok!(TreasuryPositions::allocate_mining_mint(1, 0, 1));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 16));
		CurrentFrame::set(3);
		assert_ok!(TreasuryPositions::allocate_mining_mint(2, 0, 1));

		RewardShares::set(BTreeMap::from([(9, Permill::from_percent(50))]));
		assert_storage_noop!({
			let payout = TreasuryPositions::collection_preview(&9).unwrap();
			assert_eq!(payout.payable.mining_earnings, 3);
			assert_eq!(payout.withheld.mining_earnings, 3);
		});
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Balances::balance(&9), 90);
		assert_eq!(CollectTotals::<Test>::get().withheld.mining_earnings, 3);
	});
}

#[test]
fn frame_rotation_nets_mints_and_block_rewards_against_the_earning_seats() {
	new_test_ext().execute_with(|| {
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 1, 0, 300));
		assert_ok!(Ownership::mint_into(&8, 10));
		assert_ok!(Ownership::mint_into(&9, 10));
		ActiveMiningAccounts::set(vec![9]);

		// A seat activated in frame 1 earns its final block in frame 10.
		CurrentFrame::set(10);
		FrameArgonotPrices::mutate(|prices| {
			prices.insert(10, 2 * MICROGONS_PER_ARGON);
		});
		NewFrame::set(Some(11));
		TreasuryPositions::on_initialize(1);

		// Extrinsic fees arrive while the old seats are still active.
		assert_ok!(TreasuryPositions::deposit_mining_earnings::<Balances>(&9, Balances::issue(20)));
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_eq!(Balances::balance(&8), 0);

		// MiningSlot rotates first, BlockRewards pays the author, then Mint closes frame 10.
		CurrentFrame::set(11);
		MiningSeatChanges::set((vec![(9, 300)], vec![(9, 200)]));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 60));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningArgonots, 10));
		assert_eq!(
			MiningArgonotPriceByFrame::<Test>::get(10).unwrap().microgons_per_argonot,
			Some(2 * MICROGONS_PER_ARGON)
		);
		FrameArgonotPrices::set(BTreeMap::new());
		assert_ok!(TreasuryPositions::allocate_mining_mint(10, 20, 1));
		NewFrame::set(None);
		RewardShares::set(BTreeMap::from([(9, Permill::from_percent(50))]));
		assert_storage_noop!({
			let payout = TreasuryPositions::collection_preview(&9).unwrap();
			// The 30-microgon daily cost comes from ARGON; all ARGNOT is profit.
			assert_eq!(payout.payable.mining_mints, 7);
			assert_eq!(payout.payable.mining_micronots, 5);
			assert_eq!(payout.payable.mining_earnings, 28);
		});
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_eq!(Balances::balance(&8), 35);
		assert_eq!(Balances::balance(&9), 30);
		assert_eq!(Ownership::balance(&9), 10);
		assert_eq!(Ownership::balance(&8), 15);

		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 100));
		CurrentFrame::set(12);
		MiningSeatChanges::set((vec![], vec![]));
		assert_ok!(TreasuryPositions::allocate_mining_mint(11, 0, 1));
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_eq!(Balances::balance(&8), 75);
		assert_eq!(Balances::balance(&9), 50);
		assert_eq!(CollectTotals::<Test>::get().withheld.mining_earnings, 68);
		ActiveMiningBids::set(vec![(9, 200)]);
		#[cfg(feature = "try-runtime")]
		assert_ok!(TreasuryPositions::try_state(1));
	});
}

#[test]
fn delayed_mint_only_collection_keeps_each_days_bid_cost_until_retirement() {
	new_test_ext().execute_with(|| {
		assert_ok!(TreasuryPositions::mining_seats_changed(&7, 0, 1, 0, 100));
		MiningSeatChanges::set((vec![(7, 100)], vec![(9, 100)]));
		CurrentFrame::set(2);
		assert_ok!(TreasuryPositions::allocate_mining_mint(1, 50, 1));
		MiningSeatChanges::set((vec![], vec![]));
		ActiveMiningAccounts::set(vec![9]);

		// A low first day cannot offset profit on the nine later days.
		for frame in 2..=11 {
			CurrentFrame::set(frame + 1);
			if frame == 11 {
				MiningSeatChanges::set((vec![(9, 100)], vec![]));
			}
			let mint = if frame == 2 { 2 } else { 20 };
			assert_ok!(TreasuryPositions::allocate_mining_mint(frame, mint, 1));
		}
		RewardShares::set(BTreeMap::from([(9, Permill::from_percent(50))]));
		let payout = TreasuryPositions::collection_preview(&9).unwrap();
		assert_eq!(Balances::balance(&9), 92);
		assert_eq!(payout.payable.mining_mints, 45);
		assert_eq!(payout.withheld.mining_mints, 45);
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Balances::balance(&9), 137);
	});
}

#[test]
fn collecting_mint_profit_twice_uses_only_new_frames() {
	new_test_ext().execute_with(|| {
		ActiveMiningAccounts::set(vec![9]);
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 1, 0, 100));
		RewardShares::set(BTreeMap::from([(9, Permill::from_percent(50))]));
		assert_noop!(
			TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningMints, 30),
			Error::<Test>::MiningMintRequiresSeatAllocation
		);
		assert_noop!(
			TreasuryPositions::accrue(&9, CollectSource::MiningMints, 30),
			Error::<Test>::MiningMintRequiresSeatAllocation
		);

		CurrentFrame::set(2);
		assert_ok!(TreasuryPositions::allocate_mining_mint(1, 30, 1));
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Balances::balance(&9), 20);

		CurrentFrame::set(3);
		assert_ok!(TreasuryPositions::allocate_mining_mint(2, 0, 1));
		CurrentFrame::set(4);
		assert_ok!(TreasuryPositions::allocate_mining_mint(3, 24, 1));
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Balances::balance(&9), 37);
		assert_eq!(CollectTotals::<Test>::get().withheld.mining_mints, 17);
	});
}

#[test]
fn mining_argonot_profit_burns_after_the_last_micronot_needed_to_recover_the_bid() {
	new_test_ext().execute_with(|| {
		ActiveMiningAccounts::set(vec![9]);
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 1, 0, 90));
		RewardShares::set(BTreeMap::from([(9, Permill::from_percent(50))]));
		FrameArgonotPrices::mutate(|prices| {
			prices.insert(1, 2_500_000);
		});
		assert_ok!(Ownership::mint_into(&9, 10));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningArgonots, 10));
		CurrentFrame::set(2);
		assert_ok!(TreasuryPositions::allocate_mining_mint(1, 0, 1));
		let issuance = Ownership::total_issuance();
		// Four of ten micronots cover the nine-microgon cost. Split the remaining six.
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Ownership::balance(&9), 17);
		assert_eq!(Ownership::total_issuance(), issuance - 3);
		let position = PositionsByAccount::<Test>::get(9).unwrap();
		assert_eq!(position.withheld.mining_micronots, 3);
		assert_eq!(CollectTotals::<Test>::get().withheld.mining_micronots, 3);
	});
}

#[test]
fn failed_collection_preserves_direct_recovery_and_uncollected_profit() {
	new_test_ext().execute_with(|| {
		ActiveMiningAccounts::set(vec![9]);
		RewardShares::set(BTreeMap::from([(9, Permill::from_percent(50))]));
		assert_ok!(Ownership::mint_into(&9, 10));
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 1, 0, 200));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 40));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningArgonots, 15));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::BitcoinLiquidity, 20));
		CurrentFrame::set(2);
		assert_ok!(TreasuryPositions::allocate_mining_mint(1, 0, 1));
		assert_eq!(Ownership::balance(&9), 10);
		assert_eq!(Balances::balance(&9), 20);
		let before = PositionsByAccount::<Test>::get(9);
		let custody = Ownership::balance(&TreasuryPositions::account_id());

		RejectRewardReturns::set(true);
		assert_noop!(
			TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9),
			DispatchError::Unavailable
		);
		RejectRewardReturns::set(false);
		assert_noop!(
			TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9),
			TokenError::BelowMinimum
		);
		assert_eq!(PositionsByAccount::<Test>::get(9), before);
		assert_eq!(Ownership::balance(&9), 10);
		assert_eq!(Ownership::balance(&TreasuryPositions::account_id()), custody);
		assert_eq!(ReturnedRewards::get(), CollectAmounts::default());

		assert_ok!(Ownership::mint_into(&8, 10));
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_eq!(Balances::balance(&8), 20);
		assert_eq!(Ownership::balance(&8), 17);
		assert_eq!(Ownership::balance(&9), 10);
		assert_eq!(ReturnedRewards::get().mining_earnings, 0);
		assert_eq!(ReturnedRewards::get().bitcoin_earnings, 10);
	});
}

#[test]
fn frame_recovery_is_once_per_account_and_failed_currency_stays_backed_until_retry() {
	new_test_ext().execute_with(|| {
		// Both seats pay the same mining account. Its ARGONOT recovery is below the account
		// minimum, while its ARGON payment can succeed independently.
		ActiveMiningAccounts::set(vec![9, 9]);
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 2, 0, 400));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 20));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningArgonots, 10));
		FrameArgonotPrices::mutate(|prices| {
			prices.insert(1, 2 * MICROGONS_PER_ARGON);
		});
		CurrentFrame::set(2);
		MiningSeatChanges::set((vec![(9, 200), (9, 200)], vec![]));
		RewardShares::set(BTreeMap::from([(9, Permill::from_percent(50))]));
		assert_eq!(TreasuryPositions::allocate_mining_mint(1, 6, 2), Ok(true));
		assert_eq!(Balances::balance(&9), 32);
		assert_eq!(Ownership::balance(&9), 0);
		let position = PositionsByAccount::<Test>::get(9).unwrap();
		assert_eq!(position.mining_seats, 0);
		assert_eq!(position.mining_cost_basis_microgons, 0);
		assert_eq!(position.collect_accrued.mining_mints, 0);
		assert_eq!(position.collect_accrued.mining_earnings, 0);
		assert_eq!(position.collect_accrued.mining_micronots, 10);
		assert_eq!(position.uncollected_mining_profit.block_reward_micronots, 6);
		assert_eq!(CollectTotals::<Test>::get().funded.mining_mints, 0);
		assert_storage_noop!({
			let preview = TreasuryPositions::collection_preview(&9).unwrap();
			assert_eq!(preview.payable.mining_earnings, 0);
			assert_eq!(preview.payable.mining_mints, 0);
			assert_eq!(preview.payable.mining_micronots, 3);
			assert_eq!(preview.withheld.mining_micronots, 3);
		});
		assert_eq!(TreasuryPositions::allocate_mining_mint(1, 6, 2), Ok(false));
		assert_eq!(Balances::balance(&9), 32);

		assert_ok!(Balances::mint_into(&8, 10));
		assert_ok!(Ownership::mint_into(&8, 10));
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		// Collect can pay profit while ARGNOT recovery cannot create the mining account.
		assert_eq!(Balances::balance(&8), 10);
		assert_eq!(Ownership::balance(&8), 13);
		assert_eq!(Ownership::balance(&9), 0);
		assert_eq!(PositionsByAccount::<Test>::get(9).unwrap().collect_accrued.mining_micronots, 4);
		assert_ok!(Ownership::mint_into(&9, 10));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 1));
		// A new block reward only accrues; it does not retry the older recovery.
		assert_eq!(Ownership::balance(&9), 10);
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_eq!(Ownership::balance(&9), 14);
		assert_eq!(Ownership::balance(&8), 13);
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_eq!(Ownership::balance(&9), 14);
		let totals = CollectTotals::<Test>::get();
		assert_eq!(totals.funded.mining_micronots, 6);
		assert_eq!(totals.collected.mining_micronots, 3);
		assert_eq!(totals.withheld.mining_micronots, 3);
		assert_eq!(Ownership::balance(&TreasuryPositions::account_id()), 10);
		#[cfg(feature = "try-runtime")]
		assert_ok!(TreasuryPositions::try_state(1));
	});
}

#[test]
fn mining_cost_basis_aggregates_active_bids_and_preserves_completed_mints() {
	new_test_ext().execute_with(|| {
		ActiveMiningAccounts::set(vec![9]);
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 1, 0, 100));
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 1, 0, 200));
		assert_eq!(TreasuryPositions::mining_cost_basis(&9), 300);
		assert_storage_noop!({
			assert_eq!(TreasuryPositions::non_wallet_balances(&[9]).unwrap().microgons, 300);
		});
		assert_eq!(TreasuryPositions::allocate_mining_mint(1, 7, 2), Ok(true));

		assert_storage_noop!({
			let earnings = TreasuryPositions::uncollected_earnings(&9).unwrap();
			assert_eq!(earnings.mining_mints, 0);
			assert_eq!(Balances::balance(&9), 14);
			assert_eq!(TreasuryPositions::uncollected_earnings(&9).unwrap(), earnings);
			assert_eq!(TreasuryPositions::ensure_principal_exit_allowed(&[9]), Ok(()));
		});

		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 1, 1, 100, 40));
		let position = PositionsByAccount::<Test>::get(9).unwrap();
		assert_eq!(position.mining_seats, 2);
		assert_eq!(position.mining_cost_basis_microgons, 240);
		assert_eq!(position.collect_accrued.mining_mints, 0);
		assert_noop!(
			TreasuryPositions::mining_seats_changed(&9, 1, 0, 241, 0),
			ArithmeticError::Underflow
		);
		assert_noop!(
			TreasuryPositions::mining_seats_changed(&9, 0, 1, 0, u128::MAX),
			ArithmeticError::Overflow
		);
		assert_eq!(PositionsByAccount::<Test>::get(9).unwrap(), position);

		let providers = System::providers(&8);
		assert_noop!(
			TreasuryPositions::mining_seats_changed(&8, 1, 0, 1, 0),
			ArithmeticError::Underflow
		);
		assert_eq!(System::providers(&8), providers);
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 2, 0, 240, 0));
		assert_eq!(TreasuryPositions::mining_cost_basis(&9), 0);
		assert_eq!(PositionsByAccount::<Test>::get(9).unwrap().mining_seats, 0);
	});
}

#[cfg(feature = "try-runtime")]
#[test]
fn mining_cost_basis_reconciles_to_the_canonical_active_bids() {
	new_test_ext().execute_with(|| {
		ActiveMiningBids::set(vec![(9, 100), (9, 200)]);
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 2, 0, 300));
		assert_ok!(TreasuryPositions::try_state(1));
		PositionsByAccount::<Test>::mutate(9, |position| {
			position.as_mut().unwrap().mining_cost_basis_microgons = 299;
		});
		assert!(TreasuryPositions::try_state(1).is_err());
	});
}

#[test]
fn mining_micronot_value_uses_each_frozen_frame_and_survives_delayed_linked_collection() {
	new_test_ext().execute_with(|| {
		FrameArgonotPrices::mutate(|prices| {
			prices.insert(1, 2_000_000);
		});
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 30));
		assert_ok!(TreasuryPositions::mint_mining_reward(
			&9,
			CollectSource::MiningArgonots,
			500_000
		));
		assert_ok!(TreasuryPositions::mint_mining_reward(
			&9,
			CollectSource::MiningArgonots,
			1_000_000
		));
		assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), Some(0));
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Ownership::balance(&9), 0);

		NewFrame::set(Some(2));
		TreasuryPositions::on_initialize(1);
		assert_eq!(
			MiningArgonotPriceByFrame::<Test>::get(1).unwrap().microgons_per_argonot,
			Some(2_000_000)
		);
		FrameArgonotPrices::mutate(|prices| {
			prices.insert(1, 99_000_000);
		});
		TreasuryPositions::on_initialize(1);
		assert_eq!(
			MiningArgonotPriceByFrame::<Test>::get(1).unwrap().microgons_per_argonot,
			Some(2_000_000)
		);
		FrameArgonotPrices::set(BTreeMap::new());
		CurrentArgonotPrice::set(Some(99_000_000));
		NewFrame::set(None);
		CurrentFrame::set(100);
		let before = PositionsByAccount::<Test>::get(9).unwrap();
		assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), Some(3_000_000));
		assert_eq!(PositionsByAccount::<Test>::get(9).unwrap(), before);

		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 7));
		assert_ok!(TreasuryPositions::mint_mining_reward(
			&9,
			CollectSource::MiningArgonots,
			250_000
		));
		let position = PositionsByAccount::<Test>::get(9).unwrap();
		assert_eq!(position.mining_micronot_value_in_microgons, Some(3_000_000));
		assert_eq!(position.collect_accrued.mining_micronots, 1_500_000);
		assert_eq!(position.pending_mining_rewards[0].as_ref().unwrap().micronots, 250_000);
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_eq!(Ownership::balance(&8), 1_500_000);
		assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), Some(3_000_000));

		FrameArgonotPrices::mutate(|prices| {
			prices.insert(100, 4_000_000);
		});
		NewFrame::set(Some(101));
		TreasuryPositions::on_initialize(2);
		CurrentFrame::set(101);
		assert_ok!(TreasuryPositions::allocate_mining_mint(100, 0, 0));
		FrameArgonotPrices::set(BTreeMap::new());
		assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), Some(4_000_000));
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		let position = PositionsByAccount::<Test>::get(9).unwrap();
		assert_eq!(position.mining_micronot_value_in_microgons, Some(4_000_000));
		assert_eq!(position.collected.mining_micronots, 1_750_000);
		assert_eq!(Ownership::balance(&8), 1_750_000);
		assert_eq!(CollectTotals::<Test>::get().funded, CollectTotals::<Test>::get().collected);
	});
}

#[test]
fn mining_frame_prices_are_deleted_only_after_the_last_account_settles() {
	new_test_ext().execute_with(|| {
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningArgonots, 10));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningArgonots, 10));
		assert_ok!(TreasuryPositions::mint_mining_reward(&10, CollectSource::MiningArgonots, 10));
		assert_eq!(MiningArgonotPriceByFrame::<Test>::get(1).unwrap().pending_accounts, 2);
		CurrentFrame::set(2);
		NewFrame::set(Some(2));
		TreasuryPositions::on_initialize(1);
		assert_ok!(TreasuryPositions::allocate_mining_mint(1, 0, 0));
		let frame = MiningArgonotPriceByFrame::<Test>::get(1).unwrap();
		assert_eq!(frame.microgons_per_argonot, Some(1_000_000));
		assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), Some(20));
		assert_eq!(MiningArgonotPriceByFrame::<Test>::get(1), Some(frame));

		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(MiningArgonotPriceByFrame::<Test>::get(1).unwrap().pending_accounts, 1);
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(MiningArgonotPriceByFrame::<Test>::get(1).unwrap().pending_accounts, 1);
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(10)));
		assert!(!MiningArgonotPriceByFrame::<Test>::contains_key(1));
		NewFrame::set(Some(3));
		TreasuryPositions::on_initialize(2);
		assert_eq!(MiningArgonotPriceByFrame::<Test>::iter().count(), 0);
		#[cfg(feature = "try-runtime")]
		assert_ok!(TreasuryPositions::try_state(2));
	});
}

#[test]
fn missing_frame_price_uses_the_current_argonot_price_for_mining_profit() {
	new_test_ext().execute_with(|| {
		RewardShares::set(BTreeMap::from([(9, Permill::from_percent(50))]));
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 1, 0, 100));
		assert_ok!(Balances::mint_into(&9, 10));
		assert_ok!(Ownership::mint_into(&9, 10));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 30));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningArgonots, 10));
		FrameArgonotPrices::set(BTreeMap::new());
		CurrentFrame::set(2);
		CurrentArgonotPrice::set(Some(2_000_000));
		assert_ok!(TreasuryPositions::allocate_mining_mint(1, 0, 1));
		assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), Some(20));
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Balances::balance(&9), 30);
		assert_eq!(Ownership::balance(&9), 15);
	});
}

#[test]
fn unpriced_argonots_are_profit_when_argon_rewards_cover_the_daily_bid() {
	new_test_ext().execute_with(|| {
		FrameArgonotPrices::set(BTreeMap::new());
		CurrentArgonotPrice::set(None);
		RewardShares::set(BTreeMap::from([(9, Permill::from_percent(50))]));
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 1, 0, 100));
		assert_ok!(Ownership::mint_into(&9, 10));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningArgonots, 10));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 30));

		CurrentFrame::set(2);
		assert_ok!(TreasuryPositions::allocate_mining_mint(1, 0, 1));
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Ownership::balance(&9), 15);
		assert_eq!(Balances::balance(&9), 20);
		assert_eq!(CollectTotals::<Test>::get().withheld.mining_micronots, 5);
	});
}

#[test]
fn mining_valuation_uses_checked_fixed_point_math_and_keeps_overflow_out_of_reward_payments() {
	assert_eq!(TreasuryPositions::micronot_value(u128::MAX, 1_000_000), Some(u128::MAX));
	assert_eq!(TreasuryPositions::micronot_value(1_500_000, 2_000_000), Some(3_000_000));
	assert_eq!(TreasuryPositions::micronot_value(1_500_000, 1_234_567), Some(1_851_850));
	assert_eq!(TreasuryPositions::micronot_value(u128::MAX, u128::MAX), None);
	new_test_ext().execute_with(|| {
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningArgonots, 10));
		PositionsByAccount::<Test>::mutate(9, |position| {
			position.as_mut().unwrap().mining_micronot_value_in_microgons = Some(u128::MAX);
		});
		CurrentFrame::set(2);
		assert_ok!(TreasuryPositions::allocate_mining_mint(1, 0, 0));
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Ownership::balance(&9), 10);
		assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), None);
	});
}

#[test]
fn unavailable_mining_valuation_preserves_rewards_without_revaluing_prior_frames() {
	new_test_ext().execute_with(|| {
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningArgonots, 10));
		FrameArgonotPrices::set(BTreeMap::new());
		CurrentFrame::set(2);
		CurrentArgonotPrice::set(None);
		assert_ok!(TreasuryPositions::allocate_mining_mint(1, 0, 0));
		assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), None);
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Ownership::balance(&9), 10);
		assert_eq!(
			PositionsByAccount::<Test>::get(9).unwrap().mining_micronot_value_in_microgons,
			None
		);
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningArgonots, 10));
		FrameArgonotPrices::mutate(|prices| {
			prices.insert(2, 1_000_000);
		});
		CurrentFrame::set(3);
		assert_ok!(TreasuryPositions::allocate_mining_mint(2, 0, 0));
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Ownership::balance(&9), 20);
		assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), None);
	});
}

#[test]
fn manual_collect_preserves_failed_claims_and_never_auto_pays() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		ProvedThrough::set(BTreeMap::from([(9, [12, 9]), (10, [10, 5])]));
		CollectedThrough::set(&BTreeMap::from([(9, [11, 9]), (10, [9, 4])]));
		TreasuryPositions::ensure_account(&9);
		TreasuryPositions::ensure_account(&10);

		assert_storage_noop!({
			assert_eq!(
				TreasuryPositions::uncollected_earnings(&9).unwrap().stabilizer_pool_earnings,
				7
			);
			assert_eq!(
				TreasuryPositions::uncollected_earnings(&10).unwrap().stabilizer_pool_earnings,
				14
			);
		});
		AfterFrameStart::set(false);
		TreasuryPositions::on_initialize(1);
		assert_eq!(Balances::balance(&9), 0);
		assert_eq!(Balances::balance(&10), 0);

		AfterFrameStart::set(true);
		TreasuryPositions::on_initialize(2);
		assert_eq!(CollectedThrough::get()[&10], [9, 4]);
		assert_eq!(Balances::balance(&10), 0);
		assert_noop!(
			TreasuryPositions::collect(RuntimeOrigin::signed(9)),
			TokenError::BelowMinimum
		);
		assert_eq!(CollectedThrough::get()[&9], [11, 9]);
		assert_eq!(Balances::balance(&9), 0);
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(10)));
		assert_eq!(CollectedThrough::get()[&10], [10, 5]);
		assert_eq!(Balances::balance(&10), 14);

		ProvedThrough::mutate(|proofs| {
			proofs.insert(9, [12, 10]);
		});
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(CollectedThrough::get()[&9], [12, 10]);
		assert_eq!(Balances::balance(&9), 14);
		let position = PositionsByAccount::<Test>::get(9).unwrap();
		assert_eq!(position.collected.stabilizer_pool_earnings, 14);
		assert_eq!(position.collect_accrued, CollectAmounts::default());

		ProvedThrough::mutate(|proofs| {
			proofs.insert(9, [13, 10]);
		});
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(CollectedThrough::get()[&9], [13, 10]);
		assert_eq!(Balances::balance(&9), 21);
		assert_eq!(
			PositionsByAccount::<Test>::get(9).unwrap().collected.stabilizer_pool_earnings,
			21
		);
	});
}

#[test]
fn newly_created_upstream_binds_bitcoin_only_for_the_actual_position_owner() {
	new_test_ext().execute_with(|| {
		assert_ok!(TreasuryPositions::bitcoin_position_updated(
			&8,
			3,
			BitcoinLockPosition::default(),
			BitcoinLockPosition { activated_securitization: 100, allocated_securitization: 200 }
		));
		assert_eq!(TreasuryPositions::upstream_position(&8), None);
		assert_ok!(TreasuryPositions::bitcoin_position_updated(
			&9,
			2,
			BitcoinLockPosition::default(),
			BitcoinLockPosition { activated_securitization: 100, allocated_securitization: 200 }
		));
		assert_eq!(TreasuryPositions::upstream_position(&9), None);
		assert_ok!(TreasuryPositions::bitcoin_position_updated(
			&9,
			3,
			BitcoinLockPosition::default(),
			BitcoinLockPosition { activated_securitization: 100, allocated_securitization: 200 }
		));
		assert_eq!(
			TreasuryPositions::upstream_position(&9),
			Some(UpstreamPosition {
				vault_id: 3,
				bitcoin_securitization: 100,
				bitcoin_allocated_securitization: 200,
				bond_principal: 0
			})
		);
		assert_ok!(TreasuryPositions::bitcoin_position_updated(
			&9,
			3,
			BitcoinLockPosition { activated_securitization: 100, allocated_securitization: 200 },
			BitcoinLockPosition::default()
		));
		assert_eq!(TreasuryPositions::upstream_position(&9).unwrap().bitcoin_securitization, 0);
	});
}

#[test]
fn account_principal_and_upstream_subset_follow_different_vaults() {
	new_test_ext().execute_with(|| {
		assert_ok!(TreasuryPositions::bond_position_updated(&1, 2, 0, 100));
		TreasuryPositions::set_upstream_position(
			&1,
			Some(UpstreamPosition { vault_id: 3, ..Default::default() }),
		);
		assert_ok!(TreasuryPositions::bond_position_updated(&1, 3, 0, 200));
		assert_ok!(TreasuryPositions::bond_position_updated(&1, 2, 100, 50));
		assert_eq!(TreasuryPositions::bond_principal(&1), 250);
		assert_eq!(TreasuryPositions::upstream_position(&1).unwrap().bond_principal, 200);
		assert_ok!(TreasuryPositions::bond_position_updated(&1, 3, 200, 0));
		assert_eq!(TreasuryPositions::bond_principal(&1), 50);
		assert_eq!(TreasuryPositions::upstream_position(&1).unwrap().bond_principal, 0);
	});
}

#[test]
fn upstream_snapshot_preserves_principal_and_failed_updates_are_atomic() {
	new_test_ext().execute_with(|| {
		assert_ok!(TreasuryPositions::bond_position_updated(&1, 2, 0, 100));
		assert_ok!(TreasuryPositions::account_quantity_updated(
			&1,
			PositionQuantity::FissionLiquidity,
			0u128,
			300,
		));
		let upstream = UpstreamPosition {
			vault_id: 2,
			bitcoin_securitization: 100,
			bitcoin_allocated_securitization: 200,
			bond_principal: 100,
		};
		TreasuryPositions::set_upstream_position(&1, Some(upstream));
		assert_eq!(TreasuryPositions::bond_principal(&1), 100);
		assert_noop!(
			TreasuryPositions::bitcoin_position_updated(
				&1,
				2,
				BitcoinLockPosition {
					activated_securitization: 100,
					allocated_securitization: 201
				},
				BitcoinLockPosition { activated_securitization: 150, ..Default::default() }
			),
			ArithmeticError::Underflow
		);
		assert_noop!(
			TreasuryPositions::bond_position_updated(&1, 2, 101, 0),
			ArithmeticError::Underflow
		);
		assert_eq!(TreasuryPositions::upstream_position(&1), Some(upstream));
		assert_ok!(TreasuryPositions::bitcoin_position_updated(
			&1,
			2,
			BitcoinLockPosition { activated_securitization: 100, allocated_securitization: 200 },
			BitcoinLockPosition { activated_securitization: 150, allocated_securitization: 200 }
		));
		assert_eq!(TreasuryPositions::upstream_position(&1).unwrap().bitcoin_securitization, 150);
		TreasuryPositions::set_upstream_position(&1, None);
		assert_eq!(TreasuryPositions::bond_principal(&1), 100);
		assert_eq!(TreasuryPositions::account_quantities(&1).fission_liquidity, 300);
	});
}

#[test]
fn fission_liquidity_overflow_leaves_account_and_network_positions_unchanged() {
	new_test_ext().execute_with(|| {
		let full_account = 1;
		assert_ok!(TreasuryPositions::account_quantity_updated(
			&full_account,
			PositionQuantity::FissionLiquidity,
			0u128,
			u128::MAX,
		));

		// The first update overflows the account. The second fits the account but overflows
		// the network total. Both must leave storage untouched.
		for account in [full_account, 2] {
			// The source caller owns rollback for its canonical change and this callback.
			assert_noop!(
				frame_support::storage::with_storage_layer(|| {
					TreasuryPositions::account_quantity_updated(
						&account,
						PositionQuantity::FissionLiquidity,
						0u128,
						1,
					)
				}),
				ArithmeticError::Overflow
			);
		}
	});
}

#[test]
fn vault_bitcoin_coverage_updates_only_the_network() {
	new_test_ext().execute_with(|| {
		assert_ok!(TreasuryPositions::network_securitized_satoshis_updated(0, 100));
		assert_ok!(TreasuryPositions::network_securitized_satoshis_updated(0, 50));
		assert_eq!(TreasuryPositions::network_totals().vault_securitized_satoshis, 150);
		assert_eq!(PositionsByAccount::<Test>::iter().count(), 0);
		assert_ok!(TreasuryPositions::network_securitized_satoshis_updated(100, 75));
		assert_eq!(TreasuryPositions::network_totals().vault_securitized_satoshis, 125);
		assert_noop!(
			TreasuryPositions::network_securitized_satoshis_updated(150, 0),
			ArithmeticError::Underflow
		);
		assert_eq!(TreasuryPositions::network_totals().vault_securitized_satoshis, 125);
		assert_eq!(PositionsByAccount::<Test>::iter().count(), 0);
	});
}

#[test]
fn indexes_preserve_frame_start_quantities_and_collect_once() {
	new_test_ext().execute_with(|| {
		CurrentFrame::set(0);
		assert_ok!(TreasuryPositions::account_quantity_updated(
			&9,
			PositionQuantity::Bonds,
			0u128,
			4u128
		));
		assert_ok!(TreasuryPositions::account_quantity_updated(
			&9,
			PositionQuantity::Stakes,
			0u128,
			2u128
		));
		assert_ok!(TreasuryPositions::account_quantity_updated(
			&9,
			PositionQuantity::FissionLiquidity,
			0u128,
			1_000_000u128
		));
		let first = TreasuryPositions::network_totals().account_quantities;
		CurrentFrame::set(1);
		assert_ok!(TreasuryPositions::account_quantity_updated(
			&9,
			PositionQuantity::Bonds,
			4u128,
			8u128
		));
		assert_ok!(TreasuryPositions::account_quantity_updated(
			&9,
			PositionQuantity::FissionLiquidity,
			1_000_000u128,
			2_000_000u128
		));
		index_frame(
			1,
			first,
			CollectAmounts {
				bond_earnings: 12,
				stake_earnings: 10,
				bitcoin_earnings: 3,
				..Default::default()
			},
		);
		assert_eq!(Balances::balance(&9), 0);
		assert_eq!(PositionsByAccount::<Test>::get(9).unwrap().collect_accrued.total_argons(), 0);
		assert_storage_noop!({
			let earnings = TreasuryPositions::uncollected_earnings(&9).unwrap();
			assert_eq!(earnings.bond_earnings, 12);
			assert_eq!(earnings.stake_earnings, 10);
			assert_eq!(earnings.bitcoin_earnings, 3);
			assert_eq!(TreasuryPositions::uncollected_earnings(&9).unwrap(), earnings);
		});
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Balances::balance(&9), 25);
		assert!(!EarningPositionChanges::<Test>::contains_key(9, 2));
		assert!(!EarningsIndexesAtFrameStart::<Test>::contains_key(2));

		CurrentFrame::set(2);
		let second = TreasuryPositions::network_totals().account_quantities;
		assert_ok!(TreasuryPositions::account_quantity_updated(
			&9,
			PositionQuantity::Bonds,
			8u128,
			0u128
		));
		assert_ok!(TreasuryPositions::account_quantity_updated(
			&9,
			PositionQuantity::FissionLiquidity,
			2_000_000u128,
			0u128
		));
		index_frame(
			2,
			second,
			CollectAmounts {
				bond_earnings: 24,
				stake_earnings: 10,
				bitcoin_earnings: 6,
				..Default::default()
			},
		);
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Balances::balance(&9), 65);
		let position = PositionsByAccount::<Test>::get(9).unwrap();
		assert_eq!(position.collected.bond_earnings, 36);
		assert_eq!(position.collected.stake_earnings, 20);
		assert_eq!(position.collected.bitcoin_earnings, 9);
		assert_eq!(position.earning_positions.bitcoin_liquidity.quantity, 0);
		assert_eq!(position.earning_positions.bonds.quantity, 0);
		assert_eq!(Balances::balance(&TreasuryPositions::account_id()), 10);
	});
}

#[test]
fn delayed_frames_keep_quantity_changes_and_bound_each_settlement() {
	new_test_ext().execute_with(|| {
		CurrentFrame::set(0);
		assert_ok!(TreasuryPositions::account_quantity_updated(
			&9,
			PositionQuantity::Bonds,
			0u128,
			1u128
		));
		for frame in 1..=34 {
			CurrentFrame::set(frame);
			assert_ok!(TreasuryPositions::account_quantity_updated(
				&9,
				PositionQuantity::Bonds,
				u128::from(frame),
				u128::from(frame + 2)
			));
			assert_ok!(TreasuryPositions::account_quantity_updated(
				&9,
				PositionQuantity::Bonds,
				u128::from(frame + 2),
				u128::from(frame + 1)
			));
		}
		assert_eq!(EarningPositionChanges::<Test>::iter_prefix(9).count(), 34);
		for frame in 1..=33 {
			index_frame(
				frame,
				PositionQuantities { bonds: frame.into(), ..Default::default() },
				CollectAmounts { bond_earnings: u128::from(frame) * 10, ..Default::default() },
			);
		}
		assert_noop!(
			TreasuryPositions::uncollected_earnings(&9),
			Error::<Test>::EarningsSettlementIncomplete
		);
		assert_ok!(TreasuryPositions::account_quantity_updated(
			&9,
			PositionQuantity::Bonds,
			35u128,
			36u128
		));
		assert_eq!(
			PositionsByAccount::<Test>::get(9).unwrap().earning_positions.next_change_frame,
			Some(3)
		);
		assert_eq!(EarningPositionChanges::<Test>::iter_prefix(9).count(), 33);
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Balances::balance(&9), 5_610); // One source refresh, then 32 Collect refreshes.
		assert_eq!(EarningPositionChanges::<Test>::iter_prefix(9).count(), 1);
		CurrentFrame::set(35);
		index_frame(
			34,
			PositionQuantities { bonds: 34, ..Default::default() },
			CollectAmounts { bond_earnings: 340, ..Default::default() },
		);
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Balances::balance(&9), 5_950); // 10 * sum(1..=34)
		assert_eq!(EarningPositionChanges::<Test>::iter_prefix(9).count(), 0);
		assert_eq!(EarningsIndexesAtFrameStart::<Test>::iter().count(), 0);
	});
}

#[test]
fn checkpoint_preserves_fractions_without_overflowing_scaled_products() {
	let mut checkpoint = argon_primitives::treasury::EarningsCheckpoint::default();
	assert_eq!(checkpoint.settle(1, FixedU128::from_rational(1, 2)), 0);
	assert_eq!(checkpoint.settle(1, FixedU128::one()), 1);
	assert_eq!(checkpoint.settle(1, FixedU128::one()), 0);
	assert_eq!(checkpoint.microgon_remainder, 0);

	checkpoint = Default::default();
	assert_eq!(checkpoint.settle(u128::MAX, FixedU128::from_rational(1, 2)), u128::MAX / 2);
	assert_eq!(checkpoint.settle(u128::MAX, FixedU128::one()), u128::MAX / 2 + 1);
	assert_eq!(checkpoint.microgon_remainder, 0);
}

#[test]
fn saturated_history_cannot_block_funded_earnings_or_wallet_collection() {
	new_test_ext().execute_with(|| {
		CurrentFrame::set(0);
		assert_ok!(TreasuryPositions::account_quantity_updated(
			&9,
			PositionQuantity::Bonds,
			0u128,
			2u128
		));
		let quantities = TreasuryPositions::network_totals().account_quantities;
		CollectTotals::<Test>::put(argon_primitives::treasury::CollectTotals {
			withheld: Default::default(),
			expired_vault_earnings: 0,
			funded: CollectAmounts { bond_earnings: u128::MAX, ..Default::default() },
			collected: CollectAmounts { bond_earnings: u128::MAX, ..Default::default() },
		});
		PositionsByAccount::<Test>::mutate(9, |position| {
			position.as_mut().unwrap().collected.bond_earnings = u128::MAX;
		});

		index_frame(1, quantities, CollectAmounts { bond_earnings: 10, ..Default::default() });
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Balances::balance(&9), 10);
		assert_eq!(Balances::balance(&TreasuryPositions::account_id()), 10);
		assert_eq!(PositionsByAccount::<Test>::get(9).unwrap().collect_accrued.total_argons(), 0);
		assert_eq!(CollectTotals::<Test>::get().funded.bond_earnings, u128::MAX);
		assert_eq!(CollectTotals::<Test>::get().collected.bond_earnings, u128::MAX);
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Balances::balance(&9), 10);
	});
}

#[test]
fn linked_collection_pays_both_currencies_to_the_caller_and_rolls_back_on_failure() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 2, 0, 0));
		for (source, amount) in [
			(CollectSource::MiningEarnings, 30),
			(CollectSource::MiningArgonots, 5),
			(CollectSource::StabilizerBuys, 10),
		] {
			assert_ok!(TreasuryPositions::fund(source, amount));
			assert_ok!(TreasuryPositions::accrue(&9, source, amount));
		}
		CurrentFrame::set(2);
		assert_ok!(TreasuryPositions::allocate_mining_mint(1, 7, 2));
		assert_noop!(
			TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 10),
			Error::<Test>::NotLinkedAccount
		);
		assert_noop!(
			TreasuryPositions::collect_for(RuntimeOrigin::signed(11), 12),
			Error::<Test>::NotLinkedAccount
		);
		assert_noop!(
			TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9),
			TokenError::BelowMinimum
		);
		assert_eq!(Balances::balance(&8), 0);
		assert_eq!(Ownership::balance(&8), 0);
		assert_eq!(Balances::balance(&9), 0);
		assert_eq!(PositionsByAccount::<Test>::get(9).unwrap().mining_mint_checkpoint, 0);
		assert_eq!(
			PositionsByAccount::<Test>::get(9).unwrap().mining_micronot_value_in_microgons,
			Some(0)
		);
		assert_eq!(CollectTotals::<Test>::get().collected, CollectAmounts::default());
		assert_eq!(MiningArgonotPriceByFrame::<Test>::get(1).unwrap().pending_accounts, 1);

		assert_ok!(TreasuryPositions::fund(CollectSource::MiningArgonots, 5));
		assert_ok!(TreasuryPositions::accrue(&9, CollectSource::MiningArgonots, 5));
		assert!(!MiningArgonotPriceByFrame::<Test>::contains_key(1));
		CurrentFrame::set(3);
		assert_ok!(TreasuryPositions::allocate_mining_mint(2, 0, 2));
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_eq!(Balances::balance(&8), 54);
		assert_eq!(Ownership::balance(&8), 10);
		assert_eq!(Balances::balance(&9), 0);
		assert_eq!(Ownership::balance(&9), 0);
		let collected = PositionsByAccount::<Test>::get(9).unwrap().collected;
		assert_eq!(collected.mining_earnings, 30);
		assert_eq!(collected.mining_mints, 14);
		assert_eq!(collected.mining_micronots, 10);
		assert_eq!(TreasuryPositions::mining_micronot_value_in_microgons(&9), Some(10));
		assert_eq!(collected.stabilizer_buy_earnings, 10);
		assert!(!PositionsByAccount::<Test>::contains_key(8));
		System::assert_last_event(
			Event::Collected { account: 9, recipient: 8, amounts: collected }.into(),
		);
		let event_count = System::events().len();
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(System::events().len(), event_count);
		assert_eq!(PositionsByAccount::<Test>::get(9).unwrap().collected, collected);
		assert_eq!(Balances::balance(&8), 54);
		assert_eq!(Ownership::balance(&8), 10);
	});
}

#[test]
fn mining_rewards_preserve_closed_frames_when_new_rewards_arrive() {
	new_test_ext().execute_with(|| {
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 30));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningArgonots, 10));
		assert_ok!(TreasuryPositions::fund(CollectSource::StabilizerBuys, 11));
		assert_ok!(TreasuryPositions::accrue(&9, CollectSource::StabilizerBuys, 11));
		let uncollected = TreasuryPositions::uncollected_earnings(&9).unwrap();
		assert_eq!(uncollected.total_argons(), 41);
		assert_eq!(uncollected.mining_micronots, 10);
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Balances::balance(&9), 11);
		assert_eq!(Ownership::balance(&9), 0);
		assert_eq!(
			TreasuryPositions::uncollected_earnings(&9).unwrap().total_argons() +
				Balances::balance(&9),
			41
		);

		CurrentFrame::set(4);
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningEarnings, 7));
		assert_ok!(TreasuryPositions::mint_mining_reward(&9, CollectSource::MiningArgonots, 10));
		let position = PositionsByAccount::<Test>::get(9).unwrap();
		assert_eq!(position.collect_accrued.mining_earnings, 30);
		assert_eq!(position.collect_accrued.mining_micronots, 10);
		let uncollected = TreasuryPositions::uncollected_earnings(&9).unwrap();
		assert_eq!(uncollected.mining_earnings, 37);
		assert_eq!(uncollected.mining_micronots, 20);
		assert_eq!(
			position.pending_mining_rewards,
			[Some(PendingMiningRewards { frame_id: 4, microgons: 7, micronots: 10 }), None]
		);
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_eq!(Balances::balance(&8), 30);
		assert_eq!(Ownership::balance(&8), 10);
		let uncollected = TreasuryPositions::uncollected_earnings(&9).unwrap();
		assert_eq!(uncollected.mining_earnings + Balances::balance(&8), 37);
		assert_eq!(uncollected.mining_micronots + Ownership::balance(&8), 20);
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_eq!(Balances::balance(&8), 30);

		CurrentFrame::set(5);
		assert_ok!(TreasuryPositions::allocate_mining_mint(4, 0, 0));
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_ok!(TreasuryPositions::collect_for(RuntimeOrigin::signed(8), 9));
		assert_eq!(Balances::balance(&8), 37);
		assert_eq!(Ownership::balance(&8), 20);
		assert_eq!(
			PositionsByAccount::<Test>::get(9).unwrap().pending_mining_rewards,
			[None, None]
		);
		let totals = CollectTotals::<Test>::get();
		assert_eq!(totals.funded, totals.collected);
		assert_eq!(Balances::balance(&TreasuryPositions::account_id()), 10);
		assert_eq!(Ownership::balance(&TreasuryPositions::account_id()), 10);
	});
}

#[test]
fn mining_index_preserves_retiring_seats_and_excludes_new_seats_from_old_mints() {
	new_test_ext().execute_with(|| {
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 2, 0, 0));
		assert_eq!(TreasuryPositions::allocate_mining_mint(1, 7, 2), Ok(true));
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 1, 0, 0, 0));
		assert_ok!(TreasuryPositions::mining_seats_changed(&8, 0, 2, 0, 0));
		assert_eq!(PositionsByAccount::<Test>::get(9).unwrap().collect_accrued.mining_mints, 14);
		assert_eq!(TreasuryPositions::allocate_mining_mint(2, 3, 3), Ok(true));
		let issuance = Balances::total_issuance();
		assert_eq!(TreasuryPositions::allocate_mining_mint(2, 3, 3), Ok(false));
		assert_eq!(Balances::total_issuance(), issuance);
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 1, 0, 0, 0));
		assert_ok!(TreasuryPositions::mining_seats_changed(&8, 2, 0, 0, 0));
		assert_eq!(TreasuryPositions::allocate_mining_mint(3, 0, 0), Ok(true));
		assert_eq!(MiningMintIndex::<Test>::get().last_processed_frame, Some(3));
		assert_eq!(MiningMintIndex::<Test>::get().microgons_per_seat, 10);
		assert_ok!(TreasuryPositions::collect(RuntimeOrigin::signed(9)));
		assert_eq!(Balances::balance(&9), 17);
		assert_eq!(PositionsByAccount::<Test>::get(8).unwrap().collect_accrued.mining_mints, 6);
		assert_eq!(PositionsByAccount::<Test>::get(9).unwrap().mining_seats, 0);
		assert_eq!(CollectTotals::<Test>::get().funded.mining_mints, 23);
	});
}

#[test]
fn frame_settlement_rotates_bid_costs_once_even_when_minting_fails() {
	new_test_ext().execute_with(|| {
		assert_ok!(TreasuryPositions::mining_seats_changed(&9, 0, 1, 0, 100));
		MiningSeatChanges::set((vec![(9, 100)], vec![(8, 200)]));
		assert_eq!(TreasuryPositions::allocate_mining_mint(1, 7, 1), Ok(true));
		let retired = PositionsByAccount::<Test>::get(9).unwrap();
		assert_eq!(retired.collect_accrued.mining_mints, 7);
		assert_eq!(retired.mining_seats, 0);
		assert_eq!(retired.mining_cost_basis_microgons, 0);
		let activated = PositionsByAccount::<Test>::get(8).unwrap();
		assert_eq!(activated.collect_accrued.mining_mints, 0);
		assert_eq!(activated.mining_seats, 1);
		assert_eq!(activated.mining_cost_basis_microgons, 200);
		assert_eq!(TreasuryPositions::allocate_mining_mint(1, 7, 1), Ok(false));
		assert_eq!(PositionsByAccount::<Test>::get(8).unwrap(), activated);

		MiningSeatChanges::set((vec![(8, 200)], vec![(9, 300)]));
		assert_eq!(
			TreasuryPositions::allocate_mining_mint(2, u128::MAX, 2),
			Err(ArithmeticError::Overflow.into())
		);
		assert_eq!(MiningMintIndex::<Test>::get().microgons_per_seat, 7);
		assert_eq!(TreasuryPositions::mining_cost_basis(&8), 0);
		assert_eq!(TreasuryPositions::mining_cost_basis(&9), 300);
		assert_eq!(TreasuryPositions::allocate_mining_mint(2, 1, 2), Ok(false));
		assert_eq!(TreasuryPositions::mining_cost_basis(&9), 300);
	});
}

#[test]
fn mining_index_overflow_skips_the_frame_before_funding() {
	new_test_ext().execute_with(|| {
		MiningMintIndex::<Test>::put(MiningMintIndexState {
			microgons_per_seat: u128::MAX,
			last_processed_frame: Some(1),
		});
		let issuance = Balances::total_issuance();
		assert_eq!(
			TreasuryPositions::allocate_mining_mint(2, 1, 1),
			Err(ArithmeticError::Overflow.into())
		);
		assert_eq!(Balances::total_issuance(), issuance);
		assert_eq!(CollectTotals::<Test>::get().funded.mining_mints, 0);
		assert_eq!(MiningMintIndex::<Test>::get().microgons_per_seat, u128::MAX);
		assert_eq!(MiningMintIndex::<Test>::get().last_processed_frame, Some(2));
		assert_eq!(TreasuryPositions::allocate_mining_mint(2, 1, 1), Ok(false));
	});
}

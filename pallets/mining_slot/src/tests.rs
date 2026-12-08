use crate::{
	mock::{MiningSlots, Ownership, *},
	pallet::{
		AccountIndexLookup, ActiveMinersCount, ArgonotsPerMiningSeat, AveragePricePerSeat,
		BidsForNextSlotCohort, FrameStartBlockNumbers, HistoricalBidsPerSlot,
		IsNextSlotBiddingOpen, MinerNonceScoringByCohort, MinersByCohort, MiningConfig,
		NewlyStartedFrameId, NextCohortSize, NextFrameId,
	},
	Error, Event, FrameRewardTicksRemaining, FrameStartTicks, HoldReason, MinerNonce,
	MinerNonceScoring, Registration, ScheduledCohortSizeChangeByFrame, SeatPriceStats,
};
use argon_primitives::{
	block_seal::MiningRegistration, AccountCommitmentsError, AccountCommitmentsProvider,
	AuthorityProvider, BlockRewardAccountsProvider, MiningFrameTransitionProvider,
	MiningSlotProvider, MICROGONS_PER_ARGON,
};
use frame_system::AccountInfo;
use pallet_balances::{AccountData, Event as OwnershipEvent, ExtraFlags};
use pallet_prelude::{
	argon_primitives::{FrameInfo, FRAME_INFO_DIGEST},
	sp_core::Pair,
	*,
};
use polkadot_sdk::sp_core::bounded_btree_map;
use sp_core::bounded_vec;
use std::{collections::HashMap, env};

#[test]
#[should_panic]
fn it_should_create_and_validate_a_digest() {
	new_test_ext().execute_with(|| {
		System::initialize(
			&1,
			&System::parent_hash(),
			&Digest {
				logs: vec![DigestItem::Consensus(
					FRAME_INFO_DIGEST,
					FrameInfo { frame_id: 1, is_new_frame: true, frame_reward_ticks_remaining: 10 }
						.encode(),
				)],
			},
		);

		MiningSlots::on_initialize(1);
		MiningSlots::on_finalize(1);
	});
}

#[test]
fn it_should_validate_the_digest() {
	new_test_ext().execute_with(|| {
		FrameRewardTicksRemaining::<Test>::set(1);
		NextFrameId::<Test>::set(2);
		IsNextSlotBiddingOpen::<Test>::set(true);
		ElapsedTicks::set(SlotBiddingStartAfterTicks::get() + TicksBetweenSlots::get());
		CurrentTick::set(SlotBiddingStartAfterTicks::get() + TicksBetweenSlots::get());
		System::initialize(
			&1,
			&System::parent_hash(),
			&Digest {
				logs: vec![DigestItem::Consensus(
					FRAME_INFO_DIGEST,
					FrameInfo {
						frame_id: 2,
						is_new_frame: true,
						frame_reward_ticks_remaining: TicksBetweenSlots::get() as u32,
					}
					.encode(),
				)],
			},
		);

		MiningSlots::on_initialize(1);
		MiningSlots::on_finalize(1);
	});
}

#[test]
fn it_doesnt_add_cohorts_until_time() {
	TicksBetweenSlots::set(2);

	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		BidsForNextSlotCohort::<Test>::set(bounded_vec![MiningRegistration {
			account_id: 1,
			argonots: 0,
			bid: 0,
			authority_keys: 1.into(),
			starting_frame_id: 1,
			external_funding_account: None,
			bid_at_tick: 1
		}]);

		MiningSlots::on_initialize(1);
		MiningSlots::on_finalize(1);

		assert_eq!(BidsForNextSlotCohort::<Test>::get().len(), 1);
		assert_eq!(BidsForNextSlotCohort::<Test>::get()[0].account_id, 1,);
	});
}

#[test]
fn get_validation_window_blocks() {
	MinCohortSize::set(2);
	FramesPerMiningTerm::set(5);
	TicksBetweenSlots::set(1);

	new_test_ext().execute_with(|| {
		assert_eq!(MiningSlots::get_mining_window_ticks(), 5);
	});

	MinCohortSize::set(5);
	FramesPerMiningTerm::set(2);
	TicksBetweenSlots::set(10);

	new_test_ext().execute_with(|| {
		assert_eq!(MiningSlots::get_mining_window_ticks(), 2 * 10);
	});
}

#[test]
fn extends_bidding_if_mining_slot_extends() {
	MinCohortSize::set(10);
	MaxCohortSize::set(10);
	FramesPerMiningTerm::set(10);
	let ticks_between_slots = 1440;
	TicksBetweenSlots::set(ticks_between_slots);

	SlotBiddingStartAfterTicks::set(20_000);
	let mining_window = 14400;

	let genesis = 28_000_000;
	let mut current_tick = genesis + 19_999;
	CurrentTick::set(current_tick);

	new_test_ext().execute_with(|| {
		set_ownership(1, 1000u32.into());
		set_ownership(2, 1000u32.into());

		NextFrameId::<Test>::set(1);
		assert!(!IsNextSlotBiddingOpen::<Test>::get());
		// now go to 20k
		current_tick += 1;
		CurrentTick::set(current_tick);
		ElapsedTicks::set(current_tick - genesis);

		System::set_block_number(1);
		System::initialize(&2, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(2);
		MiningSlots::on_finalize(2);
		assert!(IsNextSlotBiddingOpen::<Test>::get());

		assert_eq!(MiningSlots::frame_1_begins_tick(), current_tick + 1440);
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 0, 1.into(), None));
		MiningConfig::<Test>::mutate(|a| {
			a.slot_bidding_start_after_ticks = 21_000;
		});
		System::initialize(&3, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(3);
		MiningSlots::on_finalize(3);
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(2), 0, 2.into(), None));

		current_tick += 1440;
		ElapsedTicks::set(current_tick - genesis);
		CurrentTick::set(current_tick);
		System::initialize(&4, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(4);
		MiningSlots::on_finalize(4);
		assert!(IsNextSlotBiddingOpen::<Test>::get());
		// now it's bumped out
		assert_eq!(MiningSlots::frame_1_begins_tick(), current_tick + 1000);
		assert_eq!(FrameRewardTicksRemaining::<Test>::get(), 1440);
		assert_eq!(NextFrameId::<Test>::get(), 1);

		current_tick += 1000;
		ElapsedTicks::set(current_tick - genesis);
		CurrentTick::set(current_tick);
		System::initialize(&5, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(5);
		MiningSlots::on_finalize(5);
		assert_eq!(MiningSlots::frame_1_begins_tick(), current_tick);
		assert_eq!(NextFrameId::<Test>::get(), 2,);
		assert_eq!(
			MiningSlots::get_next_mining_epoch(),
			(current_tick + 1440, current_tick + 1440 + mining_window)
		);
		assert_eq!(MiningSlots::get_next_frame_tick(), current_tick + 1440);
	});
}

#[test]
fn it_adds_new_cohorts_on_block() {
	TicksBetweenSlots::set(2);
	FramesPerMiningTerm::set(3);
	MinCohortSize::set(2);
	SlotBiddingStartAfterTicks::set(2);

	new_test_ext().execute_with(|| {
		System::set_block_number(8);

		CurrentTick::set(8);
		FrameRewardTicksRemaining::<Test>::put(1);
		NextFrameId::<Test>::put(4);

		for frame_id in [1, 3] {
			for i in [1, 2] {
				let frame_account_offset = (frame_id - 1) * 3;
				let account_id: u64 = (i + 4 + frame_account_offset as u32).into();
				let mut index = 0;
				MinersByCohort::<Test>::mutate(frame_id, |cohort| {
					index = cohort.len();
					cohort
						.try_push(MiningRegistration {
							account_id,
							argonots: 0,
							bid: 0,
							authority_keys: account_id.into(),
							starting_frame_id: frame_id,
							external_funding_account: None,
							bid_at_tick: 1,
						})
						.ok();
				});
				AccountIndexLookup::<Test>::insert(account_id, (frame_id, index as u32));
				MinerNonceScoringByCohort::<Test>::try_mutate(|x| {
					if !x.contains_key(&frame_id) {
						x.try_insert(frame_id, BoundedVec::default()).unwrap();
					}
					x.get_mut(&frame_id).unwrap().try_insert(
						index,
						MinerNonceScoring {
							nonce: MinerNonce::<Test> {
								account_id,
								block_hash: System::parent_hash(),
							}
							.generate(),
							blocks_won_in_frame: 0,
							last_win_block: None,
							frame_start_blocks_won_surplus: 0,
						},
					)
				})
				.unwrap();
			}
		}
		ActiveMinersCount::<Test>::put(4);
		println!("MinersByCohort: {:#?}", MinersByCohort::<Test>::iter().collect::<Vec<_>>());

		let cohort = BoundedVec::truncate_from(vec![MiningRegistration {
			account_id: 1,
			argonots: 0,
			bid: 0,
			authority_keys: 1.into(),
			starting_frame_id: 5,
			external_funding_account: None,
			bid_at_tick: 1,
		}]);

		BidsForNextSlotCohort::<Test>::set(cohort.clone());

		CurrentTick::set(10);
		MiningSeatsWon::set(vec![]);

		IsBlockVoteSeal::set(true);
		// on 8, we're filling indexes 2 and 3 [0, 1, -> 2, -> 3, _, _]
		MiningSlots::on_initialize(10);
		MiningSlots::on_finalize(10);
		assert_eq!(NextFrameId::<Test>::get(), 5);

		// re-fetch
		assert_eq!(
			ActiveMinersCount::<Test>::get(),
			3,
			"Should have 3 validators still after insertion"
		);
		let miners = MinersByCohort::<Test>::iter().collect::<HashMap<_, _>>();
		let authority_hash_frames = MinerNonceScoringByCohort::<Test>::get().into_inner();
		assert_eq!(
			BidsForNextSlotCohort::<Test>::get().len(),
			0,
			"Queued mining_slot for block 8 should be removed"
		);
		assert_eq!(
			authority_hash_frames.len(),
			2,
			"Should have only 2 authority hash frames after insertion"
		);

		let authority_hashes = authority_hash_frames
			.iter()
			.flat_map(|(frame_id, hashes)| {
				hashes.iter().enumerate().map(move |(i, hash)| ((frame_id, i), hash.nonce))
			})
			.collect::<Vec<_>>();
		assert_eq!(authority_hashes.len(), 3, "Should have 3 authority hashes after insertion");

		assert_eq!(miners.len(), 2, "Should have 3 mining frames still after insertion");
		assert!(miners.contains_key(&3), "Should have miner for frame 3, 4");
		assert!(miners.contains_key(&4), "Should have miner for frame 3, 4");
		assert!(!miners.contains_key(&1), "Should no longer have miners at 1");

		assert_eq!(
			AccountIndexLookup::<Test>::get(1),
			Some((4, 0)),
			"Should add an index lookup for account 1 at index 2"
		);
		assert!(
			!AccountIndexLookup::<Test>::contains_key(6),
			"Should no longer have account 6 registered"
		);
		assert!(
			!AccountIndexLookup::<Test>::contains_key(7),
			"Should no longer have account 7 registered"
		);
		assert!(
			!authority_hashes.iter().any(|(index, _hash)| index.0 == &1),
			"Should no longer have frame 1"
		);

		// check what was called from the events
		assert_eq!(
			LastSlotAdded::get().len(),
			1,
			"Should emit a new slot event for the new cohort"
		);
		assert_eq!(LastSlotRemoved::get().len(), 2);
		assert_eq!(MiningSeatsWon::get(), vec![1]);

		System::assert_last_event(
			Event::NewMiners {
				new_miners: BoundedVec::truncate_from(cohort.to_vec()),
				released_miners: 2,
				frame_id: NextFrameId::<Test>::get() - 1,
			}
			.into(),
		)
	});
}

#[test]
fn it_releases_argonots_when_an_epoch_ends() {
	TicksBetweenSlots::set(2);
	FramesPerMiningTerm::set(3);
	MinCohortSize::set(2);
	MaxCohortSize::set(2);
	SlotBiddingStartAfterTicks::set(0);

	new_test_ext().execute_with(|| {
		ArgonotsPerMiningSeat::<Test>::set(1000);
		CurrentTick::set(7);

		NextFrameId::<Test>::set(4);
		System::set_block_number(7);

		for frame_id in 1..2 {
			for i in 0..4u32 {
				let account_id: u64 = i.into();
				set_ownership(account_id, 1000u32.into());
				set_argons(account_id, 10_000u32.into());
				MinersByCohort::<Test>::mutate(frame_id, |cohort| {
					cohort
						.try_push(MiningRegistration {
							account_id,
							argonots: 0,
							bid: 0,
							authority_keys: account_id.into(),
							starting_frame_id: frame_id,
							external_funding_account: None,
							bid_at_tick: 1,
						})
						.ok();
				});
				AccountIndexLookup::<Test>::insert(account_id, (frame_id, i));
			}
		}
		ActiveMinersCount::<Test>::put(4);
		IsNextSlotBiddingOpen::<Test>::set(true);
		FrameRewardTicksRemaining::<Test>::set(1);
		assert_eq!(MiningSlots::get_next_mining_epoch(), (8, 8 + (2 * 3)));

		assert_ok!(settle_public_bid(RuntimeOrigin::signed(2), 0, 1.into(), None));

		CurrentTick::set(8);
		IsBlockVoteSeal::set(true);
		MiningSlots::on_initialize(8);
		MiningSlots::on_finalize(8);

		System::assert_last_event(
			Event::NewMiners {
				frame_id: NextFrameId::<Test>::get() - 1,
				new_miners: BoundedVec::truncate_from(vec![MiningRegistration {
					account_id: 2,
					argonots: 1000u32.into(),
					bid: 0,
					authority_keys: 1.into(),
					starting_frame_id: 4,
					external_funding_account: None,
					bid_at_tick: 7,
				}]),
				released_miners: 2,
			}
			.into(),
		);

		System::assert_has_event(
			OwnershipEvent::<Test, OwnershipToken>::Endowed {
				account: 3,
				free_balance: 1000u32.into(),
			}
			.into(),
		);

		assert_eq!(Ownership::free_balance(2), 0);
		assert_eq!(Ownership::total_balance(&2), 1000);

		assert_eq!(Ownership::free_balance(3), 1000);

		assert!(System::account_exists(&0));
		assert!(System::account_exists(&1));
		assert!(System::account_exists(&2));
		assert!(System::account_exists(&3));
	});
}

#[test]
fn it_releases_excess_argonots_on_renewal() {
	new_test_ext().execute_with(|| {
		let account_id = 1u64;
		set_ownership(account_id, 2_000u32.into());

		let hold_reason = HoldReason::RegisterAsMiner;
		assert_ok!(Ownership::hold(&hold_reason.into(), &account_id, 1_000u32.into()));
		assert_eq!(Ownership::balance_on_hold(&hold_reason.into(), &account_id), 1_000u32.into());

		let active = MiningRegistration {
			account_id,
			argonots: 1_000u32.into(),
			bid: 0u32.into(),
			authority_keys: account_id.into(),
			starting_frame_id: 1,
			external_funding_account: None,
			bid_at_tick: 0,
		};
		let next = MiningRegistration {
			account_id,
			argonots: 700u32.into(),
			bid: 0u32.into(),
			authority_keys: account_id.into(),
			starting_frame_id: 2,
			external_funding_account: None,
			bid_at_tick: 0,
		};

		MiningSlots::release_mining_seat_argonots(&active, Some(&next));

		assert_eq!(Ownership::balance_on_hold(&hold_reason.into(), &account_id), 700u32.into());
	});
}

#[test]
fn it_holds_ownership_tokens_for_a_slot() {
	TicksBetweenSlots::set(3);
	FramesPerMiningTerm::set(3);
	MinCohortSize::set(2);

	new_test_ext().execute_with(|| {
		System::set_block_number(6);

		assert_err!(
			settle_public_bid(RuntimeOrigin::signed(2), 0, 1.into(), None),
			Error::<Test>::SlotNotTakingBids
		);

		SlotBiddingStartAfterTicks::set(0);
		IsNextSlotBiddingOpen::<Test>::set(true);

		set_ownership(3, 5000u32.into());
		let share_amount = 500;
		MiningSlots::on_initialize(6);
		MiningSlots::on_finalize(6);
		ArgonotsPerMiningSeat::<Test>::set(share_amount);

		assert_err!(
			settle_public_bid(RuntimeOrigin::signed(1), 0, 1.into(), None),
			Error::<Test>::InsufficientOwnershipTokens
		);

		set_ownership(1, 1000u32.into());

		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 0, 1.into(), None));
		System::assert_last_event(
			Event::SlotBidderAdded { account_id: 1, bid_amount: 0u32.into(), index: 0 }.into(),
		);
		assert_eq!(Ownership::free_balance(1), 1000 - share_amount);

		// should be able to re-register
		set_argons(1, 1_100_000);
		assert_ok!(settle_public_bid(
			RuntimeOrigin::signed(1),
			1_000_000u32.into(),
			1.into(),
			None
		));
		assert_eq!(
			BidsForNextSlotCohort::<Test>::get()
				.iter()
				.map(|a| a.account_id)
				.collect::<Vec<_>>(),
			vec![1]
		);
		assert_eq!(
			Ownership::free_balance(1),
			1000 - share_amount,
			"should not alter reserved balance"
		);
		assert_eq!(Ownership::total_balance(&1), 1000, "should still have their full balance");

		assert!(System::account_exists(&1));
		assert!(System::account_exists(&3));
	});
}

#[test]
fn it_requires_operational_account_upgrade_when_invite_only() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		OperationalAccountsInviteOnly::set(true);
		IsNextSlotBiddingOpen::<Test>::set(true);
		ArgonotsPerMiningSeat::<Test>::set(1);
		set_ownership(1, 1);

		assert_noop!(
			MiningSlots::bid(
				RuntimeOrigin::signed(1),
				0,
				1.into(),
				None,
				Some(NextFrameId::<Test>::get()),
				None
			),
			Error::<Test>::OperationalAccountRegistrationRequired
		);

		UpgradedOperationalAccounts::mutate(|accounts| {
			accounts.insert(1);
		});
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 0, 1.into(), None));
	});
}

#[test]
fn it_wont_accept_bids_until_bidding_starts() {
	TicksBetweenSlots::set(4);
	FramesPerMiningTerm::set(3);
	MinCohortSize::set(2);
	SlotBiddingStartAfterTicks::set(12);
	ElapsedTicks::set(11);

	new_test_ext().execute_with(|| {
		set_ownership(2, 100u32.into());
		for i in 1..11u64 {
			System::set_block_number(i - 1);
			System::initialize(&i, &System::parent_hash(), &Default::default());

			MiningSlots::on_initialize(i);
			MiningSlots::on_finalize(i);
			assert_err!(
				settle_public_bid(RuntimeOrigin::signed(2), 0, 1.into(), None),
				Error::<Test>::SlotNotTakingBids
			);
		}

		System::set_block_number(12 + TicksBetweenSlots::get() - 1);
		ElapsedTicks::set(12 + TicksBetweenSlots::get());
		CurrentTick::set(12 + TicksBetweenSlots::get());
		System::initialize(
			&(12 + TicksBetweenSlots::get()),
			&System::parent_hash(),
			&Default::default(),
		);
		MiningSlots::on_initialize(12 + TicksBetweenSlots::get());
		MiningSlots::on_finalize(12 + TicksBetweenSlots::get());

		assert!(IsNextSlotBiddingOpen::<Test>::get(), "bidding should now be open");
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(2), 0, 1.into(), None));
	});
}
#[test]
fn it_should_decrement_reward_ticks_for_frames() {
	TicksBetweenSlots::set(4);
	FramesPerMiningTerm::set(3);
	MinCohortSize::set(2);
	SlotBiddingStartAfterTicks::set(0);

	new_test_ext().execute_with(|| {
		CurrentTick::set(12);
		System::set_block_number(11);
		FrameRewardTicksRemaining::<Test>::set(10);
		IsBlockVoteSeal::set(false);
		System::initialize(&12, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(12);
		MiningSlots::on_finalize(12);
		assert_eq!(FrameRewardTicksRemaining::<Test>::get(), 10);

		IsBlockVoteSeal::set(true);
		System::initialize(&13, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(13);
		MiningSlots::on_finalize(13);
		assert_eq!(FrameRewardTicksRemaining::<Test>::get(), 9);

		// if there are no miners registered, we need to move forward with the frame
		IsBlockVoteSeal::set(false);
		CurrentTick::set(16);
		NextFrameId::<Test>::set(2);
		System::set_block_number(15);
		System::initialize(&16, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(16);
		MiningSlots::on_finalize(16);
		assert_eq!(FrameRewardTicksRemaining::<Test>::get(), 8);
	});
}

#[test]
fn it_wont_let_you_reuse_ownership_tokens_for_two_bids() {
	TicksBetweenSlots::set(4);
	FramesPerMiningTerm::set(3);
	MinCohortSize::set(2);
	SlotBiddingStartAfterTicks::set(0);

	new_test_ext().execute_with(|| {
		CurrentTick::set(12);
		System::set_block_number(11);

		IsNextSlotBiddingOpen::<Test>::set(true);
		NextFrameId::<Test>::put(4);

		assert_eq!(MiningSlots::get_next_mining_epoch(), (16, 16 + (4 * 3)));
		set_ownership(2, 100u32.into());
		set_ownership(1, 100u32.into());
		System::initialize(&12, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(12);
		MiningSlots::on_finalize(12);

		let ownership = (200 / 6) as u128;
		ArgonotsPerMiningSeat::<Test>::set(ownership);
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 0, 1.into(), None));
		System::set_block_number(15);
		CurrentTick::set(16);
		IsBlockVoteSeal::set(true);
		FrameRewardTicksRemaining::<Test>::set(1);
		System::initialize(&16, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(16);
		MiningSlots::on_finalize(16);

		System::assert_last_event(
			Event::NewMiners {
				frame_id: NextFrameId::<Test>::get() - 1,
				new_miners: BoundedVec::truncate_from(vec![MiningRegistration {
					account_id: 1,
					argonots: ownership,
					bid: 0,
					authority_keys: 1.into(),
					starting_frame_id: 4,
					external_funding_account: None,
					bid_at_tick: 12,
				}]),
				released_miners: 0,
			}
			.into(),
		);
		assert_eq!(FrameStartBlockNumbers::<Test>::get().to_vec(), vec![16]);
		assert!(!MiningSlots::is_first_block_after_frame_start());
		System::set_block_number(17);
		assert!(MiningSlots::is_first_block_after_frame_start());
		System::set_block_number(18);
		assert!(!MiningSlots::is_first_block_after_frame_start());
		System::set_block_number(16);
		assert_eq!(FrameStartTicks::<Test>::get().len(), 1);
		assert_eq!(FrameStartTicks::<Test>::get().get(&4), Some(&16));
		assert_eq!(MiningSlots::get_next_mining_epoch(), (20, 20 + (4 * 3)));

		CurrentTick::set(20);
		System::set_block_number(19);

		FrameRewardTicksRemaining::<Test>::set(1);
		System::initialize(&20, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(20);
		MiningSlots::on_finalize(20);
		assert_eq!(MiningSlots::get_next_mining_epoch(), (24, 24 + (4 * 3)));

		assert_err!(
			settle_public_bid(RuntimeOrigin::signed(1), 0, 1.into(), None),
			Error::<Test>::CannotRegisterOverlappingSessions
		);
		assert!(System::account_exists(&1));
		assert!(System::account_exists(&2));
	})
}

#[test]
fn it_will_order_bids() {
	TicksBetweenSlots::set(3);
	FramesPerMiningTerm::set(2);
	MinCohortSize::set(2);
	ExistentialDeposit::set(100_000);
	let bid_pool_account_id = BidPoolAccountId::get();

	new_test_ext().execute_with(|| {
		CurrentTick::set(6);
		System::set_block_number(5);

		assert_err!(
			settle_public_bid(RuntimeOrigin::signed(2), 0, 1.into(), None),
			Error::<Test>::SlotNotTakingBids
		);

		SlotBiddingStartAfterTicks::set(0);
		IsNextSlotBiddingOpen::<Test>::set(true);

		set_ownership(1, 101_000u32.into());
		set_ownership(2, 100_500u32.into());
		set_ownership(3, 100_500u32.into());

		IsBlockVoteSeal::set(true);
		FrameRewardTicksRemaining::<Test>::set(1);
		System::initialize(&6, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(6);
		MiningSlots::on_finalize(6);
		let share_amount = 500;
		ArgonotsPerMiningSeat::<Test>::set(share_amount);

		set_argons(1, 3_100_000);
		// Bids must be increments of 10 cents
		assert_err!(
			settle_public_bid(RuntimeOrigin::signed(1), 1_000u32.into(), 1.into(), None),
			Error::<Test>::InvalidBidAmount
		);
		// 1. Account 1 bids
		assert_ok!(settle_public_bid(
			RuntimeOrigin::signed(1),
			1_000_000u32.into(),
			1.into(),
			None
		));
		System::assert_last_event(
			Event::SlotBidderAdded { account_id: 1, bid_amount: 1_000_000u32.into(), index: 0 }
				.into(),
		);
		assert_eq!(Ownership::free_balance(1), 100_500);
		assert_eq!(Balances::free_balance(1), 2_100_000);
		assert_eq!(Balances::free_balance(bid_pool_account_id), 1_000_000);
		let first_bid = HistoricalBidsPerSlot::<Test>::get().into_inner()[0].clone();
		assert_eq!(first_bid.bids_count, 1);
		assert_eq!(first_bid.bid_amount_min, 1_000_000);
		assert_eq!(first_bid.bid_amount_max, 1_000_000);
		assert_eq!(first_bid.bid_amount_sum, 1_000_000);

		// 2. Account 2 bids highest and takes top slot
		// should be able to re-register
		set_argons(2, 5_000_000);
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(2), 2_000_000, 2.into(), None));
		assert_eq!(Balances::free_balance(2), 3_000_000);
		assert_eq!(Balances::free_balance(bid_pool_account_id), 3_000_000);
		System::assert_last_event(
			Event::SlotBidderAdded { account_id: 2, bid_amount: 2_000_000, index: 0 }.into(),
		);

		let first_bid = HistoricalBidsPerSlot::<Test>::get().into_inner()[0].clone();
		assert_eq!(first_bid.bids_count, 2);
		assert_eq!(first_bid.bid_amount_min, 1_000_000);
		assert_eq!(first_bid.bid_amount_max, 2_000_000);
		assert_eq!(first_bid.bid_amount_sum, 3_000_000);
		assert_eq!(
			BidsForNextSlotCohort::<Test>::get()
				.iter()
				.map(|a| a.account_id)
				.collect::<Vec<_>>(),
			vec![2, 1]
		);

		// 3. Account 2 bids above 1

		// should be able to re-register
		System::reset_events();
		set_argons(3, 5_000_000);
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(3), 2_000_000, 3.into(), None));
		assert_eq!(Balances::free_balance(3), 3_000_000);
		assert_eq!(Balances::free_balance(bid_pool_account_id), 4_000_000,);
		assert_eq!(Balances::free_balance(1), 3_100_000, "bid is returned");
		System::assert_has_event(
			Event::SlotBidderAdded { account_id: 3, bid_amount: 2_000_000, index: 1 }.into(),
		);
		System::assert_has_event(
			Event::SlotBidderDropped { account_id: 1, preserved_argonot_hold: false }.into(),
		);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get().into_inner()[0].clone().bids_count, 3);

		assert_eq!(
			BidsForNextSlotCohort::<Test>::get()
				.iter()
				.map(|a| a.account_id)
				.collect::<Vec<_>>(),
			vec![2, 3]
		);

		// should return hold amount
		assert_eq!(Ownership::free_balance(1), 101_000);
		assert!(Ownership::hold_available(&HoldReason::RegisterAsMiner.into(), &1));

		// 4. Account 1 increases bid and resubmits

		System::reset_events();
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 2_010_000, 1.into(), None));
		assert_eq!(Balances::free_balance(1), 1_090_000);
		assert_eq!(Balances::free_balance(bid_pool_account_id), 4_010_000);

		let first_bid = HistoricalBidsPerSlot::<Test>::get().into_inner()[0].clone();
		assert_eq!(first_bid.bids_count, 4);
		assert_eq!(first_bid.bid_amount_min, 1_000_000);
		assert_eq!(first_bid.bid_amount_max, 2_010_000);
		assert_eq!(first_bid.bid_amount_sum, 7_010_000);

		System::assert_has_event(
			Event::SlotBidderDropped { account_id: 3, preserved_argonot_hold: false }.into(),
		);

		System::assert_has_event(
			Event::SlotBidderAdded { account_id: 1, bid_amount: 2_010_000, index: 0 }.into(),
		);
		assert_eq!(Ownership::free_balance(3), 100_500);

		assert_eq!(
			BidsForNextSlotCohort::<Test>::get()
				.iter()
				.map(|a| a.account_id)
				.collect::<Vec<_>>(),
			vec![1, 2]
		);
		assert!(System::account_exists(&1));
		assert!(System::account_exists(&2));
		assert!(System::account_exists(&3));

		System::reset_events();
		System::set_block_number(8);
		CurrentTick::set(9);

		FrameRewardTicksRemaining::<Test>::set(1);
		System::initialize(&9, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(9);
		MiningSlots::on_finalize(9);
		assert_eq!(Ownership::free_balance(3), 100_500);
		assert_eq!(Ownership::total_balance(&3), 100_500);
		assert_eq!(Balances::free_balance(3), 5_000_000);
		assert_eq!(
			Balances::free_balance(bid_pool_account_id),
			4_010_000,
			"only has the final bids"
		);
		System::assert_has_event(
			Event::NewMiners {
				frame_id: 2,
				new_miners: BoundedVec::truncate_from(vec![
					MiningRegistration {
						account_id: 1,
						argonots: 500u32.into(),
						bid: 2_010_000,
						authority_keys: 1.into(),
						starting_frame_id: 2,
						external_funding_account: None,
						bid_at_tick: 6,
					},
					MiningRegistration {
						account_id: 2,
						argonots: 500u32.into(),
						bid: 2_000_000,
						authority_keys: 2.into(),
						starting_frame_id: 2,
						external_funding_account: None,
						bid_at_tick: 6,
					},
				]),
				released_miners: 0,
			}
			.into(),
		);
	});
}

#[test]
fn it_handles_cleaning_up_miner_nonces() {
	TicksBetweenSlots::set(10);
	FramesPerMiningTerm::set(10);
	MinCohortSize::set(2);
	ExistentialDeposit::set(100_000);

	new_test_ext().execute_with(|| {
		CurrentTick::set(1);
		System::set_block_number(1);
		SlotBiddingStartAfterTicks::set(0);
		IsNextSlotBiddingOpen::<Test>::set(true);
		IsBlockVoteSeal::set(true);
		for i in 1..20 {
			set_ownership(i, 100_000u32.into());
			set_argons(i, 5_000_000u32.into());
			MiningSlots::on_initialize(i);
			MiningSlots::on_finalize(i);

			assert_ok!(settle_public_bid(RuntimeOrigin::signed(i), 0, 1.into(), None));
			System::set_block_number(i - 1);
			System::initialize(&(i), &System::parent_hash(), &Default::default());
			FrameRewardTicksRemaining::<Test>::set(1);
		}
		assert_eq!(
			MinersByCohort::<Test>::iter_keys().collect::<Vec<_>>().len(),
			10,
			"Should have 10 cohorts"
		);
		assert_eq!(
			MinerNonceScoringByCohort::<Test>::get().len(),
			10,
			"Should have 10 xor key cohorts"
		);
	});
}

#[test]
fn handles_a_max_of_bids_per_block() {
	TicksBetweenSlots::set(1);
	FramesPerMiningTerm::set(2);
	MinCohortSize::set(2);

	new_test_ext().execute_with(|| {
		System::set_block_number(4);

		CurrentTick::set(4);
		IsBlockVoteSeal::set(true);
		FrameRewardTicksRemaining::<Test>::set(1);
		MiningSlots::on_initialize(4);
		MiningSlots::on_finalize(4);
		SlotBiddingStartAfterTicks::set(0);
		IsNextSlotBiddingOpen::<Test>::set(true);

		for i in 1..5 {
			set_ownership(i, 1000u32.into());
		}

		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 0, 1.into(), None));
		assert_eq!(HistoricalBidsPerSlot::<Test>::get().into_inner()[0].clone().bids_count, 1);

		System::assert_last_event(
			Event::SlotBidderAdded { account_id: 1, bid_amount: 0u32.into(), index: 0 }.into(),
		);
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(2), 0, 2.into(), None));
		System::assert_last_event(
			Event::SlotBidderAdded { account_id: 2, bid_amount: 0u32.into(), index: 1 }.into(),
		);
		assert_noop!(
			settle_public_bid(RuntimeOrigin::signed(3), 0, 3.into(), None),
			Error::<Test>::BidTooLow
		);
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &3), 0);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get().into_inner()[0].clone().bids_count, 2);
		for i in 1..5 {
			assert!(System::account_exists(&i));
		}
	});
}

#[test]
fn it_allows_bids_from_an_external_funding_account() {
	TicksBetweenSlots::set(3);
	FramesPerMiningTerm::set(3);
	MinCohortSize::set(2);
	ExistentialDeposit::set(100_000);
	let bid_pool_account_id = BidPoolAccountId::get();

	new_test_ext().execute_with(|| {
		CurrentTick::set(6);
		System::set_block_number(6);

		assert_err!(
			settle_public_bid(RuntimeOrigin::signed(2), 0, 1.into(), None),
			Error::<Test>::SlotNotTakingBids
		);

		ArgonotsPerMiningSeat::<Test>::set(100_000);
		SlotBiddingStartAfterTicks::set(0);
		IsNextSlotBiddingOpen::<Test>::set(true);

		set_ownership(1, 300_000);
		set_argons(1, 5_100_000);

		System::set_block_number(1);

		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 1_000_000, 1.into(), Some(2)));
		assert!(MiningSlots::has_outstanding_bids(&[1]));
		assert!(!MiningSlots::has_outstanding_bids(&[2]));
		assert_eq!(
			MiningSlots::ensure_principal_exit_allowed(&[1]),
			Err(AccountCommitmentsError::OutstandingMiningBid)
		);
		assert!(MiningSlots::ensure_principal_exit_allowed(&[2]).is_ok());
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 100_000);
		assert_eq!(Balances::free_balance(bid_pool_account_id), 1_000_000);
		assert_eq!(Balances::free_balance(1), 4_100_000);

		// we bid as account 2
		System::assert_last_event(
			Event::SlotBidderAdded { account_id: 2, bid_amount: 1_000_000, index: 0 }.into(),
		);
		assert_eq!(
			BidsForNextSlotCohort::<Test>::get().to_vec(),
			vec![Registration::<Test> {
				account_id: 2,
				argonots: 100_000u32.into(),
				bid: 1_000_000u32.into(),
				authority_keys: 1.into(),
				starting_frame_id: 1,
				external_funding_account: Some(1),
				bid_at_tick: 6,
			}]
		);

		// bid again as account 3
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 2_000_000, 3.into(), Some(3)));
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 200_000);
		assert_eq!(Balances::free_balance(bid_pool_account_id), 3_000_000);
		assert_eq!(Balances::free_balance(1), 2_100_000);
		System::assert_last_event(
			Event::SlotBidderAdded { account_id: 3, bid_amount: 2_000_000, index: 0 }.into(),
		);
		assert_eq!(
			BidsForNextSlotCohort::<Test>::get().to_vec(),
			vec![
				Registration::<Test> {
					account_id: 3,
					argonots: 100_000u32.into(),
					bid: 2_000_000u32.into(),
					authority_keys: 3.into(),
					starting_frame_id: 1,
					external_funding_account: Some(1),
					bid_at_tick: 6,
				},
				Registration::<Test> {
					account_id: 2,
					argonots: 100_000u32.into(),
					bid: 1_000_000u32.into(),
					authority_keys: 1.into(),
					starting_frame_id: 1,
					external_funding_account: Some(1),
					bid_at_tick: 6,
				}
			]
		);

		// overflow
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 2_000_000, 4.into(), Some(4)));
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 200_000);
		assert_eq!(Balances::free_balance(bid_pool_account_id), 4_000_000);
		assert_eq!(Balances::free_balance(1), 1_100_000);

		// now close the bids and ensure funds go back to the right wallet

		let until_activation = MiningSlots::frame_1_begins_tick() - CurrentTick::get();
		CurrentTick::set(CurrentTick::get() + until_activation);
		ElapsedTicks::set(ElapsedTicks::get() + until_activation);
		System::set_block_number(8);
		FrameRewardTicksRemaining::<Test>::set(1);
		MiningSlots::on_initialize(8);
		assert_eq!(NewlyStartedFrameId::<Test>::get(), Some(1));
		MiningSlots::on_finalize(8);
		assert_eq!(NextFrameId::<Test>::get(), 2);
		assert!(!MiningSlots::has_outstanding_bids(&[1]));
		assert_eq!(Balances::free_balance(bid_pool_account_id), 4_000_000);
		assert_eq!(Balances::free_balance(1), 1_100_000);
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 200_000);
		assert_eq!(Ownership::free_balance(1), 100_000);
	});
}

#[test]
fn it_rejects_funding_account_changes_on_renewal() {
	TicksBetweenSlots::set(3);
	FramesPerMiningTerm::set(2);
	MinCohortSize::set(1);
	SlotBiddingStartAfterTicks::set(0);

	new_test_ext().execute_with(|| {
		IsNextSlotBiddingOpen::<Test>::set(true);
		ArgonotsPerMiningSeat::<Test>::set(100u32.into());
		NextFrameId::<Test>::set(3);

		set_ownership(1, 1000u32.into());
		set_ownership(2, 1000u32.into());
		set_ownership(3, 1000u32.into());

		let active = MiningRegistration {
			account_id: 2,
			argonots: 100u32.into(),
			bid: 0u32.into(),
			authority_keys: 1.into(),
			starting_frame_id: 1,
			external_funding_account: Some(1),
			bid_at_tick: 0,
		};
		MinersByCohort::<Test>::insert(1, BoundedVec::truncate_from(vec![active]));
		AccountIndexLookup::<Test>::insert(2, (1, 0));
		ActiveMinersCount::<Test>::put(1);

		assert_noop!(
			MiningSlots::bid(
				RuntimeOrigin::signed(3),
				0,
				3.into(),
				Some(2),
				Some(NextFrameId::<Test>::get()),
				None
			),
			Error::<Test>::CannotChangeFundingAccount
		);
	});
}

#[test]
fn it_rejects_funding_account_changes_for_pending_bid() {
	TicksBetweenSlots::set(3);
	FramesPerMiningTerm::set(3);
	MinCohortSize::set(2);
	SlotBiddingStartAfterTicks::set(0);
	ExistentialDeposit::set(100_000);

	new_test_ext().execute_with(|| {
		CurrentTick::set(6);
		System::set_block_number(6);

		ArgonotsPerMiningSeat::<Test>::set(100_000);
		IsNextSlotBiddingOpen::<Test>::set(true);

		set_ownership(1, 300_000);
		set_argons(1, 5_100_000);
		set_ownership(3, 300_000);
		set_argons(3, 5_100_000);

		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 1_000_000, 1.into(), Some(2)));

		assert_noop!(
			MiningSlots::bid(
				RuntimeOrigin::signed(3),
				2_000_000,
				3.into(),
				Some(2),
				Some(NextFrameId::<Test>::get()),
				None
			),
			Error::<Test>::CannotChangeFundingAccount
		);
	});
}

#[test]
fn it_handles_null_authority() {
	new_test_ext().execute_with(|| {
		assert_eq!(MiningSlots::get_authority(1), None);
	});
}

#[test]
fn it_will_end_auctions_if_a_seal_qualifies() {
	TicksBetweenSlots::set(100);
	FramesPerMiningTerm::set(3);
	MinCohortSize::set(2);
	BlocksBeforeBidEndForVrfClose::set(10);
	SlotBiddingStartAfterTicks::set(0);

	new_test_ext().execute_with(|| {
		System::set_block_number(89);
		CurrentTick::set(89);

		IsNextSlotBiddingOpen::<Test>::set(true);

		// This seal strength was generated using the commented out loop below
		let seal_strength = U256::from_dec_str(
			"11579208923731619542357098500868790785326998466564056403945758400791312963992",
		)
		.expect("can read seal strength u256");

		assert!(!MiningSlots::check_for_bidding_close(seal_strength));

		// now we're the right block
		System::set_block_number(90);
		FrameRewardTicksRemaining::<Test>::set(10);
		assert!(MiningSlots::check_for_bidding_close(seal_strength));

		let invalid_strength = U256::from_dec_str(
			"11579208923731619542357098500868790785326998466564056403945758400791312963993",
		)
		.unwrap();
		assert!(!MiningSlots::check_for_bidding_close(invalid_strength));

		let frame_id = NextFrameId::<Test>::get();
		System::assert_last_event(Event::MiningBidsClosed { frame_id }.into());

		if env::var("TEST_DISTRO").unwrap_or("false".to_string()) == "true" {
			let mut valid_seals = vec![];
			for _ in 0..10u32 {
				let seal_strength = U256::from_big_endian(H256::random().as_ref());

				if MiningSlots::check_for_bidding_close(seal_strength) {
					valid_seals.push(seal_strength);
				}
			}
			assert!(!valid_seals.is_empty(), "Should have found at least one valid seal");
			println!("Valid seals: {valid_seals:?}");
		}
	})
}

#[test]
fn it_does_not_close_bids_when_vrf_window_config_is_zero() {
	BlocksBeforeBidEndForVrfClose::set(0);
	new_test_ext().execute_with(|| {
		FrameRewardTicksRemaining::<Test>::set(0);
		assert!(!MiningSlots::check_for_bidding_close(U256::from(1u32)));
	});
}

#[test]
fn it_should_allow_each_miner_to_get_full_rewards() {
	TicksBetweenSlots::set(10);
	FramesPerMiningTerm::set(10);
	MinCohortSize::set(10);
	MaxCohortSize::set(100);
	BlocksBeforeBidEndForVrfClose::set(0);
	SlotBiddingStartAfterTicks::set(0);

	new_test_ext().execute_with(|| {
		let mut current_tick = 1;
		CurrentTick::set(current_tick);
		System::set_block_number(0);
		System::initialize(&1, &System::parent_hash(), &Default::default());
		set_argons(1, 5_000_000);
		set_ownership(1, 100_000u32.into());
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 1_000_000, 1.into(), None));
		current_tick += TicksBetweenSlots::get();

		CurrentTick::set(current_tick);
		ElapsedTicks::set(current_tick);
		System::set_block_number(1);
		System::initialize(&2, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(2);
		MiningSlots::on_finalize(2);
		assert_eq!(NextFrameId::<Test>::get(), 2);
		assert_eq!(ActiveMinersCount::<Test>::get(), 1);

		// create 9 vote blocks
		for block_number in 3..12 {
			IsBlockVoteSeal::set(true);
			current_tick += 1;
			CurrentTick::set(current_tick);

			System::initialize(&block_number, &System::parent_hash(), &Default::default());
			MiningSlots::on_initialize(block_number);
			MiningSlots::on_finalize(block_number);
		}
		assert_eq!(NextFrameId::<Test>::get(), 2);
		assert_eq!(FrameRewardTicksRemaining::<Test>::get(), 1);

		// if next vote is not vote block, it should keep vote blocks the same
		IsBlockVoteSeal::set(false);
		current_tick += 1;
		CurrentTick::set(current_tick);
		System::initialize(&12, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(12);
		MiningSlots::on_finalize(12);
		assert_eq!(NextFrameId::<Test>::get(), 2);
		assert_eq!(FrameRewardTicksRemaining::<Test>::get(), 1);

		// now final vote block should move to next frame
		IsBlockVoteSeal::set(true);
		current_tick += 1;
		CurrentTick::set(current_tick);
		System::initialize(&13, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(13);
		MiningSlots::on_finalize(13);
		assert_eq!(NextFrameId::<Test>::get(), 3);
		assert_eq!(FrameRewardTicksRemaining::<Test>::get(), 10);
	});
}

#[test]
fn it_distributes_seals_evenly() {
	TicksBetweenSlots::set(100);
	FramesPerMiningTerm::set(10);
	MinCohortSize::set(10);
	MaxCohortSize::set(100);
	BlocksBeforeBidEndForVrfClose::set(0);
	SlotBiddingStartAfterTicks::set(0);

	new_test_ext().execute_with(|| {
			let mut current_tick = 1;
			CurrentTick::set(current_tick);

			for i in 1..=10 {
				System::set_block_number(i - 1);
				System::initialize(&i, &System::parent_hash(), &Default::default());
			for x in 1..=10u64 {
				let id = (10 * i) + x;
				set_argons(id, 5_000_000);
				set_ownership(id, 100_000u32.into());
				assert_ok!(settle_public_bid(RuntimeOrigin::signed(id), 1_000_000, 1.into(), None));
			}
			current_tick += TicksBetweenSlots::get();
			IsBlockVoteSeal::set(true);
			FrameRewardTicksRemaining::<Test>::set(1);
			CurrentTick::set(current_tick);

			MiningSlots::on_initialize(i);
			MiningSlots::on_finalize(i);
		}

		let miner_nonces = MinerNonceScoringByCohort::<Test>::get();
		let all_nonces: Vec<U256> = miner_nonces
			.iter()
			.flat_map(|(_, keys)| keys.iter().map(|key| key.nonce).collect::<Vec<U256>>())
			.collect();
		assert_eq!(all_nonces.len(), 100);

		let (notary_pair, _) = sp_core::sr25519::Pair::generate();
		let notary_account = AccountId::from(notary_pair.public());
		let mut winners_by_id = HashMap::<u64, u16>::new();
			let start_block_number = System::block_number();
			for i in 1..=10_000u64 {
				current_tick += 1;
				System::set_block_number(start_block_number + i - 1);
				System::initialize(
					&(start_block_number + i),
					&System::parent_hash(),
				&Default::default(),
			);
			CurrentTick::set(current_tick);

			FrameRewardTicksRemaining::<Test>::mutate(|x| x.saturating_reduce(1));

			let vote = BlockVote::create_default_vote(notary_account.clone(), current_tick);
			let vote_bytes = vote.encode();
			let seal_proof = BlockVote::calculate_seal_proof(vote_bytes.clone(), 1, H256::random());
			let closest_miner = MiningSlots::get_winning_managed_authority(seal_proof, None, None);
			if let Some((closest, _, _)) = closest_miner {
				*winners_by_id.entry(closest.account_id).or_insert(0) += 1;
				MiningSlots::record_block_author(closest.account_id);
			} else {
				panic!("Should have found a closest miner");
			}
			if FrameRewardTicksRemaining::<Test>::get() == 0 {
				FrameRewardTicksRemaining::<Test>::set(100);
				NextFrameId::<Test>::mutate(|a| *a += 1);

				MiningSlots::reset_miner_nonce_scoring();
			}
		}
		println!("{winners_by_id:#?}");
		assert_eq!(winners_by_id.len(), 100, "Should have 100 unique winning miners");
		let expected_wins_per_miner = 10_000f64 / 100f64;
		let mut max_diff = 0f64;
		let mut sum = 0;
		for (account, wins) in winners_by_id.iter() {
			let diff = (*wins as f64 - expected_wins_per_miner).abs();
			let diff_percent = diff / expected_wins_per_miner;
			if diff_percent.abs() > max_diff.abs() {
				max_diff = diff_percent;
			}
			assert!(
				diff_percent.abs() <= 0.05,
				"Account {account:?} had {wins} wins which is more than 5% different from expected {expected_wins_per_miner}"
			);
			sum += wins;
		}
		println!("Max difference from expected wins: {}%", max_diff * 100f64);
		assert_eq!(sum, 10_000, "Should have 10,000 total wins recorded");
	});
}

#[test]
fn it_should_track_latest_10_frame_ticks() {
	TicksBetweenSlots::set(100);
	FramesPerMiningTerm::set(10);
	MinCohortSize::set(10);
	MaxCohortSize::set(100);
	BlocksBeforeBidEndForVrfClose::set(0);
	SlotBiddingStartAfterTicks::set(0);

	new_test_ext().execute_with(|| {
		let mut current_tick = 1;
		CurrentTick::set(current_tick);
		NextFrameId::<Test>::set(2);

		for i in 1..12 {
			current_tick += TicksBetweenSlots::get();
			IsBlockVoteSeal::set(true);
			FrameRewardTicksRemaining::<Test>::set(1);
			CurrentTick::set(current_tick);

			System::initialize(&i, &System::parent_hash(), &Default::default());
			MiningSlots::on_initialize(i);
			MiningSlots::on_finalize(i);
		}

		assert_eq!(NextFrameId::<Test>::get(), 13);
		assert_eq!(FrameStartTicks::<Test>::get().len(), 10);
		let frame_ids = FrameStartTicks::<Test>::get().keys().copied().collect::<Vec<_>>();
		assert_eq!(frame_ids, vec![3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
	});
}

#[test]
fn it_should_yield_results_when_highly_negative() {
	TicksBetweenSlots::set(10);
	FramesPerMiningTerm::set(10);
	MinCohortSize::set(2);
	SlotBiddingStartAfterTicks::set(0);

	new_test_ext().execute_with(|| {
		System::set_block_number(14);

		IsNextSlotBiddingOpen::<Test>::set(true);
		ActiveMinersCount::<Test>::put(3);
		MinersByCohort::<Test>::mutate(1, |x| {
			let _ = x.try_push(MiningRegistration {
				account_id: 1,
				argonots: 100_000,
				bid: 1_000_000u32.into(),
				authority_keys: 1.into(),
				starting_frame_id: 1,
				external_funding_account: None,
				bid_at_tick: 10,
			});
			let _ = x.try_push(MiningRegistration {
				account_id: 2,
				argonots: 100_000,
				bid: 1_000_000u32.into(),
				authority_keys: 2.into(),
				starting_frame_id: 1,
				external_funding_account: None,
				bid_at_tick: 10,
			});
			let _ = x.try_push(MiningRegistration {
				account_id: 3,
				argonots: 100_000,
				bid: 1_000_000u32.into(),
				authority_keys: 3.into(),
				starting_frame_id: 1,
				external_funding_account: None,
				bid_at_tick: 10,
			});
		});
		AccountIndexLookup::<Test>::insert(1, (1, 0));
		AccountIndexLookup::<Test>::insert(2, (1, 1));
		AccountIndexLookup::<Test>::insert(3, (1, 2));
		MinerNonceScoringByCohort::<Test>::mutate(|x| {
			let _ = x.try_insert(
				1,
				bounded_vec![
					MinerNonceScoring {
						nonce: U256::from(100u32),
						blocks_won_in_frame: 20,
						last_win_block: Some(10),
						frame_start_blocks_won_surplus: 0
					},
					MinerNonceScoring {
						nonce: U256::from(101u32),
						blocks_won_in_frame: 25,
						last_win_block: Some(10),
						frame_start_blocks_won_surplus: 0
					},
					MinerNonceScoring {
						nonce: U256::from(102u32),
						blocks_won_in_frame: 18,
						last_win_block: Some(10),
						frame_start_blocks_won_surplus: 0
					},
				],
			);
		});

		let res1 = MiningSlots::get_winning_managed_authority(U256::from(141u32), None, None);
		assert!(res1.is_some(), "Should have a winning miner");
		assert_ne!(res1.clone().unwrap().1, U256::zero());
		assert_eq!(res1.unwrap().0.account_id, 3);
	});
}

#[test]
fn it_should_be_unpredictable_who_wins_next() {
	TicksBetweenSlots::set(10);
	FramesPerMiningTerm::set(10);
	MinCohortSize::set(2);
	SlotBiddingStartAfterTicks::set(0);

	new_test_ext().execute_with(|| {
		System::set_block_number(14);

		IsNextSlotBiddingOpen::<Test>::set(true);
		ActiveMinersCount::<Test>::put(3);
		MinersByCohort::<Test>::mutate(1, |x| {
			let _ = x.try_push(MiningRegistration {
				account_id: 1,
				argonots: 100_000,
				bid: 1_000_000u32.into(),
				authority_keys: 1.into(),
				starting_frame_id: 1,
				external_funding_account: None,
				bid_at_tick: 10,
			});
			let _ = x.try_push(MiningRegistration {
				account_id: 2,
				argonots: 100_000,
				bid: 1_000_000u32.into(),
				authority_keys: 2.into(),
				starting_frame_id: 1,
				external_funding_account: None,
				bid_at_tick: 10,
			});
			let _ = x.try_push(MiningRegistration {
				account_id: 3,
				argonots: 100_000,
				bid: 1_000_000u32.into(),
				authority_keys: 3.into(),
				starting_frame_id: 1,
				external_funding_account: None,
				bid_at_tick: 10,
			});
		});
		AccountIndexLookup::<Test>::insert(1, (1, 0));
		AccountIndexLookup::<Test>::insert(2, (1, 1));
		AccountIndexLookup::<Test>::insert(3, (1, 2));
		MinerNonceScoringByCohort::<Test>::mutate(|x| {
			let _ = x.try_insert(
				1,
				bounded_vec![
					MinerNonceScoring {
						nonce: U256::from(100u32),
						blocks_won_in_frame: 1,
						last_win_block: Some(10),
						frame_start_blocks_won_surplus: 0
					},
					MinerNonceScoring {
						nonce: U256::from(101u32),
						blocks_won_in_frame: 2,
						last_win_block: Some(11),
						frame_start_blocks_won_surplus: 0
					},
					MinerNonceScoring {
						nonce: U256::from(102u32),
						blocks_won_in_frame: 3,
						last_win_block: Some(12),
						frame_start_blocks_won_surplus: 0
					},
				],
			);
		});

		// should still be possible for anyone to win
		let mut winners = Vec::new();
		for i in 0..10 {
			let res =
				MiningSlots::get_winning_managed_authority(U256::from(140u32 + i), None, None);
			assert!(res.is_some(), "Should have a winning miner");
			assert_ne!(res.clone().unwrap().1, U256::zero());
			let account_id = res.unwrap().0.account_id;
			if !winners.contains(&account_id) {
				winners.push(account_id);
			}
			if winners.len() == 3 {
				break;
			}
		}
		assert_eq!(winners.len(), 3, "All miners should have won at least once");
	});
}

#[test]
fn it_should_not_be_able_to_capture_all_blocks_in_mining_deficit() {
	TicksBetweenSlots::set(10);
	FramesPerMiningTerm::set(10);
	MinCohortSize::set(2);
	SlotBiddingStartAfterTicks::set(0);

	new_test_ext().execute_with(|| {
		System::set_block_number(14);

		IsNextSlotBiddingOpen::<Test>::set(true);
		ActiveMinersCount::<Test>::put(3);
		MinersByCohort::<Test>::mutate(1, |x| {
			let _ = x.try_push(MiningRegistration {
				account_id: 1,
				argonots: 100_000,
				bid: 1_000_000u32.into(),
				authority_keys: 1.into(),
				starting_frame_id: 1,
				external_funding_account: None,
				bid_at_tick: 10,
			});
			let _ = x.try_push(MiningRegistration {
				account_id: 2,
				argonots: 100_000,
				bid: 1_000_000u32.into(),
				authority_keys: 2.into(),
				starting_frame_id: 1,
				external_funding_account: None,
				bid_at_tick: 10,
			});
			let _ = x.try_push(MiningRegistration {
				account_id: 3,
				argonots: 100_000,
				bid: 1_000_000u32.into(),
				authority_keys: 3.into(),
				starting_frame_id: 1,
				external_funding_account: None,
				bid_at_tick: 10,
			});
		});
		AccountIndexLookup::<Test>::insert(1, (1, 0));
		AccountIndexLookup::<Test>::insert(2, (1, 1));
		AccountIndexLookup::<Test>::insert(3, (1, 2));
		MinerNonceScoringByCohort::<Test>::mutate(|x| {
			let _ = x.try_insert(
				1,
				bounded_vec![
					MinerNonceScoring {
						nonce: U256::from(100u32),
						blocks_won_in_frame: 10,
						last_win_block: Some(10),
						frame_start_blocks_won_surplus: 0
					},
					MinerNonceScoring {
						nonce: U256::from(101u32),
						blocks_won_in_frame: 10,
						last_win_block: Some(11),
						frame_start_blocks_won_surplus: 0
					},
					MinerNonceScoring {
						nonce: U256::from(102u32),
						blocks_won_in_frame: 1,
						last_win_block: Some(1),
						frame_start_blocks_won_surplus: 0
					},
				],
			);
		});

		// should still be possible for anyone to win
		let mut winners = Vec::new();
		for i in 0..10 {
			let res =
				MiningSlots::get_winning_managed_authority(U256::from(140u32 + i), None, None);
			assert!(res.is_some(), "Should have a winning miner");
			assert_ne!(res.clone().unwrap().1, U256::zero());
			let account_id = res.unwrap().0.account_id;
			MiningSlots::record_block_author(account_id);
			if !winners.contains(&account_id) {
				winners.push(account_id);
			}
			if winners.len() == 3 {
				break;
			}
		}
		assert_eq!(winners.len(), 3, "All miners should have won at least once");
	});
}

#[test]
fn it_should_allow_a_tie() {
	TicksBetweenSlots::set(10);
	FramesPerMiningTerm::set(10);
	MinCohortSize::set(2);
	SlotBiddingStartAfterTicks::set(0);

	new_test_ext().execute_with(|| {
		System::set_block_number(14);

		IsNextSlotBiddingOpen::<Test>::set(true);
		ActiveMinersCount::<Test>::put(3);
		MinersByCohort::<Test>::mutate(1, |x| {
			let _ = x.try_push(MiningRegistration {
				account_id: 1,
				argonots: 100_000,
				bid: 1_000_000u32.into(),
				authority_keys: 1.into(),
				starting_frame_id: 1,
				external_funding_account: None,
				bid_at_tick: 10,
			});
			let _ = x.try_push(MiningRegistration {
				account_id: 2,
				argonots: 100_000,
				bid: 1_000_000u32.into(),
				authority_keys: 2.into(),
				starting_frame_id: 1,
				external_funding_account: None,
				bid_at_tick: 10,
			});
			let _ = x.try_push(MiningRegistration {
				account_id: 3,
				argonots: 100_000,
				bid: 1_000_000u32.into(),
				authority_keys: 3.into(),
				starting_frame_id: 1,
				external_funding_account: None,
				bid_at_tick: 10,
			});
		});
		AccountIndexLookup::<Test>::insert(1, (1, 0));
		AccountIndexLookup::<Test>::insert(2, (1, 1));
		AccountIndexLookup::<Test>::insert(3, (1, 2));
		MinerNonceScoringByCohort::<Test>::mutate(|x| {
			let _ = x.try_insert(
				1,
				bounded_vec![
					MinerNonceScoring {
						nonce: U256::from(100u32),
						blocks_won_in_frame: 1,
						last_win_block: Some(10),
						frame_start_blocks_won_surplus: 0
					},
					MinerNonceScoring {
						nonce: U256::from(101u32),
						blocks_won_in_frame: 1,
						last_win_block: Some(11),
						frame_start_blocks_won_surplus: 0
					},
					MinerNonceScoring {
						nonce: U256::from(102u32),
						blocks_won_in_frame: 1,
						last_win_block: Some(12),
						frame_start_blocks_won_surplus: 0
					},
				],
			);
		});

		let res1 = MiningSlots::get_winning_managed_authority(U256::from(150u32), None, None);
		assert!(res1.is_some(), "Should have a winning miner");
		let top_score = res1.unwrap().1;
		assert!(MiningSlots::get_winning_managed_authority(
			U256::from(150u32),
			None,
			Some(top_score)
		)
		.is_none());
		let res2 =
			MiningSlots::get_winning_managed_authority(U256::from(155u32), None, Some(top_score));
		assert!(res2.is_some(), "Should have a winning miner");
	});
}

#[test]
fn it_uses_the_lower_median_winning_bid_to_update_argonots_per_seat() {
	TicksBetweenSlots::set(10);
	FramesPerMiningTerm::set(10);
	MinCohortSize::set(10);
	MaxCohortSize::set(10);
	SlotBiddingStartAfterTicks::set(10);

	new_test_ext().execute_with(|| {
		ArgonotsPerMiningSeat::<Test>::set(999);
		NextFrameId::<Test>::set(5);
		set_average_microgons_per_argonot(4, 4 * MICROGONS_PER_ARGON);

		BidsForNextSlotCohort::<Test>::set(bounded_vec![
			MiningRegistration {
				account_id: 1,
				argonots: 0,
				bid: 100 * MICROGONS_PER_ARGON,
				authority_keys: 1.into(),
				starting_frame_id: 5,
				external_funding_account: None,
				bid_at_tick: 1,
			},
			MiningRegistration {
				account_id: 2,
				argonots: 0,
				bid: 80 * MICROGONS_PER_ARGON,
				authority_keys: 2.into(),
				starting_frame_id: 5,
				external_funding_account: None,
				bid_at_tick: 1,
			},
			MiningRegistration {
				account_id: 3,
				argonots: 0,
				bid: 60 * MICROGONS_PER_ARGON,
				authority_keys: 3.into(),
				starting_frame_id: 5,
				external_funding_account: None,
				bid_at_tick: 1,
			},
			MiningRegistration {
				account_id: 4,
				argonots: 0,
				bid: 20 * MICROGONS_PER_ARGON,
				authority_keys: 4.into(),
				starting_frame_id: 5,
				external_funding_account: None,
				bid_at_tick: 1,
			},
		]);

		MiningSlots::update_argonots_per_seat(5);

		assert_eq!(ArgonotsPerMiningSeat::<Test>::get(), 30 * MICROGONS_PER_ARGON);
	});
}

#[test]
fn it_keeps_argonots_per_seat_unchanged_when_there_are_no_winning_bids() {
	new_test_ext().execute_with(|| {
		ArgonotsPerMiningSeat::<Test>::set(77);
		NextFrameId::<Test>::set(5);
		set_average_microgons_per_argonot(4, 4 * MICROGONS_PER_ARGON);

		MiningSlots::update_argonots_per_seat(5);

		assert_eq!(ArgonotsPerMiningSeat::<Test>::get(), 77);
	});
}

#[test]
fn it_floors_argonots_per_seat_to_the_initial_value() {
	new_test_ext().execute_with(|| {
		let original_initial_argonots_per_seat = InitialArgonotsPerSeat::get();
		InitialArgonotsPerSeat::set(10 * MICROGONS_PER_ARGON);
		ArgonotsPerMiningSeat::<Test>::set(77);
		NextFrameId::<Test>::set(5);
		set_average_microgons_per_argonot(4, 4 * MICROGONS_PER_ARGON);

		BidsForNextSlotCohort::<Test>::set(bounded_vec![MiningRegistration {
			account_id: 1,
			argonots: 0,
			bid: MICROGONS_PER_ARGON,
			authority_keys: 1.into(),
			starting_frame_id: 5,
			external_funding_account: None,
			bid_at_tick: 1,
		}]);

		MiningSlots::update_argonots_per_seat(5);

		assert_eq!(ArgonotsPerMiningSeat::<Test>::get(), 10 * MICROGONS_PER_ARGON);
		InitialArgonotsPerSeat::set(original_initial_argonots_per_seat);
	});
}

#[test]
fn it_defaults_argonots_per_seat_to_the_initial_value() {
	new_test_ext().execute_with(|| {
		ArgonotsPerMiningSeat::<Test>::kill();

		assert_eq!(ArgonotsPerMiningSeat::<Test>::get(), InitialArgonotsPerSeat::get());
	});
}

#[test]
fn it_tracks_the_block_rewards() {
	TicksBetweenSlots::set(10);
	FramesPerMiningTerm::set(10);
	SlotBiddingStartAfterTicks::set(0);

	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		NextFrameId::<Test>::set(2);
		CurrentTick::set(1);
		System::set_block_number(10);
		IsNextSlotBiddingOpen::<Test>::set(true);
		// submit 10 bids
		set_ownership(1, 100_000);
		set_argons(1, 111_000_000);
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 110 * 1_000_000, 1.into(), None));

		CurrentTick::set(20);
		IsBlockVoteSeal::set(true);
		FrameRewardTicksRemaining::<Test>::set(1);
		System::initialize(&11, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(11);
		MiningSlots::on_finalize(11);
		assert_eq!(NextFrameId::<Test>::get(), 3);
		IsBlockVoteSeal::set(true);
		System::initialize(&12, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(12);
		MiningSlots::on_finalize(12);

		let nonce_scoring = MinerNonceScoringByCohort::<Test>::get();
		assert_eq!(nonce_scoring.get(&2).unwrap()[0].blocks_won_in_frame, 1);
	});
}

#[test]
fn it_uses_observed_auction_sizes_for_seat_forecasts() {
	FramesPerMiningTerm::set(10);
	MinCohortSize::set(10);
	MaxCohortSize::set(144);
	TargetPricePerSeat::set(1000 * MICROGONS_PER_ARGON);

	new_test_ext().execute_with(|| {
		for frame_id in 1..=10 {
			let (seats, bid) = if frame_id % 2 == 1 {
				(10, 1600 * MICROGONS_PER_ARGON)
			} else {
				(20, 800 * MICROGONS_PER_ARGON)
			};
			NextCohortSize::<Test>::put(seats as u32);
			let mut bids = BoundedVec::new();
			for seat in 0..seats {
				let account_id = frame_id * 100 + seat;
				bids.try_push(Registration::<Test> {
					account_id,
					argonots: 0,
					bid,
					authority_keys: account_id.into(),
					starting_frame_id: frame_id,
					external_funding_account: None,
					bid_at_tick: 1,
				})
				.unwrap();
			}
			BidsForNextSlotCohort::<Test>::put(bids);
			MiningSlots::start_new_frame(frame_id);
		}

		// Every auction collected 16,000 Argons. Weighting each auction equally by
		// price instead would report 1,200 Argons for the average winning seat.
		assert_eq!(ActiveMinersCount::<Test>::get(), 150);
		NextCohortSize::<Test>::put(57);
		let announced: BoundedBTreeMap<FrameId, u32, ConstU32<11>> =
			bounded_btree_map! { 11 => 49, 12 => 39, 13 => 30, 14 => 24, 15 => 19,
				16 => 14, 17 => 12, 18 => 12, 19 => 13, 20 => 13 };
		ScheduledCohortSizeChangeByFrame::<Test>::put(announced.clone());

		MiningSlots::adjust_number_of_seats();

		let schedule = ScheduledCohortSizeChangeByFrame::<Test>::get();
		assert_eq!(schedule.get(&21), Some(&16));
		assert_eq!(NextCohortSize::<Test>::get(), 57);
		for (frame_id, seats) in announced {
			assert_eq!(schedule.get(&frame_id), Some(&seats));
		}

		// A forecast made before an upgrade or an earlier invocation is also immutable.
		ScheduledCohortSizeChangeByFrame::<Test>::mutate(|schedule| {
			schedule.try_insert(21, 42).unwrap();
		});
		MiningSlots::adjust_number_of_seats();
		assert_eq!(ScheduledCohortSizeChangeByFrame::<Test>::get().get(&21), Some(&42));
	});
}

#[test]
fn it_limits_seat_forecasts_relative_to_observed_auction_sizes() {
	FramesPerMiningTerm::set(10);
	MinCohortSize::set(10);
	MaxCohortSize::set(144);
	TargetPricePerSeat::set(1000 * MICROGONS_PER_ARGON);

	for (seats, argons_per_seat, forecast) in [
		(20, 1000, 20),
		(20, 3000, 24),
		(20, 200, 16),
		(10, 200, 10),
		(144, 3000, 144),
		(0, 0, 10),
		(21, 1050, 22),
	] {
		new_test_ext().execute_with(|| {
			MiningSlots::adjust_number_of_seats();
			assert!(ScheduledCohortSizeChangeByFrame::<Test>::get().is_empty());

			NextCohortSize::<Test>::put(seats as u32);
			let mut bids = BoundedVec::new();
			for seat in 0..seats {
				bids.try_push(Registration::<Test> {
					account_id: seat,
					argonots: 0,
					bid: argons_per_seat * MICROGONS_PER_ARGON,
					authority_keys: seat.into(),
					starting_frame_id: 1,
					external_funding_account: None,
					bid_at_tick: 1,
				})
				.unwrap();
			}
			BidsForNextSlotCohort::<Test>::put(bids);
			MiningSlots::start_new_frame(1);
			NextCohortSize::<Test>::put(57);

			MiningSlots::adjust_number_of_seats();

			assert_eq!(ScheduledCohortSizeChangeByFrame::<Test>::get().get(&12), Some(&forecast));
			assert_eq!(NextCohortSize::<Test>::get(), 57);
		});
	}
}

#[test]
fn it_keeps_empty_and_retired_auctions_in_the_price_history() {
	MinCohortSize::set(10);
	MaxCohortSize::set(144);
	TargetPricePerSeat::set(1000 * MICROGONS_PER_ARGON);

	for (retained_frames, scheduled_frame) in [(10, 14), (2, 6)] {
		FramesPerMiningTerm::set(retained_frames);
		new_test_ext().execute_with(|| {
			NextCohortSize::<Test>::put(20);
			for frame_id in 1..=3 {
				let mut bids = BoundedVec::new();
				if frame_id < 3 {
					for seat in 0..20 {
						let account_id = frame_id * 100 + seat;
						bids.try_push(Registration::<Test> {
							account_id,
							argonots: 0,
							bid: 1000 * MICROGONS_PER_ARGON,
							authority_keys: account_id.into(),
							starting_frame_id: frame_id,
							external_funding_account: None,
							bid_at_tick: 1,
						})
						.unwrap();
					}
				}
				BidsForNextSlotCohort::<Test>::put(bids);
				MiningSlots::start_new_frame(frame_id);
			}

			MiningSlots::adjust_number_of_seats();

			assert_eq!(
				ScheduledCohortSizeChangeByFrame::<Test>::get().get(&scheduled_frame),
				Some(&13)
			);
		});
	}
}

#[test]
fn it_adjusts_mining_seats() {
	TicksBetweenSlots::set(10);
	FramesPerMiningTerm::set(10);
	MinCohortSize::set(10);
	MaxCohortSize::set(1000);
	SlotBiddingStartAfterTicks::set(10);
	TargetPricePerSeat::set(100 * 1_000_000);

	new_test_ext().execute_with(|| {
		System::set_block_number(10);
		ArgonotsPerMiningSeat::<Test>::set(100_000);
		IsNextSlotBiddingOpen::<Test>::set(true);
		// submit 10 bids
		for i in 0..10 {
			set_ownership(i, 100_000);
			set_argons(i, 111_000_000);
			assert_ok!(settle_public_bid(
				RuntimeOrigin::signed(i),
				110 * 1_000_000,
				1.into(),
				None
			));
		}

		CurrentTick::set(20);
		IsBlockVoteSeal::set(true);
		FrameRewardTicksRemaining::<Test>::set(1);
		System::initialize(&11, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(11);
		MiningSlots::on_finalize(11);
		assert_eq!(NextFrameId::<Test>::get(), 2);
		assert_eq!(
			AveragePricePerSeat::<Test>::get().to_vec(),
			vec![SeatPriceStats { seats: 10, total_bids: 1100 * MICROGONS_PER_ARGON }]
		);
		assert_eq!(NextCohortSize::<Test>::get(), 10);
		let expected_frame: FrameId = NextFrameId::<Test>::get() as FrameId + 10u64;
		let expected_schedule: BoundedBTreeMap<FrameId, u32, ConstU32<11>> =
			bounded_btree_map! { expected_frame => 11 };
		assert_eq!(ScheduledCohortSizeChangeByFrame::<Test>::get(), expected_schedule);

		for frame in 1..=11 {
			for i in 0..10 {
				let account = (((frame) * 10) as u32 + i).into();
				set_ownership(account, 100_000);
				set_argons(account, 111_000_000);
				assert_ok!(settle_public_bid(
					RuntimeOrigin::signed(account),
					110 * 1_000_000,
					1.into(),
					None
				));
			}

			CurrentTick::set(20 + frame * 10);
			FrameRewardTicksRemaining::<Test>::set(1);
			System::set_block_number(20 + frame * 10 - 1);
			System::initialize(&(20 + frame * 10), &System::parent_hash(), &Default::default());
			MiningSlots::on_initialize(20 + frame * 10);
			MiningSlots::on_finalize(20 + frame * 10);
			assert_eq!(NextFrameId::<Test>::get(), frame + 2);
		}
		// should have applied a single change now
		assert_eq!(NextFrameId::<Test>::get(), 13);
		assert_eq!(NextCohortSize::<Test>::get(), 11);
		assert!(!ScheduledCohortSizeChangeByFrame::<Test>::get().contains_key(&expected_frame));
		assert_eq!(ScheduledCohortSizeChangeByFrame::<Test>::get().len(), 11);
		assert_eq!(
			ScheduledCohortSizeChangeByFrame::<Test>::get().into_iter().next_back(),
			// Eleven seats were offered, but only ten won bids at 110 Argons each.
			Some((23, 11))
		);
		assert_eq!(AveragePricePerSeat::<Test>::get().len(), 10);
	});
}

#[test]
fn it_doesnt_accept_bids_until_first_slot() {
	TicksBetweenSlots::set(1440);
	FramesPerMiningTerm::set(10);
	MinCohortSize::set(10);
	MaxCohortSize::set(10);
	SlotBiddingStartAfterTicks::set(12_960);

	new_test_ext().execute_with(|| {
		let argonots_per_seat = 1_000;
		// use this test to ensure we can hold the entire ownership balance
		set_ownership(2, argonots_per_seat + ExistentialDeposit::get());
		ArgonotsPerMiningSeat::<Test>::set(argonots_per_seat);

		System::set_block_number(0);
		ElapsedTicks::set(12959);
		System::initialize(&1, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(1);
		MiningSlots::on_finalize(1);
		assert!(!IsNextSlotBiddingOpen::<Test>::get());

		// bidding will start on the first (block % 1440 == 0)
		ElapsedTicks::set(12960);
		System::set_block_number(12959);
		System::initialize(&12960, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(12960);
		MiningSlots::on_finalize(12960);
		assert_eq!(NextFrameId::<Test>::get(), 1);
		assert!(IsNextSlotBiddingOpen::<Test>::get());
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(2), 0, 1.into(), None));
		assert_eq!(ActiveMinersCount::<Test>::get(), 0);

		let next_divisible_period = 12960 + 1440;
		System::set_block_number(next_divisible_period - 1);
		ElapsedTicks::set(next_divisible_period);

		CurrentTick::set(next_divisible_period);
		System::initialize(&next_divisible_period, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(next_divisible_period);
		MiningSlots::on_finalize(next_divisible_period);
		assert_eq!(NextFrameId::<Test>::get(), 2);
		assert_eq!(FrameStartBlockNumbers::<Test>::get().to_vec(), vec![next_divisible_period]);
		assert_eq!(FrameStartTicks::<Test>::get().get(&1), Some(&next_divisible_period));
		assert!(IsNextSlotBiddingOpen::<Test>::get());
		assert_eq!(ActiveMinersCount::<Test>::get(), 1);
	});
}

#[test]
fn it_allows_zero_vrf_close_window_update_to_disable_vrf_closing() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		let starting_config = MiningConfig::<Test>::get();

		assert_ok!(MiningSlots::configure_mining_slot_delay(RuntimeOrigin::root(), None, Some(5)));
		assert_eq!(MiningConfig::<Test>::get().ticks_before_bid_end_for_vrf_close, 5);

		assert_ok!(MiningSlots::configure_mining_slot_delay(RuntimeOrigin::root(), None, Some(0)));
		assert_eq!(MiningConfig::<Test>::get().ticks_before_bid_end_for_vrf_close, 0);
		System::assert_last_event(
			Event::MiningConfigurationUpdated {
				slot_bidding_start_after_ticks: starting_config.slot_bidding_start_after_ticks,
				ticks_between_slots: starting_config.ticks_between_slots,
				ticks_before_bid_end_for_vrf_close: 0,
			}
			.into(),
		);
	});
}

#[test]
fn it_can_change_the_compute_mining_block() {
	SlotBiddingStartAfterTicks::set(12_960);

	new_test_ext().execute_with(|| {
		System::set_block_number(1);

		MiningSlots::on_initialize(1);
		MiningSlots::on_finalize(1);
		let starting_config = MiningConfig::<Test>::get();
		assert_ok!(MiningSlots::configure_mining_slot_delay(
			RuntimeOrigin::root(),
			Some(12961),
			Some(15)
		));
		assert_eq!(MiningConfig::<Test>::get().slot_bidding_start_after_ticks, 12961);
		System::assert_last_event(
			Event::MiningConfigurationUpdated {
				slot_bidding_start_after_ticks: 12961,
				ticks_between_slots: starting_config.ticks_between_slots,
				ticks_before_bid_end_for_vrf_close: 15,
			}
			.into(),
		);
	});
}

#[test]
fn it_should_rotate_grandpas() {
	SlotBiddingStartAfterTicks::set(100);
	GrandpaRotationFrequency::set(4);

	new_test_ext().execute_with(|| {
		ElapsedTicks::set(1);
		CurrentTick::set(1);
		NextFrameId::<Test>::set(1);
		MiningSlots::on_initialize(1);
		MiningSlots::on_finalize(1);
		assert_eq!(NextFrameId::<Test>::get(), 1);
		// genesis rotate
		assert_eq!(GrandaRotations::get(), vec![0]);

		ElapsedTicks::set(4);
		CurrentTick::set(4);
		System::set_block_number(3);
		System::initialize(&4, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(4);
		MiningSlots::on_finalize(4);
		assert_eq!(GrandaRotations::get(), vec![0, 0]);

		CurrentTick::set(100);
		ElapsedTicks::set(100);
		assert_eq!(MiningSlots::frame_1_begins_tick(), 100 + TicksBetweenSlots::get());
		assert_eq!(MiningSlots::get_newly_started_frame(), None);
		CurrentTick::set(100 + TicksBetweenSlots::get());
		ElapsedTicks::set(100 + TicksBetweenSlots::get());
		System::initialize(&5, &System::parent_hash(), &Default::default());
		MiningSlots::on_initialize(5);
		assert_eq!(MiningSlots::get_newly_started_frame(), Some(1));
		MiningSlots::on_finalize(5);
		assert_eq!(GrandaRotations::get(), vec![0, 0, 1]);
	});
}

#[test]
fn frame_reward_ticks_decrement_once_per_block_when_no_new_frame() {
	new_test_ext().execute_with(|| {
		System::initialize(&1, &System::parent_hash(), &Default::default());
		NextFrameId::<Test>::set(2);
		ActiveMinersCount::<Test>::set(0);
		FrameRewardTicksRemaining::<Test>::set(5);

		MiningSlots::on_initialize(1);
		assert_eq!(FrameRewardTicksRemaining::<Test>::get(), 4);

		MiningSlots::on_finalize(1);
		assert_eq!(FrameRewardTicksRemaining::<Test>::get(), 4);
	});
}

#[test]
fn it_allows_a_bidder_to_use_their_full_balance() {
	ExistentialDeposit::set(10_000);
	new_test_ext().execute_with(|| {
		set_argons(1, 1_000_000);
		set_ownership(1, 1_000_000);

		IsNextSlotBiddingOpen::<Test>::set(true);
		ArgonotsPerMiningSeat::<Test>::set(10_000);
		// ### Use most of balance
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 900_000, 1.into(), None));

		assert_eq!(Balances::free_balance(1), 100_000);
		assert_eq!(System::providers(&1), 3);

		// Can send the rest
		assert_ok!(Balances::transfer_allow_death(RuntimeOrigin::signed(1), 2, 100_000));
		assert!(System::account_exists(&1));

		set_argons(2, 1_000_000);
		set_ownership(2, 10_000);
		System::inc_account_nonce(2);
		// ### Use all of argonots and balance
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(2), 1_000_000, 2.into(), None));
		assert_eq!(Balances::free_balance(2), 0);
		assert_eq!(System::providers(&2), 1);
		assert!(System::account_exists(&2));
		assert_eq!(System::account_nonce(2), 1);

		// verify account is still here
		assert_eq!(
			System::account(2),
			AccountInfo {
				nonce: 1,
				consumers: 1,
				providers: 1,
				sufficients: 0,
				data: AccountData { free: 0, reserved: 0, flags: ExtraFlags::default(), frozen: 0 },
			}
		);
		assert_eq!(Ownership::free_balance(2), 0);
		assert_eq!(Ownership::total_balance(&2), 10_000);
		assert_eq!(MiningSlots::bid_pool_balance(), 1_900_000);
	});
}

#[test]
fn bid_pool_account_survives_full_refund() {
	ExistentialDeposit::set(10_000);
	let bid_pool_account_id = BidPoolAccountId::get();

	new_test_ext().execute_with(|| {
		IsNextSlotBiddingOpen::<Test>::set(true);
		ArgonotsPerMiningSeat::<Test>::set(10_000);

		set_argons(1, 1_000_000);
		set_ownership(1, 10_000);

		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 1_000_000, 1.into(), None));
		assert_eq!(Balances::free_balance(bid_pool_account_id), 1_000_000);
		let provider_count = System::providers(&bid_pool_account_id);
		assert!(provider_count >= 2);

		let registration = BidsForNextSlotCohort::<Test>::get()[0].clone();
		assert_ok!(MiningSlots::release_failed_bid(&registration));

		assert_eq!(Balances::free_balance(bid_pool_account_id), 0);
		assert!(System::account_exists(&bid_pool_account_id));
		assert!(System::providers(&bid_pool_account_id) >= 2);
	});
}

// Range-auction fixtures explicitly enable the new rules; earlier tests cover the deployed
// fixed-price path that remains active until the upgrade's auction boundary.
fn settle_public_bid(
	origin: RuntimeOrigin,
	amount: u128,
	keys: MockSessionKeys,
	miner: Option<u64>,
) -> DispatchResult {
	MiningSlots::bid(origin, amount, keys, miner, None, None)
}

const CENT: u128 = 10_000;
const A: u128 = MICROGONS_PER_ARGON;

#[test]
fn legacy_auction_rejects_unchanged_and_reduced_bids_after_upgrade() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		NextFrameId::<Test>::put(2);
		NextCohortSize::<Test>::put(2);
		IsNextSlotBiddingOpen::<Test>::put(true);
		HistoricalBidsPerSlot::<Test>::set(bounded_vec![
			argon_primitives::block_seal::MiningBidStats::default()
		]);
		for account in [1, 2] {
			set_argons(account, 100 * A);
			set_ownership(account, 1000);
			assert_ok!(settle_public_bid(
				RuntimeOrigin::signed(account),
				10 * A,
				account.into(),
				None
			));
		}
		StorageVersion::new(11).put::<MiningSlots>();
		MiningSlots::on_runtime_upgrade();
		assert!(!MiningSlots::range_auction_enabled());
		let cohort = BidsForNextSlotCohort::<Test>::get();
		let history = HistoricalBidsPerSlot::<Test>::get();
		let balance = Balances::free_balance(1);
		let pool = Balances::free_balance(BidPoolAccountId::get());
		let held = Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1);
		for amount in [10 * A - CENT, 10 * A] {
			assert_noop!(
				settle_public_bid(RuntimeOrigin::signed(1), amount, 99.into(), None),
				Error::<Test>::BidCannotBeReduced
			);
			assert_eq!(BidsForNextSlotCohort::<Test>::get(), cohort);
			assert_eq!(HistoricalBidsPerSlot::<Test>::get(), history);
			assert_eq!(Balances::free_balance(1), balance);
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), pool);
			assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), held);
		}
		assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), 10 * A + CENT, 99.into(), None));
		assert_eq!(BidsForNextSlotCohort::<Test>::get()[0].authority_keys, 99.into());
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bids_count, 3);
		assert_eq!(Balances::free_balance(1), balance - CENT);
	});
}

fn commit_range(account: u64, low: u128, high: u128) {
	commit_funded_range(account, account, low, high);
}
fn commit_funded_range(funding: u64, account: u64, low: u128, high: u128) {
	let hash = MiningSlots::bid_commitment(
		NextFrameId::<Test>::get(),
		&funding,
		&account,
		low,
		high,
		&account.into(),
		[account as u8; 32],
	);
	assert_ok!(MiningSlots::bid(
		RuntimeOrigin::signed(funding),
		low,
		MockSessionKeys::from(account),
		Some(account),
		Some(NextFrameId::<Test>::get()),
		Some(hash)
	));
}
fn reveal_range(account: u64, _bid: u128, high: u128) {
	assert_ok!(MiningSlots::bid_max(
		RuntimeOrigin::signed(account),
		high,
		Some([account as u8; 32]),
		None,
		NextFrameId::<Test>::get()
	));
}
fn settle_batch(block: u64) {
	System::set_block_number(block + u64::from(BidRevealBlocks::get()));
	assert_ok!(MiningSlots::settle_bids(block));
}
fn paid(account: u64) -> Option<u128> {
	BidsForNextSlotCohort::<Test>::get()
		.iter()
		.find(|r| r.account_id == account)
		.map(|r| r.bid)
}
fn seed_ranges(ranges: &[(u64, u128, u128)]) {
	for &(account, low, high) in ranges {
		commit_range(account, low, high);
	}
	System::set_block_number(2);
	for &(account, low, high) in ranges {
		reveal_range(account, low, high);
	}
	settle_batch(1);
}

#[test]
fn bid_max_rejects_a_stale_reveal_after_frame_rollover() {
	new_test_ext().execute_with(|| {
		auction_lifecycle_setup();
		let old_frame = NextFrameId::<Test>::get();
		auction_block(1, || {
			commit_range(1, 10 * A, 100 * A);
			assert_ok!(MiningSlots::bid(
				RuntimeOrigin::signed(2),
				200 * A,
				2.into(),
				None,
				Some(old_frame),
				None
			));
		});
		let old_hash = crate::PendingBids::<Test>::get(1).unwrap().max_hash;
		let stale_reveal = RuntimeCall::MiningSlots(crate::Call::bid_max {
			max: 100 * A,
			salt: Some([1; 32]),
			mining_account_id: None,
			target_frame_id: old_frame,
		});
		// The unrevealed bid loses, so the miner can bid again in the following auction.
		advance_auction_to(40);
		let current_frame = NextFrameId::<Test>::get();
		assert_eq!(current_frame, old_frame + 1);
		assert!(AccountIndexLookup::<Test>::get(1).is_none());
		assert!(!crate::PendingBids::<Test>::contains_key(1));
		auction_block(41, || commit_range(1, 10 * A, 100 * A));
		let pending = crate::PendingBids::<Test>::get(1).unwrap();
		assert_eq!(pending.frame, current_frame);
		assert_ne!(pending.max_hash, old_hash);
		auction_block(42, || {
			// Reused maximum/salt values must not let an old-frame request reveal the new bid.
			assert_noop!(
				stale_reveal.dispatch(RuntimeOrigin::signed(1)),
				Error::<Test>::WrongBidFrame
			);
			assert!(crate::PendingBids::<Test>::get(1).unwrap().max.is_none());
			assert_ok!(RuntimeCall::MiningSlots(crate::Call::bid_max {
				max: 100 * A,
				salt: Some([1; 32]),
				mining_account_id: None,
				target_frame_id: current_frame,
			})
			.dispatch(RuntimeOrigin::signed(1)));
			assert_eq!(crate::PendingBids::<Test>::get(1).unwrap().max, Some(100 * A));
		});
		advance_auction_to(46);
		assert_eq!(paid(1), Some(10 * A));
		assert!(!crate::PendingBids::<Test>::contains_key(1));
	});
}

#[test]
fn auction_hooks_preserve_renewal_collateral_until_retirement() {
	for (live, renewal_collateral) in [(false, 50), (false, 150), (true, 50), (true, 150)] {
		new_test_ext().execute_with(|| {
			auction_lifecycle_setup();
			if live {
				crate::LiveAuctionStartAt::<Test>::put(0);
			}
			let initial_balance = Balances::free_balance(1);
			let reason = HoldReason::RegisterAsMiner.into();
			auction_block(1, || commit_range(1, 10 * A, 100 * A));
			auction_block(2, || reveal_range(1, 10 * A, 100 * A));
			advance_auction_to(40);
			assert_eq!(AccountIndexLookup::<Test>::get(1), Some((2, 0)));
			assert_eq!(Ownership::balance_on_hold(&reason, &1), 100);
			assert_eq!(MinersByCohort::<Test>::get(2)[0].argonots, 100);

			advance_auction_to(80);
			assert_eq!(NextFrameId::<Test>::get(), 4);
			ArgonotsPerMiningSeat::<Test>::put(renewal_collateral);
			auction_block(81, || commit_range(1, 20 * A, 200 * A));
			assert_eq!(Ownership::balance_on_hold(&reason, &1), 100.max(renewal_collateral));
			auction_block(82, || reveal_range(1, 20 * A, 200 * A));
			advance_auction_to(91);
			assert_eq!(paid(1), Some(20 * A));
			assert_eq!(AccountIndexLookup::<Test>::get(1), Some((2, 0)));
			assert_eq!(Ownership::balance_on_hold(&reason, &1), 100.max(renewal_collateral));
			assert_eq!(Balances::free_balance(1), initial_balance - 30 * A);
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 30 * A);
			assert!(crate::PendingBids::<Test>::iter().next().is_none());
			assert!(crate::BidBatches::<Test>::iter().next().is_none());

			advance_auction_to(120);
			assert!(MinersByCohort::<Test>::get(2).is_empty());
			assert_eq!(AccountIndexLookup::<Test>::get(1), Some((4, 0)));
			assert_eq!(MinersByCohort::<Test>::get(4)[0].argonots, renewal_collateral);
			assert_eq!(Ownership::balance_on_hold(&reason, &1), renewal_collateral);
			assert!(BidsForNextSlotCohort::<Test>::get().is_empty());
			assert!(crate::StandingBids::<Test>::iter().next().is_none());

			advance_auction_to(200);
			assert!(MinersByCohort::<Test>::get(4).is_empty());
			assert!(AccountIndexLookup::<Test>::get(1).is_none());
			assert_eq!(ActiveMinersCount::<Test>::get(), 0);
			assert_eq!(Ownership::balance_on_hold(&reason, &1), 0);
			assert_eq!(Ownership::free_balance(1), 1000);
		});
	}
}

#[test]
fn auction_hooks_preserve_displaced_renewal_collateral_for_pending_replacement() {
	for replacement_wins in [false, true] {
		new_test_ext().execute_with(|| {
			auction_lifecycle_setup();
			let initial_balance = Balances::free_balance(1);
			let challenger_balance = Balances::free_balance(2);
			let reason = HoldReason::RegisterAsMiner.into();
			auction_block(1, || commit_range(1, 10 * A, 100 * A));
			auction_block(2, || reveal_range(1, 10 * A, 100 * A));
			advance_auction_to(80);
			ArgonotsPerMiningSeat::<Test>::put(150);
			auction_block(81, || commit_range(1, 10 * A, 100 * A));
			auction_block(82, || reveal_range(1, 10 * A, 100 * A));
			advance_auction_to(91);
			assert_eq!(paid(1), Some(10 * A));
			assert_eq!(Ownership::balance_on_hold(&reason, &1), 150);
			auction_block(92, || {
				assert_ok!(MiningSlots::bid(
					RuntimeOrigin::signed(2),
					150 * A,
					2.into(),
					None,
					Some(4),
					None
				));
			});
			auction_block(93, || {
				commit_range(1, 150 * A + CENT, 200 * A);
				if !replacement_wins {
					assert_ok!(MiningSlots::bid(
						RuntimeOrigin::signed(3),
						250 * A,
						3.into(),
						None,
						Some(4),
						None
					));
				}
			});
			auction_block(94, || reveal_range(1, 150 * A + CENT, 200 * A));
			let challenger_settlement = 92 + u64::from(BidRevealBlocks::get());
			advance_auction_to(challenger_settlement);
			assert_eq!(paid(1), None);
			assert_eq!(paid(2), Some(150 * A));
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 160 * A);
			assert_eq!(Balances::free_balance(1), initial_balance - 10 * A);
			assert_eq!(Ownership::balance_on_hold(&reason, &1), 150);
			assert_eq!(crate::PendingBids::<Test>::get(1).unwrap().extra_argonots, 50);
			assert_eq!(AccountIndexLookup::<Test>::get(1), Some((2, 0)));

			advance_auction_to(challenger_settlement + 1);
			let winner = if replacement_wins { 1 } else { 3 };
			let final_bid = if replacement_wins { 150 * A + CENT } else { 250 * A };
			assert_eq!(paid(winner), Some(final_bid));
			assert_eq!(
				Ownership::balance_on_hold(&reason, &1),
				if replacement_wins { 150 } else { 100 }
			);
			assert_eq!(Ownership::balance_on_hold(&reason, &2), 0);
			assert_eq!(Ownership::balance_on_hold(&reason, &winner), 150);
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 10 * A + final_bid);
			assert_eq!(
				Balances::free_balance(1),
				initial_balance - 10 * A - if replacement_wins { final_bid } else { 0 }
			);
			assert_eq!(Balances::free_balance(2), challenger_balance);
			assert!(crate::PendingBids::<Test>::iter().next().is_none());
			assert!(crate::BidBatches::<Test>::iter().next().is_none());

			advance_auction_to(120);
			assert!(MinersByCohort::<Test>::get(2).is_empty());
			assert_eq!(MinersByCohort::<Test>::get(4)[0].account_id, winner);
			assert_eq!(AccountIndexLookup::<Test>::get(winner), Some((4, 0)));
			assert_eq!(
				Ownership::balance_on_hold(&reason, &1),
				if replacement_wins { 150 } else { 0 }
			);
			assert!(crate::StandingBids::<Test>::iter().next().is_none());
			advance_auction_to(200);
			assert_eq!(Ownership::balance_on_hold(&reason, &1), 0);
			assert_eq!(Ownership::balance_on_hold(&reason, &2), 0);
			assert_eq!(Ownership::balance_on_hold(&reason, &winner), 0);
			assert_eq!(Ownership::free_balance(1), 1000);
			assert_eq!(Ownership::free_balance(2), 1000);
			assert_eq!(Ownership::free_balance(winner), 1000);
			assert_eq!(ActiveMinersCount::<Test>::get(), 0);
		});
	}
}

#[test]
fn auction_same_block_competition_and_later_reactive_bids() {
	for reverse in [false, true] {
		new_test_ext().execute_with(|| {
			auction_setup(10);
			let mut ranges = (1..=9).map(|a| (a, 1000 * A, 2000 * A)).collect::<Vec<_>>();
			ranges.push((10, 1000 * A, 1000 * A));
			seed_ranges(&ranges);
			System::set_block_number(12);
			commit_range(11, 1000 * A + CENT, 1500 * A);
			commit_range(12, 1000 * A + CENT, 1400 * A);
			System::set_block_number(13);
			// This later bid arrives while the earlier batch has NOT settled.
			assert_ok!(MiningSlots::bid(
				RuntimeOrigin::signed(13),
				1500 * A - CENT,
				13.into(),
				None,
				Some(NextFrameId::<Test>::get()),
				None
			));
			if reverse {
				reveal_range(12, 1000 * A + CENT, 1400 * A);
				reveal_range(11, 1000 * A + CENT, 1500 * A);
			} else {
				reveal_range(11, 1000 * A + CENT, 1500 * A);
				reveal_range(12, 1000 * A + CENT, 1400 * A);
			}
			settle_batch(12);
			assert_eq!(paid(11), Some(1400 * A + CENT));
			assert_eq!(paid(12), None);
			assert!(BidsForNextSlotCohort::<Test>::get().iter().all(|r| r.bid == 1400 * A + CENT));
			let pool_before = Balances::free_balance(BidPoolAccountId::get());
			settle_batch(13);
			assert_eq!(paid(13), None);
			assert_eq!(paid(11), Some(1400 * A + CENT));
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), pool_before);
			assert_eq!(crate::StandingBids::<Test>::get(11).unwrap().max, 1500 * A);
		});
	}
}

#[test]
fn auction_ten_tick_frames_accept_bids_after_empty_bootstrap() {
	TicksBetweenSlots::set(10);
	SlotBiddingStartAfterTicks::set(0);
	new_test_ext().execute_with(|| {
		crate::AuctionRulesStartAt::<Test>::put(0);
		set_argons(1, 1000 * A);
		set_ownership(1, 1000);
		for block in 1..=10 {
			auction_block(block, || {});
		}
		assert_eq!(NextFrameId::<Test>::get(), 2);
		assert_eq!(ActiveMinersCount::<Test>::get(), 0);

		auction_block(11, || commit_range(1, A, 2 * A));
		for block in 12..=20 {
			auction_block(block, || {
				if block == 14 {
					assert!(!IsNextSlotBiddingOpen::<Test>::get());
				}
				if block == 16 {
					assert!(crate::PendingBids::<Test>::contains_key(1));
					assert_eq!(paid(1), None);
					reveal_range(1, A, 2 * A);
				}
			});
			if block == 16 {
				assert!(!crate::PendingBids::<Test>::contains_key(1));
				assert_eq!(paid(1), Some(A));
			}
		}
		assert_eq!(NextFrameId::<Test>::get(), 3);
		assert_eq!(AccountIndexLookup::<Test>::get(1), Some((2, 0)));
		assert_eq!(ActiveMinersCount::<Test>::get(), 1);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), A);
	});
}

#[test]
fn auction_max_window_and_unrevealed_base_bids() {
	new_test_ext().execute_with(|| {
		auction_setup(2);
		let last_reveal_block = 1 + u64::from(BidRevealBlocks::get());
		commit_range(1, 10 * CENT, 20 * CENT);
		commit_range(2, 10 * CENT, 30 * CENT);
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 20 * CENT, Some([1; 32]), None, 2),
			Error::<Test>::InvalidRevealBlock
		);
		System::set_block_number(2);
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 20 * CENT, Some([8; 32]), None, 2),
			Error::<Test>::InvalidBidCommitment
		);
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 21 * CENT, Some([1; 32]), None, 2),
			Error::<Test>::InvalidBidCommitment
		);
		IsNextSlotBiddingOpen::<Test>::put(false);
		System::set_block_number(last_reveal_block - 1);
		assert_noop!(MiningSlots::settle_bids(1), Error::<Test>::BatchNotMature);
		System::set_block_number(last_reveal_block);
		reveal_range(1, 10 * CENT, 20 * CENT);
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 20 * CENT, Some([1; 32]), None, 2),
			Error::<Test>::BidAlreadyRevealed
		);
		MiningSlots::on_finalize(last_reveal_block);
		assert_eq!(paid(2), Some(10 * CENT));
		assert_eq!(paid(1), Some(10 * CENT));
		assert!(!crate::PendingBids::<Test>::contains_key(2));
		System::set_block_number(last_reveal_block + 1);
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(2), 30 * CENT, Some([2; 32]), None, 2),
			Error::<Test>::MissingBidCommitment
		);
	});
	new_test_ext().execute_with(|| {
		auction_setup(1);
		commit_range(1, CENT, 2 * CENT);
		System::set_block_number(2 + u64::from(BidRevealBlocks::get()));
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 2 * CENT, Some([1; 32]), None, 2),
			Error::<Test>::InvalidRevealBlock
		);
	});
}

#[test]
fn auction_bid_stats_count_submissions_and_automatic_increases() {
	new_test_ext().execute_with(|| {
		auction_setup(2);
		HistoricalBidsPerSlot::<Test>::set(bounded_vec![
			argon_primitives::block_seal::MiningBidStats::default()
		]);
		commit_range(1, 90 * A, 150 * A);
		commit_range(2, 90 * A, 100 * A);
		commit_range(3, 10 * A, 20 * A);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bids_count, 3);
		System::set_block_number(2);
		for (account, low, high) in
			[(1, 90 * A, 150 * A), (2, 90 * A, 100 * A), (3, 10 * A, 20 * A)]
		{
			reveal_range(account, low, high);
		}
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bids_count, 3);
		settle_batch(1);
		assert_eq!(paid(3), None);
		let stats = HistoricalBidsPerSlot::<Test>::get()[0].clone();
		assert_eq!(stats.bids_count, 3);
		assert_eq!(stats.bid_amount_min, 90 * A);
		assert_eq!(stats.bid_amount_max, 90 * A);
		assert_eq!(stats.bid_amount_sum, 180 * A);

		System::set_block_number(12);
		commit_range(4, 100 * A + CENT, 125 * A);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bids_count, 4);
		System::set_block_number(13);
		reveal_range(4, 100 * A + CENT, 125 * A);
		settle_batch(12);
		assert_eq!(paid(1), Some(100 * A + CENT));
		let stats = HistoricalBidsPerSlot::<Test>::get()[0].clone();
		assert_eq!(stats.bids_count, 5);
		assert_eq!(stats.bid_amount_sum, 380 * A + 2 * CENT);

		System::set_block_number(23);
		commit_range(5, 125 * A + CENT, 140 * A);
		System::set_block_number(24);
		reveal_range(5, 125 * A + CENT, 140 * A);
		settle_batch(23);
		assert_eq!(paid(1), Some(125 * A + CENT));
		let stats = HistoricalBidsPerSlot::<Test>::get()[0].clone();
		assert_eq!(stats.bids_count, 7);
		assert_eq!(stats.bid_amount_min, 90 * A);
		assert_eq!(stats.bid_amount_max, 125 * A + CENT);
		assert_eq!(stats.bid_amount_sum, 630 * A + 4 * CENT);

		// This replacement queues successfully but is no longer funded at settlement.
		System::set_block_number(34);
		commit_range(1, 150 * A + CENT, 200 * A);
		System::set_block_number(35);
		reveal_range(1, 150 * A + CENT, 200 * A);
		let spend = Balances::free_balance(1) - 1;
		assert_ok!(Balances::transfer(&1, &20, spend, Preservation::Protect));
		let history = HistoricalBidsPerSlot::<Test>::get();
		assert_eq!(history[0].bids_count, 8);
		settle_batch(34);
		assert_eq!(paid(1), Some(125 * A + CENT));
		assert_eq!(HistoricalBidsPerSlot::<Test>::get(), history);

		set_argons(6, 1);
		assert_noop!(
			MiningSlots::bid(RuntimeOrigin::signed(6), 200 * A, 6.into(), None, Some(2), None),
			Error::<Test>::InsufficientFunds
		);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get(), history);
	});
}

#[test]
fn auction_bid_stats_include_bootstrap_and_preserve_a_zero_accepted_minimum() {
	new_test_ext().execute_with(|| {
		auction_setup(2);
		NextFrameId::<Test>::put(1);
		assert!(HistoricalBidsPerSlot::<Test>::get().is_empty());
		commit_range(1, 0, 100 * A);
		commit_range(2, 10 * A, 20 * A);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get().len(), 1);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bids_count, 2);
		System::set_block_number(2);
		reveal_range(1, 0, 100 * A);
		reveal_range(2, 10 * A, 20 * A);
		settle_batch(1);
		let stats = HistoricalBidsPerSlot::<Test>::get()[0].clone();
		assert_eq!(stats.bid_amount_min, 0);
		assert_eq!(stats.bid_amount_max, 10 * A);
		assert_eq!(stats.bid_amount_sum, 10 * A);
		MiningSlots::start_new_frame(1);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[1], stats);
		System::set_block_number(12);
		commit_range(3, 5 * A, 100 * A);
		settle_batch(12);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bid_amount_min, 5 * A);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bids_count, 1);
	});
}

#[test]
fn auction_bid_stats_upgrade_preserves_legacy_price_initialization() {
	for initial_price in [0, 5 * A] {
		new_test_ext().execute_with(|| {
			auction_setup(2);
			crate::AuctionRulesStartAt::<Test>::put(3);
			assert_ok!(settle_public_bid(RuntimeOrigin::signed(1), initial_price, 1.into(), None));
			// The deployed runtime has the same stats layout, without this new flag.
			crate::HasAcceptedBidPrice::<Test>::kill();
			StorageVersion::new(11).put::<MiningSlots>();
			let history = HistoricalBidsPerSlot::<Test>::get();
			MiningSlots::on_runtime_upgrade();
			assert!(crate::HasAcceptedBidPrice::<Test>::get());
			assert_eq!(HistoricalBidsPerSlot::<Test>::get(), history);
			assert!(!MiningSlots::range_auction_enabled());
			assert_ok!(settle_public_bid(RuntimeOrigin::signed(2), 10 * A, 2.into(), None));
			let stats = HistoricalBidsPerSlot::<Test>::get()[0].clone();
			assert_eq!(stats.bids_count, 2);
			assert_eq!(stats.bid_amount_min, initial_price);
			assert_eq!(stats.bid_amount_sum, initial_price + 10 * A);
		});
	}
}

#[test]
fn auction_standing_maximum_reprices_without_owner_and_funding_caps_it() {
	new_test_ext().execute_with(|| {
		auction_setup(2);
		seed_ranges(&[(1, 90 * A, 150 * A), (2, 90 * A, 100 * A)]);
		System::set_block_number(12);
		commit_range(3, 100 * A + CENT, 125 * A);
		System::set_block_number(13);
		reveal_range(3, 100 * A + CENT, 125 * A);
		settle_batch(12);
		assert_eq!(paid(1), Some(100 * A + CENT));
		assert_eq!(paid(2), None);
		System::set_block_number(23);
		commit_range(4, 125 * A + CENT, 140 * A);
		System::set_block_number(24);
		reveal_range(4, 125 * A + CENT, 140 * A);
		settle_batch(23);
		assert_eq!(paid(1), Some(125 * A + CENT));
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 150 * A);
		assert_eq!(
			BidsForNextSlotCohort::<Test>::get()
				.iter()
				.map(|r| r.account_id)
				.collect::<Vec<_>>(),
			vec![1, 4]
		);

		// Spend the remaining balance: the paid floor survives, unfunded headroom does not.
		let spend = Balances::free_balance(1) - 1;
		assert_ok!(Balances::transfer(&1, &20, spend, Preservation::Protect));
		let pool = Balances::free_balance(BidPoolAccountId::get());
		System::set_block_number(34);
		commit_range(4, 125 * A + CENT, 140 * A);
		System::set_block_number(35);
		reveal_range(4, 125 * A + CENT, 140 * A);
		System::reset_events();
		settle_batch(34);

		// Miner 1's standing maximum is higher, but its funded maximum is only its paid bid.
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 150 * A);
		assert_eq!(
			BidsForNextSlotCohort::<Test>::get()
				.iter()
				.map(|r| (r.account_id, r.bid))
				.collect::<Vec<_>>(),
			vec![(4, 125 * A + CENT), (1, 125 * A + CENT)]
		);
		System::assert_has_event(
			Event::SlotBidderAdded { account_id: 4, bid_amount: 125 * A + CENT, index: 0 }.into(),
		);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), pool);
		assert_eq!(Balances::free_balance(1), 1);

		System::set_block_number(45);
		commit_range(5, 125 * A + 2 * CENT, 130 * A);
		System::set_block_number(46);
		reveal_range(5, 125 * A + 2 * CENT, 130 * A);
		settle_batch(45);
		assert_eq!(paid(1), None);
		assert_eq!(paid(5), Some(125 * A + 2 * CENT));
		assert_eq!(Balances::free_balance(1), 125 * A + CENT + 1);
	});
}

#[test]
fn auction_shared_wallet_and_spent_reveal_cannot_set_prices() {
	new_test_ext().execute_with(|| {
		auction_setup(1);
		set_argons(1, 150 * A + 1);
		assert_ok!(MiningSlots::bid(
			RuntimeOrigin::signed(1),
			150 * A,
			2.into(),
			Some(2),
			Some(NextFrameId::<Test>::get()),
			None
		));
		assert_ok!(MiningSlots::bid(
			RuntimeOrigin::signed(1),
			140 * A,
			3.into(),
			Some(3),
			Some(NextFrameId::<Test>::get()),
			None
		));
		settle_batch(1);
		assert_eq!(paid(2), Some(150 * A));
		assert_eq!(paid(3), None);
		assert_eq!(Balances::free_balance(1), 1);
	});
	new_test_ext().execute_with(|| {
		auction_setup(1);
		commit_range(1, 10 * A, 150 * A);
		commit_range(2, 10 * A, 140 * A);
		System::set_block_number(2);
		reveal_range(1, 10 * A, 150 * A);
		reveal_range(2, 10 * A, 140 * A);
		let spend = Balances::free_balance(2) - 1;
		assert_ok!(Balances::transfer(&2, &20, spend, Preservation::Protect));
		settle_batch(1);
		assert_eq!(paid(1), Some(10 * A));
		assert_eq!(paid(2), None);
	});
}

#[test]
fn auction_replacement_failure_preserves_original_and_eviction_refunds_credit() {
	new_test_ext().execute_with(|| {
		auction_setup(1);
		seed_ranges(&[(1, 10 * A, 100 * A)]);
		System::set_block_number(12);
		commit_range(1, 100 * A + CENT, 200 * A);
		System::set_block_number(13); // The unrevealed replacement competes at its higher public amount.
		settle_batch(12);
		assert_eq!(paid(1), Some(100 * A + CENT));
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 100 * A + CENT);
		System::set_block_number(23);
		assert_ok!(MiningSlots::bid(
			RuntimeOrigin::signed(2),
			150 * A,
			2.into(),
			None,
			Some(NextFrameId::<Test>::get()),
			None
		));
		System::set_block_number(24);
		commit_range(1, 150 * A + CENT, 200 * A);
		System::set_block_number(25);
		reveal_range(1, 150 * A + CENT, 200 * A);
		settle_batch(23);
		assert_eq!(paid(1), None);
		// Its existing collateral remains owned by the revealed replacement.
		assert!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1) > 0);
		settle_batch(24);
		assert_eq!(paid(1), Some(150 * A + CENT));
	});
}

#[test]
fn auction_hashless_replacements_preserve_or_raise_an_automatic_maximum() {
	for live in [false, true] {
		new_test_ext().execute_with(|| {
			auction_setup(1);
			seed_ranges(&[(1, 100 * A, 200 * A)]);
			if live {
				crate::LiveAuctionStartAt::<Test>::put(0);
			}
			let original = crate::StandingBids::<Test>::get(1).unwrap();
			let held = Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1);

			for (block, bid, max) in
				[(12, 150 * A, 200 * A), (23, 200 * A, 200 * A), (34, 250 * A, 250 * A)]
			{
				System::set_block_number(block);
				let previous_paid = paid(1);
				assert_ok!(MiningSlots::bid(
					RuntimeOrigin::signed(1),
					bid,
					99.into(),
					None,
					Some(2),
					None
				));
				assert_eq!(paid(1), previous_paid);
				if live {
					assert_ok!(MiningSlots::finalize_live_bids(block));
				} else {
					settle_batch(block);
				}

				let standing = crate::StandingBids::<Test>::get(1).unwrap();
				assert_eq!((standing.bid, standing.max, standing.fixed), (bid, max, false));
				assert_eq!(
					(standing.submitted_at, standing.position),
					(original.submitted_at, original.position)
				);
				assert_eq!(paid(1), Some(bid));
				assert_eq!(BidsForNextSlotCohort::<Test>::get()[0].authority_keys, 99.into());
				assert_eq!(Balances::free_balance(1), 10_000 * A - bid);
				assert_eq!(Balances::free_balance(BidPoolAccountId::get()), bid);
				assert_eq!(
					Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1),
					held
				);
				assert!(!crate::PendingBids::<Test>::contains_key(1));
			}

			let history = &HistoricalBidsPerSlot::<Test>::get()[0];
			assert_eq!(history.bids_count, 4);
			assert_eq!(history.bid_amount_sum, 700 * A);
			assert_ok!(MiningSlots::bid_max(RuntimeOrigin::signed(1), 300 * A, None, None, 2));
		});
	}
}

#[test]
fn live_hashless_replacement_continues_automatic_bidding_without_a_reveal() {
	new_test_ext().execute_with(|| {
		live_auction_setup(1);
		auction_block(1, || {
			commit_range(1, 100 * A, 200 * A);
			commit_range(2, 100 * A, 190 * A);
		});
		auction_block(2, || reveal_range(1, 100 * A, 200 * A));
		let original = crate::StandingBids::<Test>::get(1).unwrap();
		auction_block(3, || {
			assert_ok!(MiningSlots::bid(
				RuntimeOrigin::signed(1),
				150 * A,
				1.into(),
				None,
				Some(2),
				None
			));
			assert_noop!(
				MiningSlots::bid(RuntimeOrigin::signed(1), 160 * A, 1.into(), None, Some(2), None),
				Error::<Test>::DuplicateBidCommitment
			);
		});
		assert_eq!(paid(1), Some(150 * A));
		assert!(!crate::PendingBids::<Test>::contains_key(1));
		assert!(!crate::EligibleBids::<Test>::contains_key(1));
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 200 * A, Some([1; 32]), None, 2),
			Error::<Test>::MissingBidCommitment
		);

		auction_block(4, || reveal_range(2, 100 * A, 190 * A));
		assert_eq!(paid(1), Some(190 * A + CENT));
		assert_eq!(paid(2), None);
		let standing = crate::StandingBids::<Test>::get(1).unwrap();
		assert_eq!((standing.bid, standing.max, standing.fixed), (150 * A, 200 * A, false));
		assert_eq!(
			(standing.submitted_at, standing.position),
			(original.submitted_at, original.position)
		);
		assert_eq!(Balances::free_balance(1), 10_000 * A - 190 * A - CENT);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 190 * A + CENT);
		let history = &HistoricalBidsPerSlot::<Test>::get()[0];
		assert_eq!(history.bids_count, 4);
		assert_eq!(history.bid_amount_sum, 440 * A + CENT);

		advance_auction_to(9);
		assert_eq!(paid(1), Some(190 * A + CENT));
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 200 * A);
	});
}

#[test]
fn live_hashless_replacement_rechecks_the_paid_floor_and_incumbency() {
	for evict in [false, true] {
		for replace_first in [false, true] {
			new_test_ext().execute_with(|| {
				live_auction_setup(2);
				auction_block(1, || {
					commit_range(1, 100 * A, 300 * A);
					commit_range(2, 100 * A, 100 * A);
				});
				auction_block(2, || {
					reveal_range(1, 100 * A, 300 * A);
					reveal_range(2, 100 * A, 100 * A);
				});
				let max3 = if evict { 400 * A } else { 200 * A };
				let max4 = if evict { 450 * A } else { 150 * A };
				auction_block(3, || {
					commit_range(3, 101 * A, max3);
					commit_range(4, 150 * A, max4);
				});
				assert_eq!(paid(1), Some(101 * A + CENT));
				System::reset_events();

				auction_block(4, || {
					let replace = || {
						let bid = if evict { 500 * A } else { 120 * A };
						assert_ok!(MiningSlots::bid(
							RuntimeOrigin::signed(1),
							bid,
							99.into(),
							None,
							Some(2),
							None
						));
					};
					if replace_first {
						replace();
					}
					reveal_range(3, 101 * A, max3);
					reveal_range(4, 150 * A, max4);
					if !replace_first {
						replace();
					}
				});

				System::assert_has_event(Event::BidRejected { account_id: 1 }.into());
				assert!(!crate::PendingBids::<Test>::contains_key(1));
				assert!(!crate::EligibleBids::<Test>::contains_key(1));
				if evict {
					assert_eq!(paid(1), None);
					assert!(!crate::StandingBids::<Test>::contains_key(1));
					assert_eq!(Balances::free_balance(1), 10_000 * A);
					assert_eq!(
						Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1),
						0
					);
				} else {
					assert_eq!(paid(1), Some(150 * A + CENT));
					let standing = crate::StandingBids::<Test>::get(1).unwrap();
					assert_eq!(
						(standing.bid, standing.max, standing.fixed),
						(100 * A, 300 * A, false)
					);
					let cohort = BidsForNextSlotCohort::<Test>::get();
					assert_eq!(
						cohort.iter().find(|r| r.account_id == 1).unwrap().authority_keys,
						1.into()
					);
				}
			});
		}
	}
}

#[test]
fn live_hashless_replacement_preserves_the_offer_when_funding_is_spent() {
	new_test_ext().execute_with(|| {
		live_auction_setup(1);
		set_argons(1, 200 * A + 1);
		auction_block(1, || commit_range(1, 100 * A, 200 * A));
		auction_block(2, || reveal_range(1, 100 * A, 200 * A));
		let original = crate::StandingBids::<Test>::get(1).unwrap();
		auction_block(3, || {
			assert_noop!(
				MiningSlots::bid(RuntimeOrigin::signed(1), 99 * A, 1.into(), None, Some(2), None),
				Error::<Test>::BidCannotBeReduced
			);
			assert_ok!(MiningSlots::bid(
				RuntimeOrigin::signed(1),
				150 * A,
				99.into(),
				None,
				Some(2),
				None
			));
			assert_ok!(Balances::transfer(&1, &20, 100 * A, Preservation::Protect));
		});
		System::assert_has_event(Event::BidRejected { account_id: 1 }.into());
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().encode(), original.encode());
		assert_eq!(paid(1), Some(100 * A));
		assert_eq!(BidsForNextSlotCohort::<Test>::get()[0].authority_keys, 1.into());
		assert_eq!(Balances::free_balance(1), 1);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 100 * A);
		assert!(!crate::PendingBids::<Test>::contains_key(1));
		assert_noop!(
			MiningSlots::bid(RuntimeOrigin::signed(1), 150 * A, 1.into(), None, Some(2), None),
			Error::<Test>::InsufficientFunds
		);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bids_count, 2);
	});
}

#[test]
fn live_hashless_replacements_use_a_shared_funding_wallet() {
	new_test_ext().execute_with(|| {
		live_auction_setup(2);
		set_argons(1, 300 * A + 1);
		auction_block(1, || {
			for miner in [2, 3] {
				commit_funded_range(1, miner, 100 * A, 200 * A);
			}
			assert!(MiningSlots::has_outstanding_bids(&[9, 1]));
			assert!(!MiningSlots::has_outstanding_bids(&[2, 3]));
		});
		auction_block(2, || {
			for miner in [2, 3] {
				assert_ok!(MiningSlots::bid_max(
					RuntimeOrigin::signed(1),
					200 * A,
					Some([miner as u8; 32]),
					Some(miner),
					2
				));
			}
		});
		auction_block(3, || {
			for miner in [2, 3] {
				assert_ok!(MiningSlots::bid(
					RuntimeOrigin::signed(1),
					150 * A,
					miner.into(),
					Some(miner),
					Some(2),
					None
				));
			}
		});
		for miner in [2, 3] {
			assert_eq!(paid(miner), Some(150 * A));
			let standing = crate::StandingBids::<Test>::get(miner).unwrap();
			assert_eq!((standing.max, standing.fixed), (200 * A, false));
			assert!(!crate::PendingBids::<Test>::contains_key(miner));
		}
		assert_eq!(Balances::free_balance(1), 1);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 300 * A);
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 200);
	});
}

#[test]
fn auction_bid_max_updates_a_standing_ceiling_immediately() {
	new_test_ext().execute_with(|| {
		auction_setup(1);
		seed_ranges(&[(1, 100 * A, 200 * A)]);
		let original = BidsForNextSlotCohort::<Test>::get();
		let priority = crate::StandingBids::<Test>::get(1).unwrap();
		let balance = Balances::free_balance(1);
		let pool = Balances::free_balance(BidPoolAccountId::get());
		let held = Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1);
		let history = HistoricalBidsPerSlot::<Test>::get();

		for max in [150 * A, 300 * A, 100 * A] {
			assert_ok!(MiningSlots::bid_max(
				RuntimeOrigin::signed(1),
				max,
				Default::default(),
				None,
				2,
			));
			let standing = crate::StandingBids::<Test>::get(1).unwrap();
			assert_eq!(standing.max, max);
			System::assert_has_event(
				Event::BidMaxUpdated { account_id: 1, target_frame_id: 2, max }.into(),
			);
			assert_eq!(
				(standing.submitted_at, standing.position),
				(priority.submitted_at, priority.position)
			);
			assert_eq!(BidsForNextSlotCohort::<Test>::get(), original);
			assert_eq!(Balances::free_balance(1), balance);
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), pool);
			assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), held);
			assert_eq!(HistoricalBidsPerSlot::<Test>::get(), history);
			assert!(!crate::PendingBids::<Test>::contains_key(1));
		}
	});
}

#[test]
fn auction_bid_max_update_is_distinct_from_a_pending_reveal() {
	new_test_ext().execute_with(|| {
		auction_setup(1);
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 150 * A, None, None, 2),
			Error::<Test>::MissingStandingBid
		);
		commit_range(1, 100 * A, 200 * A);
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 150 * A, None, None, 2),
			Error::<Test>::DuplicateBidCommitment
		);
		System::set_block_number(2);
		reveal_range(1, 100 * A, 200 * A);
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 150 * A, None, None, 2),
			Error::<Test>::DuplicateBidCommitment
		);
		settle_batch(1);
		assert_ok!(MiningSlots::bid_max(RuntimeOrigin::signed(1), 150 * A, None, None, 2));
		// An old reveal must never be interpreted as an immediate update.
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 200 * A, Some([1; 32]), None, 2),
			Error::<Test>::MissingBidCommitment
		);
		System::set_block_number(12);
		commit_range(1, 100 * A, 300 * A);
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 120 * A, None, None, 2),
			Error::<Test>::DuplicateBidCommitment
		);
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 150 * A);
	});
}

#[test]
fn auction_bid_max_update_enforces_owner_frame_paid_floor_and_auction_window() {
	new_test_ext().execute_with(|| {
		auction_setup(1);
		seed_ranges(&[(1, 100 * A, 200 * A)]);
		for (funding, max, frame, error) in [
			(2, 150 * A, 2, Error::<Test>::CannotChangeFundingAccount),
			(1, 150 * A, 3, Error::<Test>::WrongBidFrame),
			(1, 99 * A, 2, Error::<Test>::BidCannotBeReduced),
			(1, 150 * A + 1, 2, Error::<Test>::InvalidBidAmount),
		] {
			assert_noop!(
				MiningSlots::bid_max(RuntimeOrigin::signed(funding), max, None, Some(1), frame),
				error
			);
		}
		for closed_state in 0..3 {
			IsNextSlotBiddingOpen::<Test>::put(closed_state != 0);
			crate::AuctionAdmissionClosed::<Test>::put(closed_state == 1);
			if closed_state == 2 {
				NewlyStartedFrameId::<Test>::put(2);
			}
			assert_noop!(
				MiningSlots::bid_max(RuntimeOrigin::signed(1), 150 * A, None, None, 2),
				Error::<Test>::SlotNotTakingBids
			);
		}
		IsNextSlotBiddingOpen::<Test>::put(true);
		NewlyStartedFrameId::<Test>::kill();
		crate::AuctionRulesStartAt::<Test>::put(3);
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 150 * A, None, None, 2),
			Error::<Test>::RangeAuctionNotActive
		);
		crate::AuctionRulesStartAt::<Test>::put(0);

		let spend = Balances::free_balance(1) - 1;
		assert_ok!(Balances::transfer(&1, &20, spend, Preservation::Protect));
		assert_ok!(MiningSlots::bid_max(RuntimeOrigin::signed(1), 300 * A, None, None, 2));
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 300 * A);
		// Reducing exposure remains possible after the wallet's available headroom is spent.
		assert_ok!(MiningSlots::bid_max(RuntimeOrigin::signed(1), 150 * A, None, None, 2));
		assert_ok!(MiningSlots::bid_max(RuntimeOrigin::signed(1), 100 * A, None, None, 2));
		assert_eq!(Balances::free_balance(1), 1);
		assert_eq!(paid(1), Some(100 * A));
	});
}

#[test]
fn auction_bid_max_update_uses_the_repriced_bid_and_caps_future_competition() {
	new_test_ext().execute_with(|| {
		auction_setup(2);
		seed_ranges(&[(1, 90 * A, 150 * A), (2, 90 * A, 100 * A)]);
		System::set_block_number(12);
		commit_range(3, 100 * A + CENT, 125 * A);
		System::set_block_number(13);
		reveal_range(3, 100 * A + CENT, 125 * A);
		settle_batch(12);
		assert_eq!(paid(1), Some(100 * A + CENT));
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 100 * A, None, None, 2),
			Error::<Test>::BidCannotBeReduced
		);
		assert_ok!(MiningSlots::bid_max(RuntimeOrigin::signed(1), 100 * A + CENT, None, None, 2));
		System::set_block_number(23);
		commit_range(4, 125 * A + CENT, 140 * A);
		System::set_block_number(24);
		reveal_range(4, 125 * A + CENT, 140 * A);
		settle_batch(23);
		assert_eq!(paid(1), None);
		assert_eq!(Balances::free_balance(1), 10_000 * A);
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 200 * A, None, None, 2),
			Error::<Test>::MissingStandingBid
		);
	});
}

#[test]
fn auction_bid_max_updates_share_wallet_headroom_without_moving_paid_funds() {
	new_test_ext().execute_with(|| {
		auction_setup(2);
		set_argons(1, 200 * A + 1);
		for miner in [2, 3] {
			commit_funded_range(1, miner, 10 * A, 100 * A);
		}
		System::set_block_number(2);
		for miner in [2, 3] {
			assert_ok!(MiningSlots::bid_max(
				RuntimeOrigin::signed(1),
				100 * A,
				Some([miner as u8; 32]),
				Some(miner),
				2
			));
		}
		settle_batch(1);
		assert_ok!(MiningSlots::bid_max(RuntimeOrigin::signed(1), 20 * A, None, Some(2), 2));
		assert_ok!(MiningSlots::bid_max(RuntimeOrigin::signed(1), 180 * A, None, Some(3), 2));
		assert_eq!(Balances::free_balance(1), 180 * A + 1);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 20 * A);
		System::set_block_number(12);
		commit_range(4, 20 * A + CENT, 170 * A);
		System::set_block_number(13);
		reveal_range(4, 20 * A + CENT, 170 * A);
		settle_batch(12);
		assert_eq!(paid(2), None);
		assert_eq!(paid(3), Some(20 * A + CENT));
		assert_eq!(paid(4), Some(20 * A + CENT));
		assert_eq!(crate::StandingBids::<Test>::get(3).unwrap().max, 180 * A);
		assert_eq!(Balances::free_balance(1), 180 * A + 1 - CENT);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 40 * A + 2 * CENT);
	});
}

#[test]
fn auction_bid_max_update_converts_a_public_bid_to_automatic_bidding() {
	new_test_ext().execute_with(|| {
		auction_setup(2);
		assert_ok!(MiningSlots::bid(
			RuntimeOrigin::signed(1),
			90 * A,
			1.into(),
			None,
			Some(2),
			None
		));
		commit_range(2, 90 * A, 100 * A);
		System::set_block_number(2);
		reveal_range(2, 90 * A, 100 * A);
		settle_batch(1);
		assert!(crate::StandingBids::<Test>::get(1).unwrap().fixed);
		assert_ok!(MiningSlots::bid_max(RuntimeOrigin::signed(1), 300 * A, None, None, 2));
		assert!(!crate::StandingBids::<Test>::get(1).unwrap().fixed);
		System::set_block_number(12);
		commit_range(3, 100 * A + CENT, 200 * A);
		System::set_block_number(13);
		reveal_range(3, 100 * A + CENT, 200 * A);
		settle_batch(12);
		assert_eq!(paid(1), Some(100 * A + CENT));
	});
}

#[test]
fn auction_max_adjustments_preserve_paid_bid_and_original_priority() {
	new_test_ext().execute_with(|| {
		auction_setup(1);
		seed_ranges(&[(1, 100 * A, 200 * A)]);
		let original = crate::StandingBids::<Test>::get(1).unwrap();
		let balance = Balances::free_balance(1);
		let pool = Balances::free_balance(BidPoolAccountId::get());
		let held = Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1);
		for (block, max) in [(12, 150 * A), (23, 300 * A), (34, 100 * A)] {
			System::set_block_number(block);
			let previous_max = crate::StandingBids::<Test>::get(1).unwrap().max;
			assert_noop!(
				MiningSlots::bid(
					RuntimeOrigin::signed(2),
					100 * A,
					1.into(),
					Some(1),
					Some(2),
					Some([0; 32])
				),
				Error::<Test>::CannotChangeFundingAccount
			);
			commit_range(1, 100 * A, max);
			assert_noop!(
				MiningSlots::bid(
					RuntimeOrigin::signed(1),
					100 * A,
					1.into(),
					None,
					Some(2),
					Some([0; 32])
				),
				Error::<Test>::DuplicateBidCommitment
			);
			System::set_block_number(block + 1);
			reveal_range(1, 100 * A, max);
			assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, previous_max);
			settle_batch(block);
			let standing = crate::StandingBids::<Test>::get(1).unwrap();
			assert_eq!(standing.max, max);
			assert!(!standing.fixed);
			assert_eq!(
				(standing.submitted_at, standing.position),
				(original.submitted_at, original.position)
			);
			assert_eq!(paid(1), Some(100 * A));
			assert_eq!(Balances::free_balance(1), balance);
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), pool);
			assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), held);
		}
		System::set_block_number(45);
		commit_range(1, 90 * A, 90 * A);
		System::set_block_number(46);
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 90 * A, Some([1; 32]), None, 2),
			Error::<Test>::BidCannotBeReduced
		);
		settle_batch(45);
		assert_eq!(paid(1), Some(100 * A));
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 100 * A);
	});
}

#[test]
fn auction_max_adjustment_rechecks_the_paid_floor_at_reveal_and_settlement() {
	for reveal_before_price_increase in [false, true] {
		new_test_ext().execute_with(|| {
			auction_setup(2);
			seed_ranges(&[(1, 100 * A, 300 * A), (2, 100 * A, 100 * A)]);
			System::set_block_number(12);
			commit_range(3, 100 * A + CENT, 200 * A);
			commit_range(4, 100 * A + CENT, 150 * A);
			System::set_block_number(13);
			commit_range(1, 100 * A, 120 * A);
			reveal_range(3, 100 * A + CENT, 200 * A);
			reveal_range(4, 100 * A + CENT, 150 * A);
			System::set_block_number(14);
			if reveal_before_price_increase {
				reveal_range(1, 100 * A, 120 * A);
			}
			settle_batch(12);
			assert_eq!(paid(1), Some(150 * A + CENT));
			if !reveal_before_price_increase {
				assert_noop!(
					MiningSlots::bid_max(RuntimeOrigin::signed(1), 120 * A, Some([1; 32]), None, 2),
					Error::<Test>::BidCannotBeReduced
				);
			}
			let pool = Balances::free_balance(BidPoolAccountId::get());
			settle_batch(13);
			assert_eq!(paid(1), Some(150 * A + CENT));
			assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 300 * A);
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), pool);
			System::assert_has_event(Event::BidRejected { account_id: 1 }.into());
		});
	}
}

#[test]
fn auction_max_adjustment_cannot_bypass_entry_rules_after_eviction() {
	new_test_ext().execute_with(|| {
		auction_setup(1);
		seed_ranges(&[(1, 100 * A, 200 * A)]);
		System::set_block_number(12);
		commit_range(2, 200 * A + CENT, 300 * A);
		System::set_block_number(13);
		commit_range(1, 100 * A, 150 * A);
		reveal_range(2, 200 * A + CENT, 300 * A);
		System::set_block_number(14);
		reveal_range(1, 100 * A, 150 * A);
		settle_batch(12);
		assert_eq!(paid(1), None);
		assert!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1) > 0);
		settle_batch(13);
		assert_eq!(paid(1), None);
		assert!(!crate::StandingBids::<Test>::contains_key(1));
		assert_eq!(Balances::free_balance(1), 10_000 * A);
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 0);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 200 * A + CENT);
	});
}

#[test]
fn auction_max_adjustment_keeps_a_revealed_limit_when_only_its_public_floor_is_funded() {
	for reveal_then_spend in [false, true] {
		new_test_ext().execute_with(|| {
			auction_setup(1);
			seed_ranges(&[(1, 100 * A, 200 * A)]);
			System::set_block_number(12);
			commit_range(1, 100 * A, 300 * A);
			System::set_block_number(13);
			if reveal_then_spend {
				reveal_range(1, 100 * A, 300 * A);
				let spend = Balances::free_balance(1) - 1;
				assert_ok!(Balances::transfer(&1, &20, spend, Preservation::Protect));
			}
			settle_batch(12);
			assert_eq!(paid(1), Some(100 * A));
			assert_eq!(
				crate::StandingBids::<Test>::get(1).unwrap().max,
				if reveal_then_spend { 300 * A } else { 100 * A }
			);
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 100 * A);
		});
	}
}

#[test]
fn auction_max_adjustment_releases_headroom_for_a_shared_wallet_replacement() {
	new_test_ext().execute_with(|| {
		auction_setup(2);
		set_argons(1, 200 * A + 1);
		for miner in [2, 3] {
			commit_funded_range(1, miner, 10 * A, 100 * A);
		}
		System::set_block_number(2);
		for miner in [2, 3] {
			assert_ok!(MiningSlots::bid_max(
				RuntimeOrigin::signed(1),
				100 * A,
				Some([miner as u8; 32]),
				Some(miner),
				2
			));
		}
		settle_batch(1);
		System::set_block_number(12);
		commit_funded_range(1, 2, 10 * A, 20 * A);
		commit_funded_range(1, 3, 10 * A, 180 * A);
		System::set_block_number(13);
		for (miner, max) in [(2, 20 * A), (3, 180 * A)] {
			assert_ok!(MiningSlots::bid_max(
				RuntimeOrigin::signed(1),
				max,
				Some([miner as u8; 32]),
				Some(miner),
				2
			));
		}
		settle_batch(12);
		assert_eq!(crate::StandingBids::<Test>::get(2).unwrap().max, 20 * A);
		assert_eq!(crate::StandingBids::<Test>::get(3).unwrap().max, 180 * A);
		assert_eq!(paid(2), Some(10 * A));
		assert_eq!(paid(3), Some(10 * A));
		assert_eq!(Balances::free_balance(1), 180 * A + 1);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 20 * A);
	});
}

#[test]
fn auction_max_adjustment_restores_unfunded_headroom_of_other_standing_bids() {
	new_test_ext().execute_with(|| {
		auction_setup(2);
		set_argons(1, 300 * A + 1);
		commit_funded_range(1, 2, 10 * A, 200 * A);
		commit_funded_range(1, 3, 10 * A, 100 * A);
		System::set_block_number(2);
		for (miner, max) in [(2, 200 * A), (3, 100 * A)] {
			assert_ok!(MiningSlots::bid_max(
				RuntimeOrigin::signed(1),
				max,
				Some([miner as u8; 32]),
				Some(miner),
				2
			));
		}
		settle_batch(1);
		// Both seats share the remaining wallet budget without reserving their separate ceilings.
		assert_ok!(Balances::transfer(&1, &20, 100 * A, Preservation::Protect));
		System::set_block_number(12);
		commit_funded_range(1, 2, 10 * A, 20 * A);
		commit_range(4, 100 * A + CENT, 150 * A);
		System::set_block_number(13);
		assert_ok!(MiningSlots::bid_max(
			RuntimeOrigin::signed(1),
			20 * A,
			Some([2; 32]),
			Some(2),
			2
		));
		reveal_range(4, 100 * A + CENT, 150 * A);
		settle_batch(12);
		// Freed headroom lets miner 3 defend its seat without submitting another bid.
		assert_eq!(paid(2), None);
		assert_eq!(paid(3), Some(20 * A + CENT));
		assert_eq!(paid(4), Some(100 * A + CENT));
		assert_eq!(crate::StandingBids::<Test>::get(3).unwrap().max, 100 * A);
		assert_eq!(Balances::free_balance(1), 180 * A + 1 - CENT);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 120 * A + 2 * CENT);
	});
}

#[test]
fn auction_max_adjustments_keep_the_reveal_window_after_admission_closes() {
	new_test_ext().execute_with(|| {
		auction_setup(1);
		seed_ranges(&[(1, 100 * A, 200 * A)]);
		System::set_block_number(12);
		commit_range(1, 100 * A, 150 * A);
		IsNextSlotBiddingOpen::<Test>::put(false);
		crate::AuctionAdmissionClosed::<Test>::put(true);
		System::set_block_number(17);
		reveal_range(1, 100 * A, 150 * A);
		MiningSlots::on_finalize(17);
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 150 * A);
		assert_noop!(
			MiningSlots::bid(
				RuntimeOrigin::signed(1),
				100 * A,
				1.into(),
				None,
				Some(2),
				Some([0; 32])
			),
			Error::<Test>::SlotNotTakingBids
		);
	});
}

#[test]
fn auction_unfunded_replacement_does_not_announce_the_incumbent_as_a_new_bid() {
	new_test_ext().execute_with(|| {
		auction_setup(1);
		seed_ranges(&[(1, 10 * A, 100 * A)]);
		System::set_block_number(12);
		commit_range(1, 100 * A + CENT, 200 * A);
		System::set_block_number(13);
		reveal_range(1, 100 * A + CENT, 200 * A);
		let spend = Balances::free_balance(1) - 1;
		assert_ok!(Balances::transfer(&1, &20, spend, Preservation::Protect));
		let collateral = Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1);
		System::reset_events();
		settle_batch(12);
		assert_eq!(paid(1), Some(10 * A));
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 100 * A);
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), collateral);
		System::assert_has_event(Event::BidRejected { account_id: 1 }.into());
		assert!(!System::events().iter().any(|record| matches!(
			record.event,
			RuntimeEvent::MiningSlots(Event::SlotBidderAdded { account_id: 1, .. })
		)));
	});
}

#[test]
fn auction_public_bid_must_exceed_the_weakest_winning_maximum() {
	for prices in [[10 * A, 10 * A], [10 * A, 20 * A]] {
		new_test_ext().execute_with(|| {
			auction_setup(2);
			seed_ranges(&[(1, prices[0], 100 * A), (2, prices[1], 200 * A)]);
			System::set_block_number(12);
			for low in [10 * A, 20 * A, 99 * A, 100 * A] {
				assert_noop!(
					MiningSlots::bid(
						RuntimeOrigin::signed(3),
						low,
						MockSessionKeys::from(3),
						None,
						Some(2),
						Some([1; 32])
					),
					Error::<Test>::BidTooLow
				);
			}
			assert_noop!(
				MiningSlots::bid(
					RuntimeOrigin::signed(3),
					100 * A + 1,
					MockSessionKeys::from(3),
					None,
					Some(2),
					Some([1; 32])
				),
				Error::<Test>::InvalidBidAmount
			);
			commit_range(3, 100 * A + CENT, 300 * A);
			// A valid opening bid may also exceed every current winning price.
			commit_range(4, 300 * A, 400 * A);
		});
	}
}

#[test]
fn auction_public_bid_has_no_price_floor_while_seats_are_available() {
	for occupied in [false, true] {
		new_test_ext().execute_with(|| {
			auction_setup(3);
			if occupied {
				seed_ranges(&[(1, 10 * A, 100 * A), (2, 20 * A, 200 * A)]);
				System::set_block_number(12);
			}
			commit_range(3, 0, 300 * A);
			assert_noop!(
				MiningSlots::bid(
					RuntimeOrigin::signed(4),
					1,
					MockSessionKeys::from(4),
					None,
					Some(2),
					Some([1; 32])
				),
				Error::<Test>::InvalidBidAmount
			);
		});
	}
}

#[test]
fn auction_commitment_capacity_and_duplicates_are_checked_before_acceptance() {
	new_test_ext().execute_with(|| {
		auction_setup(1);
		seed_ranges(&[(1, 10 * A, 100 * A)]);
		System::set_block_number(12);
		for account in 2..=33 {
			commit_range(account, 100 * A + CENT, 200 * A);
		}
		assert_noop!(
			MiningSlots::bid(
				RuntimeOrigin::signed(34),
				100 * A + CENT,
				MockSessionKeys::from(34),
				None,
				Some(2),
				Some([1; 32])
			),
			Error::<Test>::TooManyBidCommitments
		);
		assert_noop!(
			MiningSlots::bid(
				RuntimeOrigin::signed(2),
				100 * A + CENT,
				MockSessionKeys::from(2),
				None,
				Some(2),
				Some([1; 32])
			),
			Error::<Test>::DuplicateBidCommitment
		);
	});
}

#[test]
fn auction_winner_positions_follow_paid_bid_funded_maximum_and_commitment_order() {
	new_test_ext().execute_with(|| {
		auction_setup(4);
		let ranges =
			[(4, 10 * A, 100 * A), (3, 10 * A, 200 * A), (1, 20 * A, 50 * A), (2, 10 * A, 200 * A)];
		for &(account, low, high) in &ranges {
			commit_range(account, low, high);
		}
		System::set_block_number(2);
		for &(account, low, high) in ranges.iter().rev() {
			reveal_range(account, low, high);
		}
		System::reset_events();
		settle_batch(1);

		let cohort = BidsForNextSlotCohort::<Test>::get();
		// Paid bid outranks maximum; equal paid bids use funded maximum, then commitment order.
		assert_eq!(
			cohort.iter().map(|r| (r.account_id, r.bid)).collect::<Vec<_>>(),
			vec![(1, 20 * A), (3, 10 * A), (2, 10 * A), (4, 10 * A)]
		);
		let positions = System::events()
			.into_iter()
			.filter_map(|record| match record.event {
				RuntimeEvent::MiningSlots(Event::SlotBidderAdded {
					account_id,
					bid_amount,
					index,
				}) => Some((account_id, bid_amount, index)),
				_ => None,
			})
			.collect::<Vec<_>>();
		assert_eq!(
			positions,
			cohort
				.iter()
				.enumerate()
				.map(|(index, r)| (r.account_id, r.bid, index as u32))
				.collect::<Vec<_>>()
		);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 50 * A);

		MiningSlots::start_new_frame(2);

		assert_eq!(MinersByCohort::<Test>::get(2), cohort);
		for (index, registration) in cohort.iter().enumerate() {
			assert_eq!(
				AccountIndexLookup::<Test>::get(registration.account_id),
				Some((2, index as u32))
			);
		}
		System::assert_has_event(
			Event::NewMiners { new_miners: cohort, released_miners: 0, frame_id: 2 }.into(),
		);
	});
}

#[test]
fn auction_ties_use_commitment_order_and_fixed_priority() {
	new_test_ext().execute_with(|| {
		auction_setup(2);
		commit_range(1, 10 * A, 100 * A);
		commit_range(2, 10 * A, 100 * A);
		assert_ok!(MiningSlots::bid(
			RuntimeOrigin::signed(3),
			100 * A,
			3.into(),
			None,
			Some(NextFrameId::<Test>::get()),
			None
		));
		System::set_block_number(2);
		reveal_range(2, 10 * A, 100 * A);
		reveal_range(1, 10 * A, 100 * A);
		settle_batch(1);
		assert_eq!(paid(3), Some(100 * A));
		assert_eq!(paid(1), Some(100 * A));
		assert_eq!(paid(2), None);
		assert_eq!(
			BidsForNextSlotCohort::<Test>::get()
				.iter()
				.map(|r| r.account_id)
				.collect::<Vec<_>>(),
			vec![1, 3]
		);
	});
}

#[test]
fn auction_final_reveals_and_buffer_precede_activation_even_on_tick_jump() {
	for bootstrap in [false, true] {
		new_test_ext().execute_with(|| {
			auction_setup(1);
			if bootstrap {
				NextFrameId::<Test>::put(1);
			}
			let frame = NextFrameId::<Test>::get();
			commit_range(1, 10 * A, 100 * A);
			FrameRewardTicksRemaining::<Test>::put(0);
			CurrentTick::set(100);
			ElapsedTicks::set(100);
			let last_reveal_block = 1 + u64::from(BidRevealBlocks::get());
			let activation_block = last_reveal_block + u64::from(BidSettlementBuffer::get()) + 1;
			for block in 2..=activation_block {
				System::initialize(&block, &System::parent_hash(), &Digest::default());
				MiningSlots::on_initialize(block);
				if block == last_reveal_block {
					reveal_range(1, 10 * A, 100 * A);
				}
				if block < activation_block {
					assert!(NewlyStartedFrameId::<Test>::get().is_none());
					assert_noop!(
						MiningSlots::bid(
							RuntimeOrigin::signed(2),
							200 * A,
							2.into(),
							None,
							Some(NextFrameId::<Test>::get()),
							None
						),
						Error::<Test>::SlotNotTakingBids
					);
				}
				MiningSlots::on_finalize(block);
			}
			assert_eq!(NextFrameId::<Test>::get(), frame + 1);
			assert_eq!(MinersByCohort::<Test>::get(frame)[0].bid, 10 * A);
			assert!(!crate::StandingBids::<Test>::contains_key(1));
			assert!(crate::PendingBids::<Test>::iter().next().is_none());
		});
	}
}

#[test]
fn auction_hard_cutoff_leaves_the_full_reveal_window() {
	new_test_ext().execute_with(|| {
		auction_setup(1);
		IsBlockVoteSeal::set(true);
		let frame_ticks = u64::from(BidRevealBlocks::get() + BidSettlementBuffer::get() + 2);
		FrameRewardTicksRemaining::<Test>::put(frame_ticks);
		MiningSlots::on_initialize(1);
		commit_range(1, 10 * A, 100 * A);
		for block in 2..=frame_ticks {
			System::initialize(&block, &System::parent_hash(), &Digest::default());
			MiningSlots::on_initialize(block);
			if block == 2 {
				assert!(!IsNextSlotBiddingOpen::<Test>::get());
			}
			if block == 1 + u64::from(BidRevealBlocks::get()) {
				reveal_range(1, 10 * A, 100 * A);
			}
			MiningSlots::on_finalize(block);
		}
		assert_eq!(MinersByCohort::<Test>::get(2)[0].bid, 10 * A);
	});
}

#[test]
fn legacy_upgrade_accepts_bids_in_activation_block() {
	use sp_runtime::traits::Dispatchable;
	for frame in [1, 2] {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			NextFrameId::<Test>::put(frame);
			NextCohortSize::<Test>::put(2);
			IsNextSlotBiddingOpen::<Test>::put(true);
			for account in [1, 2] {
				set_argons(account, 10_000 * A);
				set_ownership(account, 1000);
			}
			assert_ok!(MiningSlots::bid(
				RuntimeOrigin::signed(1),
				10 * A,
				1.into(),
				None,
				Some(frame),
				None
			));
			StorageVersion::new(11).put::<MiningSlots>();
			MiningSlots::on_runtime_upgrade();
			assert!(!MiningSlots::range_auction_enabled());
			FrameRewardTicksRemaining::<Test>::put(1);
			let deadline = SlotBiddingStartAfterTicks::get() + TicksBetweenSlots::get();
			CurrentTick::set(deadline);
			ElapsedTicks::set(deadline);
			System::initialize(&2, &System::parent_hash(), &Digest::default());
			MiningSlots::on_initialize(2);
			assert_eq!(NewlyStartedFrameId::<Test>::get(), Some(frame));
			let bid = RuntimeCall::MiningSlots(crate::Call::bid {
				bid: 20 * A,
				keys: 2.into(),
				mining_account_id: None,
				target_frame_id: Some(frame),
				max_hash: None,
			});
			assert_ok!(bid.dispatch(RuntimeOrigin::signed(2)));
			assert!(IsNextSlotBiddingOpen::<Test>::get());
			assert!(!crate::AuctionAdmissionClosed::<Test>::get());
			MiningSlots::on_finalize(2);
			assert_eq!(NextFrameId::<Test>::get(), frame + 1);
			assert_eq!(
				MinersByCohort::<Test>::get(frame)
					.iter()
					.map(|miner| (miner.account_id, miner.bid))
					.collect::<Vec<_>>(),
				vec![(2, 20 * A), (1, 10 * A)]
			);
			assert!(MiningSlots::range_auction_enabled());
		});
	}
}

#[test]
fn auction_upgrade_finishes_the_deployed_auction_before_enabling_ranges() {
	new_test_ext().execute_with(|| {
		System::set_block_number(1);
		NextFrameId::<Test>::put(2);
		IsNextSlotBiddingOpen::<Test>::put(true);
		set_argons(1, 10_000 * A);
		set_ownership(1, 1000);
		assert_ok!(MiningSlots::bid(
			RuntimeOrigin::signed(1),
			100 * A,
			1.into(),
			None,
			Some(NextFrameId::<Test>::get()),
			None
		));
		let before = BidsForNextSlotCohort::<Test>::get();
		StorageVersion::new(11).put::<MiningSlots>();
		MiningSlots::on_runtime_upgrade();
		assert_eq!(crate::AuctionRulesStartAt::<Test>::get(), 3);
		assert_eq!(BidsForNextSlotCohort::<Test>::get(), before);
		assert_noop!(
			MiningSlots::bid(
				RuntimeOrigin::signed(1),
				100 * A,
				MockSessionKeys::from(1),
				None,
				Some(2),
				Some([1; 32])
			),
			Error::<Test>::RangeAuctionNotActive
		);
		MiningSlots::on_runtime_upgrade();
		assert_eq!(crate::AuctionRulesStartAt::<Test>::get(), 3);
		MiningSlots::start_new_frame(2);
		assert!(MiningSlots::range_auction_enabled());
	});
}

#[test]
fn optional_bid_frame_is_resolved_when_dispatching() {
	use sp_runtime::traits::Dispatchable;
	new_test_ext().execute_with(|| {
		auction_setup(1);
		let automatic = RuntimeCall::MiningSlots(crate::Call::bid {
			bid: 10 * A,
			keys: 1.into(),
			mining_account_id: None,
			target_frame_id: None,
			max_hash: None,
		});
		let pinned = RuntimeCall::MiningSlots(crate::Call::bid {
			bid: 10 * A,
			keys: 2.into(),
			mining_account_id: None,
			target_frame_id: Some(2),
			max_hash: None,
		});
		// Cross an auction boundary after constructing the calls, before dispatching them.
		NextFrameId::<Test>::put(3);
		assert_noop!(pinned.dispatch(RuntimeOrigin::signed(2)), Error::<Test>::WrongBidFrame);
		assert!(!crate::PendingBids::<Test>::contains_key(2));
		assert_ok!(automatic.dispatch(RuntimeOrigin::signed(1)));
		let pending = crate::PendingBids::<Test>::get(1).unwrap();
		assert_eq!(pending.frame, 3);
		assert_eq!(pending.registration.starting_frame_id, 3);
		settle_batch(1);
		assert_eq!(BidsForNextSlotCohort::<Test>::get()[0].starting_frame_id, 3);
		assert_eq!(paid(1), Some(10 * A));
	});
}

#[test]
fn unified_bid_targets_a_frame_and_max_disclosure_requires_a_hash() {
	new_test_ext().execute_with(|| {
		auction_setup(1);
		assert_noop!(
			MiningSlots::bid(RuntimeOrigin::signed(1), 10 * A, 1.into(), None, Some(3), None),
			Error::<Test>::WrongBidFrame
		);
		assert!(!crate::PendingBids::<Test>::contains_key(1));
		assert_ok!(MiningSlots::bid(
			RuntimeOrigin::signed(1),
			10 * A,
			1.into(),
			None,
			Some(2),
			None
		));
		System::set_block_number(2);
		assert_noop!(
			MiningSlots::bid_max(RuntimeOrigin::signed(1), 100 * A, Some([1; 32]), None, 2),
			Error::<Test>::MissingBidCommitment
		);
		settle_batch(1);
		assert_eq!(paid(1), Some(10 * A));
	});
}

#[test]
fn unified_bid_invalid_or_missing_maximum_preserves_the_funded_base() {
	for reveal in [false, true] {
		new_test_ext().execute_with(|| {
			auction_setup(1);
			commit_range(1, 10 * A, 100 * A);
			assert!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1) > 0);
			assert_eq!(
				crate::PendingBids::<Test>::get(1).unwrap().registration.authority_keys,
				1.into()
			);
			System::set_block_number(2);
			if reveal {
				assert_noop!(
					MiningSlots::bid_max(RuntimeOrigin::signed(1), 100 * A, Some([9; 32]), None, 2),
					Error::<Test>::InvalidBidCommitment
				);
				assert_noop!(
					MiningSlots::bid_max(RuntimeOrigin::signed(1), 9 * A, Some([1; 32]), None, 2),
					Error::<Test>::InvalidBidRange
				);
				assert_noop!(
					MiningSlots::bid_max(
						RuntimeOrigin::signed(1),
						100 * A + 1,
						Some([1; 32]),
						None,
						2
					),
					Error::<Test>::InvalidBidAmount
				);
			}
			settle_batch(1);
			assert_eq!(paid(1), Some(10 * A));
			assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 10 * A);
		});
	}
}

#[test]
fn unified_bid_retains_the_maximum_while_spending_only_its_funded_price() {
	for spend_before_reveal in [false, true] {
		new_test_ext().execute_with(|| {
			auction_setup(1);
			set_argons(1, 200 * A + 1);
			commit_range(1, 100 * A, 200 * A);
			System::set_block_number(2);
			if !spend_before_reveal {
				reveal_range(1, 100 * A, 200 * A);
			}
			assert_ok!(Balances::transfer(&1, &20, 100 * A, Preservation::Protect));
			if spend_before_reveal {
				assert_ok!(MiningSlots::bid_max(
					RuntimeOrigin::signed(1),
					200 * A,
					Some([1; 32]),
					None,
					2
				));
			}
			settle_batch(1);
			assert_eq!(paid(1), Some(100 * A));
			assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 200 * A);
			assert_eq!(Balances::free_balance(1), 1);
		});
	}
}

#[test]
fn unified_bid_public_amount_must_clear_earlier_pending_batches() {
	new_test_ext().execute_with(|| {
		auction_setup(1);
		assert_ok!(MiningSlots::bid(
			RuntimeOrigin::signed(1),
			100 * A,
			1.into(),
			None,
			Some(2),
			None
		));
		settle_batch(1);
		System::set_block_number(12);
		commit_range(2, 101 * A, 200 * A);
		System::set_block_number(13);
		commit_range(3, 150 * A, 300 * A);
		reveal_range(2, 101 * A, 200 * A);
		System::set_block_number(14);
		reveal_range(3, 150 * A, 300 * A);
		settle_batch(12);
		assert_eq!(paid(2), Some(101 * A));
		settle_batch(13);
		assert_eq!(paid(3), None);
		assert_eq!(paid(2), Some(101 * A));
		assert_eq!(crate::StandingBids::<Test>::get(2).unwrap().max, 200 * A);
	});
}

#[test]
fn live_openings_are_paid_in_the_submission_block_and_survive_expiry() {
	new_test_ext().execute_with(|| {
		live_auction_setup(2);
		auction_block(1, || {
			commit_range(1, 10 * A, 100 * A);
			assert_ok!(MiningSlots::bid(
				RuntimeOrigin::signed(2),
				20 * A,
				2.into(),
				None,
				Some(2),
				None
			));
		});
		assert_eq!(paid(1), Some(10 * A));
		assert_eq!(paid(2), Some(20 * A));
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 30 * A);
		assert!(!crate::PendingBids::<Test>::contains_key(2));
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bid_amount_min, 10 * A);

		auction_block(2, || {
			assert_noop!(
				MiningSlots::bid_max(RuntimeOrigin::signed(1), 100 * A, Some([9; 32]), None, 2),
				Error::<Test>::InvalidBidCommitment
			);
		});
		advance_auction_to(6);
		assert!(!crate::PendingBids::<Test>::contains_key(1));
		assert!(crate::EligibleBids::<Test>::iter().next().is_none());
		assert_eq!(paid(1), Some(10 * A));
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 100);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 30 * A);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bids_count, 2);
	});
}

#[test]
fn live_bidder_added_events_match_the_cohort_after_both_clearing_passes() {
	for evict_disclosed_bidder in [false, true] {
		new_test_ext().execute_with(|| {
			live_auction_setup(10);
			let fixed_bid = |account, amount| {
				assert_ok!(MiningSlots::bid(
					RuntimeOrigin::signed(account),
					amount,
					MockSessionKeys::from(account),
					None,
					Some(2),
					None,
				));
			};
			auction_block(1, || {
				for account in 10..18 {
					fixed_bid(account, 200 * A);
				}
				fixed_bid(1, 20 * A);
				fixed_bid(2, 20 * A - CENT);
				commit_range(3, 10 * A, 100 * A);
			});
			assert_eq!(paid(3), None);
			System::reset_events();

			auction_block(2, || {
				reveal_range(3, 10 * A, 100 * A);
				if evict_disclosed_bidder {
					fixed_bid(4, 110 * A);
					fixed_bid(5, 120 * A);
				} else {
					fixed_bid(4, 40 * A);
				}
			});

			let cohort = BidsForNextSlotCohort::<Test>::get();
			assert_eq!(cohort.len(), 10);
			let final_seats = if evict_disclosed_bidder {
				System::assert_has_event(
					Event::SlotBidderDropped { account_id: 3, preserved_argonot_hold: false }
						.into(),
				);
				[(5, 120 * A), (4, 110 * A)]
			} else {
				[(4, 40 * A), (3, 20 * A + CENT)]
			};
			assert_eq!((cohort[8].account_id, cohort[8].bid), final_seats[0]);
			assert_eq!((cohort[9].account_id, cohort[9].bid), final_seats[1]);

			let added = System::events()
				.into_iter()
				.filter_map(|record| match record.event {
					RuntimeEvent::MiningSlots(Event::SlotBidderAdded {
						account_id,
						bid_amount,
						index,
					}) => Some((account_id, bid_amount, index)),
					_ => None,
				})
				.collect::<Vec<_>>();
			assert_eq!(
				added,
				vec![
					(final_seats[0].0, final_seats[0].1, 8),
					(final_seats[1].0, final_seats[1].1, 9)
				]
			);
		});
	}
}

#[test]
fn live_losing_openings_disclose_and_reprice_in_the_reveal_block() {
	for reverse in [false, true] {
		new_test_ext().execute_with(|| {
			live_auction_setup(1);
			auction_block(1, || {
				commit_range(1, 10 * A, 200 * A);
				commit_range(2, 20 * A, 100 * A);
			});
			assert_eq!(paid(1), None);
			assert_eq!(paid(2), Some(20 * A));
			assert!(crate::PendingBids::<Test>::contains_key(1));
			assert!(MiningSlots::has_outstanding_bids(&[1]));

			auction_block(2, || {
				if reverse {
					reveal_range(2, 20 * A, 100 * A);
				} else {
					reveal_range(1, 10 * A, 200 * A);
				}
			});
			if !reverse {
				assert_eq!(paid(1), Some(20 * A + CENT));
				assert_eq!(paid(2), None);
				assert_eq!(Balances::free_balance(2), 10_000 * A);
				assert_eq!(crate::PendingBids::<Test>::get(2).unwrap().extra_argonots, 100);
			}
			auction_block(3, || {
				if reverse {
					reveal_range(1, 10 * A, 200 * A);
				} else {
					reveal_range(2, 20 * A, 100 * A);
				}
			});
			assert_eq!(paid(1), Some(100 * A + CENT));
			assert_eq!(paid(2), None);
			assert_eq!(Balances::free_balance(1), 9_900 * A - CENT);
			assert_eq!(Balances::free_balance(2), 10_000 * A);
			assert!(!MiningSlots::has_outstanding_bids(&[2]));
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 100 * A + CENT);
			assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 100);
			assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &2), 0);
			assert!(crate::PendingBids::<Test>::iter().next().is_none());
			advance_auction_to(6);
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 100 * A + CENT);
		});
	}
}

#[test]
fn live_skewed_cohort_releases_losing_collateral_on_disclosure_and_expiry() {
	for (expire_first_batch, unfunded_openings) in
		[(false, false), (true, false), (false, true), (true, true)]
	{
		new_test_ext().execute_with(|| {
			let start = skewed_live_auction_setup();
			for offset in 0..5 {
				auction_block(start + offset, || {
					for position in 0..32 {
						let index = offset * 32 + position;
						commit_range(
							145 + index,
							(3 + offset) as u128 * CENT,
							(100 + index % 32) as u128 * CENT,
						);
						if unfunded_openings {
							let miner = 145 + index;
							let available = Balances::free_balance(miner) - 1;
							assert_ok!(Balances::transfer(
								&miner,
								&337,
								available,
								Preservation::Protect
							));
						}
					}
				});
				assert_eq!(
					crate::EligibleBids::<Test>::iter().count(),
					((offset + 1) * 32) as usize,
				);
				assert_eq!(BidsForNextSlotCohort::<Test>::get().len(), 144);
			}
			let public_winner = 145 + 4 * 32;
			if unfunded_openings {
				assert_eq!(paid(public_winner), None);
				assert_eq!(paid(144), Some(CENT));
			} else {
				assert_eq!(paid(public_winner), Some(7 * CENT));
			}
			for miner in 145..=304 {
				assert_eq!(
					Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &miner),
					100
				);
			}

			auction_block(start + 5, || {
				if unfunded_openings {
					for miner in 145..=304 {
						assert_ok!(Balances::transfer(
							&337,
							&miner,
							10_000 * A - 1,
							Preservation::Protect
						));
					}
				}
				let first = if expire_first_batch { 32 } else { 0 };
				for index in first..160 {
					reveal_range(145 + index, 0, (100 + index % 32) as u128 * CENT);
				}
				let expected_disclosures = if expire_first_batch { 128 } else { 160 };
				assert_eq!(crate::RevealedBids::<Test>::get().len(), expected_disclosures);
				for miner in 305..=336 {
					assert_ok!(MiningSlots::bid(
						RuntimeOrigin::signed(miner),
						300 * CENT,
						miner.into(),
						None,
						Some(NextFrameId::<Test>::get()),
						None,
					));
				}
			});

			for miner in 1..=143 {
				assert_eq!(paid(miner), Some(1_000 * CENT));
				assert_eq!(
					Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &miner),
					100
				);
			}
			assert_eq!(paid(144), None);
			assert_eq!(Balances::free_balance(144), 10_000 * A);
			assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &144), 0);
			assert_eq!(Balances::free_balance(337), 10_000 * A);
			for miner in 145..=304 {
				assert_eq!(paid(miner), None);
				assert!(!crate::PendingBids::<Test>::contains_key(miner));
				assert!(!crate::EligibleBids::<Test>::contains_key(miner));
				assert_eq!(
					Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &miner),
					0
				);
				assert_eq!(Balances::free_balance(miner), 10_000 * A);
			}
			assert!(crate::RevealedBids::<Test>::get().is_empty());
			assert_eq!(paid(305), Some(300 * CENT));
			assert_eq!(Balances::free_balance(305), 10_000 * A - 300 * CENT);
			let pool = Balances::free_balance(BidPoolAccountId::get());
			assert_eq!(pool, (143 * 1_000 + 300) * CENT);
			for miner in 305..=336 {
				assert!(!crate::PendingBids::<Test>::contains_key(miner));
				assert!(!crate::EligibleBids::<Test>::contains_key(miner));
				let expected_hold = if miner == 305 { 100 } else { 0 };
				assert_eq!(
					Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &miner),
					expected_hold
				);
				if miner != 305 {
					assert_eq!(Balances::free_balance(miner), 10_000 * A);
				}
			}

			advance_auction_to(start + 10);
			for miner in 305..=336 {
				assert!(!crate::PendingBids::<Test>::contains_key(miner));
				assert!(!crate::EligibleBids::<Test>::contains_key(miner));
				let expected_hold = if miner == 305 { 100 } else { 0 };
				assert_eq!(
					Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &miner),
					expected_hold
				);
			}
			MiningSlots::on_finalize(start + 10);
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), pool);
			assert_eq!(Balances::free_balance(305), 10_000 * A - 300 * CENT);
			assert_eq!(paid(305), Some(300 * CENT));
		});
	}
}

#[test]
fn live_disclosures_share_priority_and_establish_one_cutoff_for_new_openings() {
	for reverse in [false, true] {
		new_test_ext().execute_with(|| {
			live_auction_setup(1);
			auction_block(1, || {
				commit_range(1, 10 * A, 100 * A);
				commit_range(2, 10 * A, 100 * A);
			});
			auction_block(2, || {
				// A queued opening faces the same cutoff even if it precedes the reveals.
				commit_range(3, 50 * A, 200 * A);
				for account in if reverse { [2, 1] } else { [1, 2] } {
					reveal_range(account, 10 * A, 100 * A);
				}
				commit_range(4, 50 * A, 200 * A);
			});
			assert_eq!(paid(1), Some(100 * A));
			assert_eq!(paid(2), None);
			assert_eq!(paid(3), None);
			assert_eq!(paid(4), None);
			assert!(!crate::PendingBids::<Test>::contains_key(3));
			assert!(!crate::PendingBids::<Test>::contains_key(4));
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 100 * A);
		});
	}
}

#[test]
fn live_shared_wallet_disclosures_keep_maxima_and_share_current_prices() {
	new_test_ext().execute_with(|| {
		live_auction_setup(2);
		set_argons(1, 200 * A + 1);
		auction_block(1, || {
			commit_funded_range(1, 2, 10 * A, 150 * A);
			commit_funded_range(1, 3, 10 * A, 150 * A);
		});
		auction_block(2, || {
			for miner in [3, 2] {
				assert_ok!(MiningSlots::bid_max(
					RuntimeOrigin::signed(1),
					150 * A,
					Some([miner as u8; 32]),
					Some(miner),
					2
				));
			}
		});
		assert_eq!(crate::StandingBids::<Test>::get(2).unwrap().max, 150 * A);
		assert_eq!(crate::StandingBids::<Test>::get(3).unwrap().max, 150 * A);
		assert_eq!(Balances::free_balance(1), 180 * A + 1);
		auction_block(3, || {
			assert_ok!(MiningSlots::bid(
				RuntimeOrigin::signed(4),
				101 * A,
				4.into(),
				None,
				Some(2),
				None
			));
		});
		assert_eq!(paid(2), Some(100 * A + CENT));
		assert_eq!(paid(3), None);
		assert_eq!(paid(4), Some(101 * A));
		assert_eq!(Balances::free_balance(1), 100 * A - CENT + 1);
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 100);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 201 * A + CENT);
	});

	new_test_ext().execute_with(|| {
		live_auction_setup(1);
		set_argons(1, 200 * A + 1);
		auction_block(1, || commit_range(1, 100 * A, 200 * A));
		auction_block(2, || {
			reveal_range(1, 100 * A, 200 * A);
			assert_ok!(Balances::transfer(&1, &20, 100 * A, Preservation::Protect));
		});
		assert_eq!(paid(1), Some(100 * A));
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 200 * A);
		assert_eq!(Balances::free_balance(1), 1);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 100 * A);
	});
}

#[test]
fn live_expiry_cannot_remove_a_newer_commitment_for_the_same_miner() {
	new_test_ext().execute_with(|| {
		live_auction_setup(1);
		auction_block(1, || commit_range(1, 10 * A, 100 * A));
		auction_block(2, || reveal_range(1, 10 * A, 100 * A));
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bid_amount_sum, 10 * A);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bids_count, 1);
		auction_block(3, || commit_range(1, 20 * A, 200 * A));
		assert_eq!(paid(1), Some(20 * A));
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 20 * A);
		advance_auction_to(6);
		assert_eq!(crate::PendingBids::<Test>::get(1).unwrap().block, 3);
		auction_block(7, || reveal_range(1, 20 * A, 200 * A));
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bid_amount_sum, 30 * A);
		assert_eq!(HistoricalBidsPerSlot::<Test>::get()[0].bids_count, 2);
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 200 * A);
		advance_auction_to(8);
		assert_eq!(paid(1), Some(20 * A));
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 20 * A);
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 100);
	});
}

#[test]
fn live_disclosure_rejects_a_maximum_below_a_repriced_incumbents_paid_floor() {
	new_test_ext().execute_with(|| {
		live_auction_setup(2);
		auction_block(1, || {
			commit_range(1, 100 * A, 300 * A);
			assert_ok!(MiningSlots::bid(
				RuntimeOrigin::signed(2),
				100 * A,
				2.into(),
				None,
				Some(2),
				None
			));
		});
		auction_block(2, || reveal_range(1, 100 * A, 300 * A));
		auction_block(3, || {
			commit_range(3, 101 * A, 200 * A);
			commit_range(4, 150 * A, 150 * A);
		});
		assert_eq!(paid(1), Some(101 * A + CENT));
		auction_block(4, || commit_range(1, 100 * A, 120 * A));
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 300 * A);
		auction_block(5, || reveal_range(3, 101 * A, 200 * A));
		assert_eq!(paid(1), Some(150 * A + CENT));
		auction_block(6, || {
			assert_noop!(
				MiningSlots::bid_max(RuntimeOrigin::signed(1), 120 * A, Some([1; 32]), None, 2),
				Error::<Test>::BidCannotBeReduced
			);
		});
		advance_auction_to(9);
		assert_eq!(paid(1), Some(150 * A + CENT));
		assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 300 * A);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 300 * A + 2 * CENT);
	});
}

#[test]
fn live_upgrade_preserves_pending_version_twelve_bids_until_the_next_auction() {
	new_test_ext().execute_with(|| {
		auction_lifecycle_setup();
		auction_block(1, || commit_range(1, 10 * A, 100 * A));
		StorageVersion::new(12).put::<MiningSlots>();
		let pending = crate::PendingBids::<Test>::get(1).unwrap().encode();
		MiningSlots::on_runtime_upgrade();
		assert_eq!(crate::AuctionRulesStartAt::<Test>::get(), 0);
		assert_eq!(crate::LiveAuctionStartAt::<Test>::get(), 3);
		assert_eq!(crate::PendingBids::<Test>::get(1).unwrap().encode(), pending);
		auction_block(2, || reveal_range(1, 10 * A, 100 * A));
		assert_eq!(paid(1), None);
		advance_auction_to(6);
		assert_eq!(paid(1), Some(10 * A));
		MiningSlots::on_runtime_upgrade();
		assert_eq!(crate::LiveAuctionStartAt::<Test>::get(), 3);
		advance_auction_to(40);
		assert!(MiningSlots::live_auction_enabled());
		auction_block(41, || commit_range(2, 20 * A, 200 * A));
		assert_eq!(paid(2), Some(20 * A));
		auction_block(42, || reveal_range(2, 20 * A, 200 * A));
		assert_eq!(crate::StandingBids::<Test>::get(2).unwrap().max, 200 * A);
	});
}

#[test]
fn live_final_deadline_disclosure_clears_after_admission_closes_before_activation() {
	new_test_ext().execute_with(|| {
		live_auction_setup(1);
		auction_block(1, || commit_range(1, 10 * A, 100 * A));
		FrameRewardTicksRemaining::<Test>::put(0);
		for block in 2..=8 {
			auction_block(block, || {
				if block == 8 {
					assert_eq!(NewlyStartedFrameId::<Test>::get(), Some(2));
					assert!(crate::RevealedBids::<Test>::get().is_empty());
					assert!(crate::PendingBids::<Test>::iter().next().is_none());
					assert_noop!(
						MiningSlots::bid(
							RuntimeOrigin::signed(2),
							20 * A,
							2.into(),
							None,
							Some(2),
							None
						),
						Error::<Test>::SlotNotTakingBids
					);
				}
				if block == 6 {
					assert!(crate::AuctionAdmissionClosed::<Test>::get());
					reveal_range(1, 10 * A, 100 * A);
				}
			});
			if block == 6 {
				assert_eq!(crate::StandingBids::<Test>::get(1).unwrap().max, 100 * A);
				assert!(!crate::PendingBids::<Test>::contains_key(1));
				assert_eq!(NextFrameId::<Test>::get(), 2);
			}
		}
		assert_eq!(NextFrameId::<Test>::get(), 3);
		assert_eq!(MinersByCohort::<Test>::get(2)[0].bid, 10 * A);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 10 * A);
	});
}

#[test]
fn live_incumbent_only_adjustment_cannot_reenter_after_eviction() {
	new_test_ext().execute_with(|| {
		live_auction_setup(1);
		auction_block(1, || commit_range(1, 100 * A, 200 * A));
		auction_block(2, || reveal_range(1, 100 * A, 200 * A));
		auction_block(3, || commit_range(1, 100 * A, 150 * A));
		auction_block(4, || commit_range(2, 101 * A, 300 * A));
		assert_eq!(paid(1), None);
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 100);
		auction_block(5, || reveal_range(1, 100 * A, 150 * A));
		assert_eq!(paid(1), None);
		assert_eq!(paid(2), Some(101 * A));
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 0);
		assert_eq!(Balances::free_balance(1), 10_000 * A);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 101 * A);
		System::assert_has_event(Event::BidRejected { account_id: 1 }.into());
	});
}

#[test]
fn live_fixed_bids_win_maximum_ties_ahead_of_committed_ranges() {
	new_test_ext().execute_with(|| {
		live_auction_setup(2);
		auction_block(1, || {
			commit_range(1, 10 * A, 100 * A);
			commit_range(2, 10 * A, 100 * A);
			assert_ok!(MiningSlots::bid(
				RuntimeOrigin::signed(3),
				100 * A,
				3.into(),
				None,
				Some(2),
				None
			));
		});
		auction_block(2, || {
			reveal_range(2, 10 * A, 100 * A);
			reveal_range(1, 10 * A, 100 * A);
		});
		assert_eq!(paid(3), Some(100 * A));
		assert_eq!(paid(1), Some(100 * A));
		assert_eq!(paid(2), None);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 200 * A);
	});
}

#[test]
fn mint_cohort_counts_and_account_changes_preserve_closing_frame_membership() {
	new_test_ext().execute_with(|| {
		let frame = u64::from(FramesPerMiningTerm::get()) + 1;
		for (cohort, accounts) in [(1, vec![1, 2]), (2, vec![3]), (frame, vec![4])] {
			let registrations = accounts
				.into_iter()
				.map(|account_id| Registration::<Test> {
					account_id,
					external_funding_account: Some(9),
					bid: account_id as u128 * 100,
					argonots: 0,
					authority_keys: account_id.into(),
					starting_frame_id: cohort,
					bid_at_tick: 1,
				})
				.collect::<Vec<_>>();
			if cohort == frame {
				BidsForNextSlotCohort::<Test>::put(
					BoundedVec::<_, MaxCohortSize>::try_from(registrations).unwrap(),
				);
			} else {
				MinersByCohort::<Test>::insert(
					cohort,
					BoundedVec::<_, MaxCohortSize>::try_from(registrations).unwrap(),
				);
			}
		}
		ActiveMinersCount::<Test>::put(3);
		NewlyStartedFrameId::<Test>::put(frame);
		MiningSlots::start_new_frame(frame);
		let mut cohorts = MiningSlots::get_mint_rewards_cohorts();
		cohorts.sort();
		assert_eq!(cohorts, vec![(1, 2), (2, 1)]);
		assert_eq!(
			MiningSlots::get_mining_seat_changes(),
			(vec![(9, 100), (9, 200)], vec![(9, 400)])
		);
		let mut active_bids = MiningSlots::get_active_mining_bids();
		active_bids.sort();
		assert_eq!(active_bids, vec![(9, 300), (9, 400)]);
	});
}

#[test]
fn live_shared_wallet_keeps_maxima_and_reuses_losing_paid_bids() {
	new_test_ext().execute_with(|| {
		live_auction_setup(4);
		set_argons(1, 700 * A + 1);
		auction_block(1, || {
			for miner in [2, 3, 4] {
				commit_funded_range(1, miner, 100 * A, 500 * A);
			}
		});
		auction_block(2, || {
			for miner in [2, 3, 4] {
				assert_ok!(MiningSlots::bid_max(
					RuntimeOrigin::signed(1),
					500 * A,
					Some([miner as u8; 32]),
					Some(miner),
					2
				));
			}
		});
		auction_block(3, || commit_funded_range(1, 5, 100 * A, 500 * A));
		assert_eq!(BidsForNextSlotCohort::<Test>::get().len(), 4);
		auction_block(4, || {
			assert_ok!(MiningSlots::bid_max(
				RuntimeOrigin::signed(1),
				500 * A,
				Some([5; 32]),
				Some(5),
				2
			));
		});
		for miner in [2, 3, 4, 5] {
			assert_eq!(paid(miner), Some(100 * A));
			assert_eq!(crate::StandingBids::<Test>::get(miner).unwrap().max, 500 * A);
		}
		assert_eq!(Balances::free_balance(1), 300 * A + 1);
		auction_block(5, || {
			assert_ok!(MiningSlots::bid(
				RuntimeOrigin::signed(7),
				176 * A,
				7.into(),
				None,
				Some(2),
				None
			));
		});
		for miner in [2, 3, 4] {
			assert_eq!(paid(miner), Some(175 * A + CENT));
			assert_eq!(crate::StandingBids::<Test>::get(miner).unwrap().max, 500 * A);
		}
		assert_eq!(paid(5), None);
		assert_eq!(paid(7), Some(176 * A));
		assert_eq!(Balances::free_balance(1), 175 * A - 3 * CENT + 1);
		assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 701 * A + 3 * CENT);
		assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 300);
	});
}

#[test]
fn live_shared_wallet_refunds_before_increases_and_releases_replacement_collateral() {
	for replacement in [false, true] {
		new_test_ext().execute_with(|| {
			live_auction_setup(2);
			set_argons(1, 80 * A + 1);
			auction_block(1, || {
				for miner in [2, 3] {
					commit_funded_range(1, miner, 40 * A, 100 * A);
				}
				commit_range(4, 0, 70 * A);
				commit_range(5, 0, 60 * A);
			});
			auction_block(2, || {
				for miner in [2, 3] {
					assert_ok!(MiningSlots::bid_max(
						RuntimeOrigin::signed(1),
						100 * A,
						Some([miner as u8; 32]),
						Some(miner),
						2
					));
				}
			});
			assert_eq!(Balances::free_balance(1), 1);
			auction_block(3, || {
				if replacement {
					commit_funded_range(1, 3, 40 * A, 100 * A);
				}
			});
			auction_block(4, || {
				if replacement {
					assert_ok!(MiningSlots::bid_max(
						RuntimeOrigin::signed(1),
						100 * A,
						Some([3; 32]),
						Some(3),
						2
					));
				}
				reveal_range(4, 0, 70 * A);
				reveal_range(5, 0, 60 * A);
			});
			assert_eq!(paid(2), Some(60 * A + CENT));
			assert_eq!(paid(3), None);
			assert_eq!(paid(4), Some(60 * A + CENT));
			assert_eq!(paid(5), None);
			assert_eq!(crate::StandingBids::<Test>::get(2).unwrap().max, 100 * A);
			assert_eq!(Balances::free_balance(1), 20 * A - CENT + 1);
			assert_eq!(Balances::free_balance(BidPoolAccountId::get()), 120 * A + 2 * CENT);
			assert_eq!(Ownership::balance_on_hold(&HoldReason::RegisterAsMiner.into(), &1), 100);
			assert!(!crate::PendingBids::<Test>::contains_key(3));
		});
	}
}

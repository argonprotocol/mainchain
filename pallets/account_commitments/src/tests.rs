use super::{mock::*, *};
use alloc::collections::BTreeMap;
use argon_primitives::{treasury::CollectAmounts, MICROGONS_PER_ARGON};
use frame_support::{
	assert_noop, assert_ok,
	traits::{OriginTrait, ReservableCurrency},
};
use polkadot_sdk::{pallet_balances::Call as BalancesCall, sp_runtime::traits::Dispatchable};

crate::transactional_call!(TransactionalCall, RuntimeCall, AccountCommitments);

fn terms(notice_frames: FrameId, argons: u128) -> CommitmentTerms {
	CommitmentTerms { notice_frames, exit_circulation: argons * MICROGONS_PER_ARGON }
}

fn effective_terms(account: u64) -> Option<CommitmentTerms> {
	let supply = CirculationAtFrameStart::<Test>::get()?;
	let record = CommitmentsByDefaultAccount::<Test>::get(LinkedWallets::default_account(&account))
		.commitment?;
	AccountCommitments::active_terms_at_frame(record, supply, CurrentFrame::get())
}

#[test]
fn activation_gates_signup_and_rewards_without_blocking_uncommitted_payments() {
	let mut ext = new_test_with_genesis::<Test>(|storage| {
		GenesisConfig::<Test>::default().assimilate_storage(storage).unwrap();
	});
	ext.execute_with(|| {
		start_frame(1, 1);
		assert!(!Activated::<Test>::exists());
		assert_eq!(AccountCommitments::reward_share(&1), Permill::one());
		assert_ok!(Balances::mint_into(&1, 101));
		InvestmentHistoryBackfilledToBlock::<Test>::put(43);

		assert_noop!(
			AccountCommitments::set_commitment(
				RuntimeOrigin::signed(1),
				Some(terms(30, 1_000)),
				0,
				0
			),
			Error::<Test>::NotActivated
		);
		let payment =
			RuntimeCall::Balances(BalancesCall::transfer_keep_alive { dest: 7, value: 20 });
		assert_ok!(TransactionalCall::from(payment.clone()).dispatch(RuntimeOrigin::signed(1)));
		assert_eq!(Balances::balance(&7), 20);
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(1).transfer_out_value_in_microgons, 20);
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(7).transfer_in_value_in_microgons, 20);

		assert_noop!(
			AccountCommitments::activate(RuntimeOrigin::signed(1)),
			DispatchError::BadOrigin
		);
		assert_ok!(AccountCommitments::activate(RuntimeOrigin::root()));
		System::assert_last_event(Event::Activated.into());
		assert_noop!(
			AccountCommitments::activate(RuntimeOrigin::root()),
			Error::<Test>::AlreadyActivated
		);
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_percent(1));
		assert_noop!(
			AccountCommitments::set_commitment(
				RuntimeOrigin::signed(1),
				Some(terms(30, 1_000)),
				0,
				0
			),
			Error::<Test>::InvestmentHistoryIncomplete
		);
		assert_ok!(TransactionalCall::from(payment).dispatch(RuntimeOrigin::signed(1)));
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(1).transfer_out_value_in_microgons, 40);

		assert_ok!(AccountCommitments::import_investment(
			RuntimeOrigin::root(),
			43,
			vec![InvestmentHistoryImport {
				account: 1,
				transfer_in_value_in_microgons: 100,
				transfer_out_value_in_microgons: 10,
			}]
			.try_into()
			.unwrap(),
			false
		));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			50
		);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(30, 1_000)),
			0,
			0
		));
	});
}

#[test]
fn only_default_can_bind_group_and_members_share_its_rate() {
	new_test_ext().execute_with(|| {
		let choice = terms(365, 500_000_000_000);
		assert_eq!(effective_terms(1), None);
		assert_noop!(
			AccountCommitments::set_commitment(RuntimeOrigin::signed(2), Some(choice), 0, 0),
			Error::<Test>::NotDefaultAccount
		);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(choice),
			0,
			0
		));
		assert_eq!(AccountCommitments::reward_share(&2), Permill::from_percent(50));
		assert_eq!(
			<(AccountCommitments, ()) as AccountCommitmentsProvider<u64, RuntimeCall>>::reward_share(&2),
			Permill::from_percent(50)
		);
	});
}

#[test]
fn full_commitment_requires_maximum_rolling_terms_and_no_group_withdrawals() {
	new_test_ext().execute_with(|| {
		assert_ok!(Balances::mint_into(&2, 100));
		assert_ok!(Ownership::mint_into(&2, 100));
		assert!(!AccountCommitments::is_fully_committed(&1).0);
		let maximum = CommitmentTerms {
			notice_frames: MaxNoticeFrames::get(),
			exit_circulation: ProgramExitCirculation::get(),
		};
		for choice in [
			CommitmentTerms { notice_frames: maximum.notice_frames - 1, ..maximum },
			CommitmentTerms { exit_circulation: maximum.exit_circulation - 1, ..maximum },
			maximum,
		] {
			assert_ok!(AccountCommitments::set_commitment(
				RuntimeOrigin::signed(1),
				Some(choice),
				0,
				0
			));
			assert_eq!(AccountCommitments::is_fully_committed(&2).0, choice == maximum);
		}

		// Settled withdrawals do not exclude fully recommitted capital; outstanding notices do.
		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.transfer_out_value_in_microgons = 100;
		});
		for asset in [AssetKind::Argon, AssetKind::Argonot] {
			assert!(AccountCommitments::is_fully_committed(&1).0);
			assert_ok!(AccountCommitments::request_withdrawable_funds(
				RuntimeOrigin::signed(2),
				asset,
				10
			));
			assert!(!AccountCommitments::is_fully_committed(&1).0);
			assert_ok!(AccountCommitments::commit_withdrawable_funds(
				RuntimeOrigin::signed(2),
				asset,
				10
			));
		}

		// Referral funds are withdrawable even though they reserve no investment value.
		assert_ok!(AccountCommitments::on_referral_reward_paid(&2, 10));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).reserved_withdrawable_value_in_microgons,
			0
		);
		assert!(!AccountCommitments::is_fully_committed(&1).0);
		assert_ok!(AccountCommitments::commit_withdrawable_funds(
			RuntimeOrigin::signed(2),
			AssetKind::Argon,
			10
		));
		assert!(AccountCommitments::is_fully_committed(&2).0);

		for change in [
			None,
			Some(CommitmentTerms { notice_frames: maximum.notice_frames - 1, ..maximum }),
			Some(CommitmentTerms { exit_circulation: maximum.exit_circulation - 1, ..maximum }),
		] {
			assert_ok!(AccountCommitments::set_commitment(RuntimeOrigin::signed(1), change, 0, 0));
			assert!(!AccountCommitments::is_fully_committed(&2).0);
			assert_ok!(AccountCommitments::set_commitment(
				RuntimeOrigin::signed(1),
				Some(maximum),
				0,
				0
			));
			assert!(AccountCommitments::is_fully_committed(&2).0);
		}

		CirculationAtFrameStart::<Test>::put(maximum.exit_circulation);
		assert!(!AccountCommitments::is_fully_committed(&1).0);
		CirculationAtFrameStart::<Test>::kill();
		assert!(!AccountCommitments::is_fully_committed(&1).0);
	});
}

#[test]
fn signup_holds_native_tokens_until_sent_or_recommitted() {
	new_test_ext().execute_with(|| {
		let wallet = RuntimeOrigin::signed(1);
		assert_ok!(Balances::mint_into(&1, 101));
		assert_ok!(Ownership::mint_into(&1, 51));
		assert_ok!(AccountCommitments::record_investment(&1, 200));
		PreviousArgonotQuote::set(Some(2 * MICROGONS_PER_ARGON));

		assert_ok!(AccountCommitments::set_commitment(
			wallet.clone(),
			Some(terms(30, 1_000)),
			60,
			20
		));
		let reason = HoldReason::WithdrawableFunds.into();
		assert_eq!(Balances::balance_on_hold(&reason, &1), 60);
		assert_eq!(Ownership::balance_on_hold(&reason, &1), 20);
		let record = CommitmentsByDefaultAccount::<Test>::get(1);
		assert_eq!(record.available_investment_in_microgons(), 100);
		assert_eq!(record.transfer_out_value_in_microgons, 0);
		// The reserved ARGON cannot also back a product position.
		assert!(<Balances as ReservableCurrency<u64>>::reserve(&1, 50).is_err());

		let payment =
			RuntimeCall::Ownership(BalancesCall::transfer_keep_alive { dest: 5, value: 20 });
		assert_ok!(TransactionalCall::from(payment).dispatch(wallet.clone()));
		assert_eq!(Ownership::balance(&5), 20);
		assert_eq!(Ownership::balance_on_hold(&reason, &1), 0);
		assert_ok!(AccountCommitments::commit_withdrawable_funds(wallet, AssetKind::Argon, 60));
		assert_eq!(Balances::balance_on_hold(&reason, &1), 0);
		assert_eq!(WithdrawalNoticeSlotsByAccount::<Test>::get(1), 0);
		let record = CommitmentsByDefaultAccount::<Test>::get(1);
		assert_eq!(record.available_investment_in_microgons(), 160);
		assert_eq!(record.transfer_out_value_in_microgons, 40);
	});
}

#[test]
fn signup_rolls_back_both_reservations_if_the_second_asset_cannot_be_held() {
	new_test_ext().execute_with(|| {
		let wallet = RuntimeOrigin::signed(1);
		let choice = Some(terms(30, 1_000));
		assert_ok!(Balances::mint_into(&1, 101));
		assert_ok!(Ownership::mint_into(&1, 11));
		assert_noop!(
			AccountCommitments::set_commitment(wallet.clone(), choice, 50, 20),
			TokenError::FundsUnavailable
		);
		assert_ok!(AccountCommitments::set_commitment(wallet, choice, 50, 10));
		assert_eq!(WithdrawalNoticeSlotsByAccount::<Test>::get(1), 2);
	});
}

#[test]
fn editing_or_rejoining_cannot_repeat_the_signup_choice() {
	new_test_ext().execute_with(|| {
		let wallet = RuntimeOrigin::signed(1);
		let choice = Some(terms(30, 1_000));
		assert_ok!(Balances::mint_into(&1, 101));
		assert_noop!(
			AccountCommitments::set_commitment(wallet.clone(), None, 50, 0),
			Error::<Test>::WithdrawableFundsOnlyAtSignup
		);
		assert_ok!(AccountCommitments::set_commitment(wallet.clone(), choice, 0, 0));
		assert_noop!(
			AccountCommitments::set_commitment(wallet.clone(), choice, 50, 0),
			Error::<Test>::WithdrawableFundsOnlyAtSignup
		);
		assert_ok!(AccountCommitments::set_commitment(wallet.clone(), None, 0, 0));
		CurrentFrame::set(31);
		assert_ok!(AccountCommitments::set_commitment(wallet.clone(), None, 0, 0));
		assert_noop!(
			AccountCommitments::set_commitment(wallet.clone(), choice, 50, 0),
			Error::<Test>::WithdrawableFundsOnlyAtSignup
		);
		assert_ok!(AccountCommitments::set_commitment(wallet, choice, 0, 0));
	});
}

#[test]
fn early_withdrawal_values_the_group_and_burns_only_the_explicitly_approved_assets() {
	new_test_ext().execute_with(|| {
		assert_ok!(Balances::mint_into(&1, 200));
		assert_ok!(Balances::mint_into(&2, 1_000));
		assert_ok!(Ownership::mint_into(&2, 100));
		PreviousArgonotQuote::set(Some(2 * MICROGONS_PER_ARGON));
		UncollectedEarnings::set(BTreeMap::from([(
			1,
			CollectAmounts { stake_earnings: 100, mining_micronots: 50, ..Default::default() },
		)]));
		MiningBidFunders::set(vec![1]);
		UnclaimedActivationGrants::set(BTreeMap::from([(1, 60)]));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(30, 1_000)),
			0,
			0
		));
		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.transfer_in_value_in_microgons = 600;
			record.investment_history_backfilled_to_block = Some(0);
		});

		let origin = RuntimeOrigin::signed(2);
		assert_noop!(
			AccountCommitments::approve_principal_exit(
				origin.clone(),
				AssetKind::Argon,
				100,
				100,
				55
			),
			Error::<Test>::OutstandingMiningBid
		);

		// The linked wallet wins the seat. Its funded bid is now part of the active seat basis.
		MiningBidFunders::set(Vec::new());
		ActiveMiningBidCosts::set(BTreeMap::from([(1, 200)]));
		assert_noop!(
			AccountCommitments::approve_principal_exit(
				origin.clone(),
				AssetKind::Argon,
				100,
				100,
				55
			),
			Error::<Test>::UncollectedEarnings
		);

		// After Collect, the wallets hold 1,600. The active seat adds 200 and the unpaid grant adds
		// 60.
		UncollectedEarnings::set(BTreeMap::new());
		assert_ok!(Balances::mint_into(&1, 100));
		assert_ok!(Ownership::mint_into(&1, 50));
		assert_noop!(
			AccountCommitments::approve_principal_exit(
				origin.clone(),
				AssetKind::Argon,
				100,
				100,
				54
			),
			Error::<Test>::InsufficientForfeiture
		);
		let issuance = Balances::total_issuance();
		let ownership_issuance = Ownership::total_issuance();
		assert_ok!(AccountCommitments::approve_principal_exit(
			origin.clone(),
			AssetKind::Argon,
			100,
			100,
			55
		));
		assert_eq!(Balances::total_issuance(), issuance - 100);
		assert_eq!(Ownership::total_issuance(), ownership_issuance - 55);
		assert_eq!(Balances::balance_on_hold(&HoldReason::WithdrawableFunds.into(), &2), 100);
		assert_eq!(
			WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(2, (AssetKind::Argon, 1)),
			Some(WithdrawableFunds { amount: 100, value_in_microgons: 100 })
		);
		let record = CommitmentsByDefaultAccount::<Test>::get(1);
		assert_eq!(record.available_investment_in_microgons(), 500);
		assert_eq!(record.forfeited_earnings_in_microgons, 210);
		assert_eq!(record.transfer_out_value_in_microgons, 0);

		// Recommitting restores the original principal. The approved burn stays paid.
		assert_ok!(AccountCommitments::commit_withdrawable_funds(
			origin.clone(),
			AssetKind::Argon,
			50
		));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			550
		);
		let payment =
			RuntimeCall::Balances(BalancesCall::transfer_keep_alive { dest: 7, value: 50 });
		assert_ok!(TransactionalCall::from(payment).dispatch(origin));
		assert_eq!(Balances::balance(&7), 50);
		let record = CommitmentsByDefaultAccount::<Test>::get(1);
		assert_eq!(record.available_investment_in_microgons(), 550);
		assert_eq!(record.forfeited_earnings_in_microgons, 210);
		assert_eq!(record.transfer_out_value_in_microgons, 50);
		assert_eq!(Balances::total_issuance(), issuance - 100);
	});
}

#[test]
fn history_coverage_defaults_to_genesis_or_the_first_live_block() {
	new_test_ext().execute_with(|| {
		assert_eq!(InvestmentHistoryBackfilledToBlock::<Test>::get(), Some(0));
		assert_ok!(AccountCommitments::ensure_investment_history_complete(&1));
		System::set_block_number(42);
		<AccountCommitments as Hooks<_>>::on_initialize(42);
		assert_eq!(InvestmentHistoryBackfilledToBlock::<Test>::get(), Some(0));

		InvestmentHistoryBackfilledToBlock::<Test>::kill();
		System::set_block_number(43);
		<AccountCommitments as Hooks<_>>::on_initialize(43);
		assert_eq!(InvestmentHistoryBackfilledToBlock::<Test>::get(), Some(43));
		assert_noop!(
			AccountCommitments::ensure_investment_history_complete(&1),
			Error::<Test>::InvestmentHistoryIncomplete
		);

		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.investment_history_backfilled_to_block = Some(0);
		});
		assert_ok!(AccountCommitments::ensure_investment_history_complete(&1));
		System::set_block_number(90);
		<AccountCommitments as Hooks<_>>::on_initialize(90);
		assert_eq!(InvestmentHistoryBackfilledToBlock::<Test>::get(), Some(43));
	});
}

#[test]
fn backfill_adds_history_before_enrollment_and_retries_failed_entries() {
	new_test_ext().execute_with(|| {
		InvestmentHistoryBackfilledToBlock::<Test>::put(43);
		assert_ok!(Balances::mint_into(&1, 1_000));
		assert_ok!(AccountCommitments::record_investment(&1, 40));
		// A live deposit arriving after preparation is independent of the historical contribution.
		assert_ok!(AccountCommitments::record_investment(&1, 12));
		CommitmentsByDefaultAccount::<Test>::mutate(7, |record| {
			record.transfer_in_value_in_microgons = Balance::MAX;
		});
		let before_failure = CommitmentsByDefaultAccount::<Test>::get(7);
		let imports: BoundedVec<_, <Test as Config>::MaxInvestmentImports> = vec![
			InvestmentHistoryImport {
				account: 1,
				transfer_in_value_in_microgons: 220,
				transfer_out_value_in_microgons: 70,
			},
			InvestmentHistoryImport {
				account: 7,
				transfer_in_value_in_microgons: 1,
				transfer_out_value_in_microgons: 0,
			},
			InvestmentHistoryImport {
				account: 8,
				transfer_in_value_in_microgons: 30,
				transfer_out_value_in_microgons: 10,
			},
		]
		.try_into()
		.unwrap();
		assert_noop!(
			AccountCommitments::import_investment(
				RuntimeOrigin::signed(1),
				43,
				imports.clone(),
				false
			),
			DispatchError::BadOrigin
		);
		assert_noop!(
			AccountCommitments::import_investment(
				RuntimeOrigin::root(),
				42,
				imports.clone(),
				false
			),
			Error::<Test>::InvalidInvestmentHistoryRange
		);
		assert_ok!(AccountCommitments::import_investment(
			RuntimeOrigin::root(),
			43,
			imports.clone(),
			true
		));
		let imported = CommitmentsByDefaultAccount::<Test>::get(1);
		assert_eq!(imported.available_investment_in_microgons(), 202);
		assert_eq!(imported.reserved_withdrawable_value_in_microgons, 0);

		assert_eq!(imported.transfer_in_value_in_microgons, 272);
		assert_eq!(imported.transfer_out_value_in_microgons, 70);
		assert_eq!(imported.investment_history_backfilled_to_block, Some(0));

		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(7), before_failure);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(8).available_investment_in_microgons(),
			20
		);
		assert_eq!(InvestmentHistoryBackfilledToBlock::<Test>::get(), Some(43));
		System::assert_has_event(
			Event::<Test>::InvestmentHistoryImportResult {
				account: 7,
				result: Err(ArithmeticError::Overflow.into()),
			}
			.into(),
		);

		// Completed accounts stay unchanged when the batch is retried.
		assert_ok!(AccountCommitments::import_investment(
			RuntimeOrigin::root(),
			43,
			imports,
			false
		));
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(1), imported);
		let corrected = vec![InvestmentHistoryImport {
			account: 7,
			transfer_in_value_in_microgons: 0,
			transfer_out_value_in_microgons: 0,
		}]
		.try_into()
		.unwrap();
		assert_ok!(AccountCommitments::import_investment(
			RuntimeOrigin::root(),
			43,
			corrected,
			false
		));
		assert_ok!(AccountCommitments::ensure_investment_history_complete(&7));

		// This account can enroll after its own import while the global job is still open.
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(30, 1_000)),
			60,
			0
		));
		assert_eq!(Balances::balance_on_hold(&TestHoldReason::WithdrawableFunds, &1), 60);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			142
		);

		// Root closes the one-time job after checking all account results. Future wallets default
		// to zero.
		assert_ok!(AccountCommitments::import_investment(
			RuntimeOrigin::root(),
			43,
			BoundedVec::default(),
			true
		));
		assert_eq!(InvestmentHistoryBackfilledToBlock::<Test>::get(), Some(0));
		assert_ok!(AccountCommitments::ensure_investment_history_complete(&99));
	});
}

#[test]
fn incomplete_history_blocks_enrollment_and_linking_but_allows_uncommitted_payments() {
	new_test_ext().execute_with(|| {
		InvestmentHistoryBackfilledToBlock::<Test>::put(43);
		assert_ok!(Balances::mint_into(&1, 100));
		assert_ok!(Ownership::mint_into(&1, 100));
		let origin = RuntimeOrigin::signed(1);
		for (terms, argons, argonots) in
			[(Some(terms(30, 1_000)), 0, 0), (Some(terms(30, 1_000)), 10, 10), (None, 0, 0)]
		{
			assert_noop!(
				AccountCommitments::set_commitment(origin.clone(), terms, argons, argonots),
				Error::<Test>::InvestmentHistoryIncomplete
			);
		}

		for payment in [
			RuntimeCall::Balances(BalancesCall::transfer_keep_alive { dest: 7, value: 10 }),
			RuntimeCall::Ownership(BalancesCall::transfer_keep_alive { dest: 7, value: 10 }),
			RuntimeCall::Balances(BalancesCall::burn { value: 10, keep_alive: true }),
		] {
			assert_ok!(TransactionalCall::from(payment).dispatch(origin.clone()));
		}
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(1).transfer_out_value_in_microgons, 20);
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(7).transfer_in_value_in_microgons, 20);

		assert_noop!(
			AccountCommitments::on_operational_registration(&1, &[1, 7]),
			Error::<Test>::InvestmentHistoryIncomplete
		);
		let imports = vec![InvestmentHistoryImport {
			account: 1,
			transfer_in_value_in_microgons: 100,
			transfer_out_value_in_microgons: 0,
		}]
		.try_into()
		.unwrap();
		assert_ok!(AccountCommitments::import_investment(
			RuntimeOrigin::root(),
			43,
			imports,
			false
		));
		assert_noop!(
			AccountCommitments::on_operational_registration(&1, &[1, 7]),
			Error::<Test>::InvestmentHistoryIncomplete
		);

		let imports = vec![InvestmentHistoryImport {
			account: 7,
			transfer_in_value_in_microgons: 20,
			transfer_out_value_in_microgons: 0,
		}]
		.try_into()
		.unwrap();
		assert_ok!(AccountCommitments::import_investment(
			RuntimeOrigin::root(),
			43,
			imports,
			false
		));
		assert_ok!(AccountCommitments::on_operational_registration(&1, &[7, 1, 7]));
		let linked = CommitmentsByDefaultAccount::<Test>::get(1);
		assert_eq!(linked.available_investment_in_microgons(), 120);
		assert_eq!(linked.investment_history_backfilled_to_block, Some(0));
	});
}

#[test]
fn early_withdrawal_counts_locked_capital_but_cannot_burn_or_release_it() {
	new_test_ext().execute_with(|| {
		assert_ok!(Balances::mint_into(&2, 998));
		assert_ok!(Balances::reserve(&2, 900));
		// The payer still owns the product reserve. The gateway tips in both wallets are
		// already part of outbound payments and must contribute nothing to the burn.
		assert_ok!(Balances::mint_into(&1, 101));
		assert_ok!(Balances::hold(&TestHoldReason::GatewayTip, &1, 100));
		assert_ok!(Ownership::mint_into(&2, 51));
		assert_ok!(Ownership::hold(&TestHoldReason::GatewayTip, &2, 50));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(30, 1_000)),
			0,
			0
		));
		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.transfer_in_value_in_microgons = 100;
			record.investment_history_backfilled_to_block = Some(0);
		});
		assert_noop!(
			AccountCommitments::approve_principal_exit(
				RuntimeOrigin::signed(2),
				AssetKind::Argon,
				11,
				99,
				0
			),
			TokenError::FundsUnavailable
		);
		assert_ok!(AccountCommitments::approve_principal_exit(
			RuntimeOrigin::signed(2),
			AssetKind::Argon,
			9,
			81,
			0
		));
		assert_eq!(Balances::total_balance(&2), 917);
		assert_eq!(Balances::reserved_balance(2), 909);
		assert_eq!(Balances::balance_on_hold(&HoldReason::WithdrawableFunds.into(), &2), 9);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			91
		);
	});
}

#[test]
fn early_withdrawal_requires_sufficient_investment_and_rounds_the_burn_up() {
	new_test_ext().execute_with(|| {
		assert_ok!(Balances::mint_into(&2, 10));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(30, 1_000)),
			0,
			0
		));
		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.transfer_in_value_in_microgons = 3
		});

		assert_noop!(
			AccountCommitments::approve_principal_exit(
				RuntimeOrigin::signed(2),
				AssetKind::Argon,
				4,
				6,
				0
			),
			Error::<Test>::InsufficientInvestment
		);
		assert_noop!(
			AccountCommitments::approve_principal_exit(
				RuntimeOrigin::signed(2),
				AssetKind::Argon,
				1,
				2,
				0
			),
			Error::<Test>::InsufficientForfeiture
		);
		assert_ok!(AccountCommitments::approve_principal_exit(
			RuntimeOrigin::signed(2),
			AssetKind::Argon,
			1,
			3,
			0
		));
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(1).forfeited_earnings_in_microgons, 3);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			2
		);
	});
}

#[test]
fn releasing_all_investment_forfeits_all_net_earnings_and_a_loss_requires_no_burn() {
	for (balance, burn) in [(130, 100), (20, 0)] {
		new_test_ext().execute_with(|| {
			assert_ok!(Balances::mint_into(&2, balance));
			// A persistent position can keep this wallet alive when all liquid funds are reserved.
			System::inc_providers(&2);
			assert_ok!(AccountCommitments::set_commitment(
				RuntimeOrigin::signed(1),
				Some(terms(30, 1_000)),
				0,
				0
			));
			CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
				record.transfer_in_value_in_microgons = 30;
				record.investment_history_backfilled_to_block = Some(0);
			});
			let released = 30.min(balance);
			assert_ok!(AccountCommitments::approve_principal_exit(
				RuntimeOrigin::signed(2),
				AssetKind::Argon,
				released,
				burn,
				0
			));
			assert_eq!(
				CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
				30 - released
			);
			assert_eq!(Balances::total_balance(&2), released);
		});
	}
}

#[test]
fn ordinary_withdrawals_recover_principal_before_earnings() {
	new_test_ext().execute_with(|| {
		let wallet = RuntimeOrigin::signed(2);
		assert_ok!(Balances::mint_into(&2, 120));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(30, 1_000)),
			0,
			0
		));
		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.transfer_in_value_in_microgons = 60;
			record.investment_history_backfilled_to_block = Some(0);
		});

		// With 60 invested and 60 earned, reserving 40 leaves 20 eligible for a principal exit.
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			wallet.clone(),
			AssetKind::Argon,
			40
		));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			20
		);
		assert_ok!(AccountCommitments::commit_withdrawable_funds(
			wallet.clone(),
			AssetKind::Argon,
			10
		));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			30
		);
		assert_eq!(
			WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(2, (AssetKind::Argon, 31)),
			Some(WithdrawableFunds { amount: 30, value_in_microgons: 30 })
		);

		assert_noop!(
			AccountCommitments::approve_principal_exit(wallet.clone(), AssetKind::Argon, 10, 19, 0),
			Error::<Test>::InsufficientForfeiture
		);
		assert_ok!(AccountCommitments::approve_principal_exit(wallet, AssetKind::Argon, 10, 20, 0));
		let record = CommitmentsByDefaultAccount::<Test>::get(1);
		assert_eq!(record.available_investment_in_microgons(), 20);
		assert_eq!(record.forfeited_earnings_in_microgons, 20);
		assert_eq!(record.transfer_in_value_in_microgons, 60);
		assert_eq!(record.transfer_out_value_in_microgons, 0);
	});
}

#[test]
fn sending_and_recommitting_withdrawals_repays_principal_across_the_account() {
	for sending_wallet in [1, 2] {
		new_test_ext().execute_with(|| {
			assert_ok!(Balances::mint_into(&1, 65));
			assert_ok!(Balances::mint_into(&sending_wallet, 55));
			let owner = RuntimeOrigin::signed(1);
			assert_ok!(AccountCommitments::set_commitment(
				owner.clone(),
				Some(terms(30, 1_000)),
				0,
				0
			));
			CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
				record.transfer_in_value_in_microgons = 60;
				record.investment_history_backfilled_to_block = Some(0);
			});
			assert_ok!(AccountCommitments::request_withdrawable_funds(
				owner.clone(),
				AssetKind::Argon,
				60
			));
			let sender = RuntimeOrigin::signed(sending_wallet);
			assert_ok!(AccountCommitments::request_withdrawable_funds(
				sender.clone(),
				AssetKind::Argon,
				40
			));

			CurrentFrame::set(31);
			let payment =
				RuntimeCall::Balances(BalancesCall::transfer_keep_alive { dest: 7, value: 40 });
			assert_ok!(TransactionalCall::from(payment).dispatch(sender));
			assert_ok!(AccountCommitments::commit_withdrawable_funds(
				owner.clone(),
				AssetKind::Argon,
				60
			));
			let record = CommitmentsByDefaultAccount::<Test>::get(1);
			assert_eq!(record.available_investment_in_microgons(), 20);
			assert_eq!(record.reserved_withdrawable_value_in_microgons, 0);

			assert_eq!(record.transfer_out_value_in_microgons, 40);
			assert_noop!(
				AccountCommitments::approve_principal_exit(owner, AssetKind::Argon, 21, 0, 0),
				Error::<Test>::InsufficientInvestment
			);
		});
	}
}

#[test]
fn repeated_edits_preserve_original_notice_and_cannot_lower_target_immediately() {
	new_test_ext().execute_with(|| {
		let origin = RuntimeOrigin::signed(1);
		assert_ok!(AccountCommitments::set_commitment(
			origin.clone(),
			Some(terms(365, 1_000_000_000_000)),
			0,
			0
		));
		assert_ok!(AccountCommitments::set_commitment(
			origin.clone(),
			Some(terms(90, 1_000_000_000_000)),
			0,
			0
		));
		assert_eq!(AccountCommitments::reward_share(&1), Permill::one());
		CurrentFrame::set(2);
		assert_eq!(effective_terms(1), Some(terms(364, 1_000_000_000_000)));
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_parts(997_260));
		assert_ok!(AccountCommitments::set_commitment(
			origin.clone(),
			Some(terms(30, 500_000_000_000)),
			0,
			0
		));
		CurrentFrame::set(101);
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_parts(726_027));
		assert_ok!(AccountCommitments::set_commitment(
			origin.clone(),
			Some(terms(30, 100_000_000_000)),
			0,
			0
		));
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_parts(726_027));
		CurrentFrame::set(365);
		assert_eq!(effective_terms(1), Some(terms(1, 1_000_000_000_000)));
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_percent(1));
		CurrentFrame::set(366);
		assert_eq!(effective_terms(1), Some(terms(30, 100_000_000_000)));
		assert_ok!(AccountCommitments::set_commitment(origin.clone(), None, 0, 0));
		CurrentFrame::set(395);
		assert_ok!(AccountCommitments::set_commitment(origin.clone(), None, 0, 0));
		assert_eq!(effective_terms(1), Some(terms(1, 100_000_000_000)));
		CurrentFrame::set(396);
		assert_ok!(AccountCommitments::set_commitment(origin, None, 0, 0));
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(1).commitment, None);
	});
}

#[test]
fn activation_samples_issuance_before_first_frame_enrollment() {
	new_test_with_genesis::<Test>(|_| {}).execute_with(|| {
		System::set_block_number(1);
		Balances::mint_into(&5, 100 * MICROGONS_PER_ARGON).unwrap();
		assert_ok!(AccountCommitments::activate(RuntimeOrigin::root()));
		InvestmentHistoryBackfilledToBlock::<Test>::put(0);
		let choice = terms(365, 500_000_000_000);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(choice),
			0,
			0
		));
		assert_eq!(CirculationAtFrameStart::<Test>::get(), Some(Balances::total_issuance()));
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_percent(50));

		start_frame(1, 5);
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_percent(50));
	});
}

#[test]
fn intra_frame_crossings_do_not_release_commitments_or_change_payouts() {
	new_test_ext().execute_with(|| {
		let choice = terms(365, 500_000_000_000);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(choice),
			0,
			0
		));
		let opening = Balances::total_issuance();
		let spike = ProgramExitCirculation::get() - opening;
		Balances::mint_into(&5, spike).unwrap();
		System::set_block_number(2);
		AccountCommitments::on_initialize(2);
		assert_eq!(effective_terms(1), Some(choice));
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_percent(50));

		Balances::burn_from(&5, spike, Preservation::Preserve, Precision::Exact, Fortitude::Force)
			.unwrap();
		start_frame(2, 4);
		assert_eq!(CirculationAtFrameStart::<Test>::get(), Some(opening));
		assert_eq!(effective_terms(1), Some(choice));
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_percent(50));
	});
}

#[test]
fn a_wallet_can_exit_at_its_target_or_keep_its_terms_if_circulation_falls() {
	new_test_ext().execute_with(|| {
		let choice = terms(365, 500_000_000_000);
		for owner in [1, 7] {
			assert_ok!(AccountCommitments::set_commitment(
				RuntimeOrigin::signed(owner),
				Some(choice),
				0,
				0
			));
		}

		let increase = choice.exit_circulation - Balances::total_issuance();
		Balances::mint_into(&5, increase).unwrap();
		start_frame(2, 2);
		assert_eq!(effective_terms(1), None);
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_percent(1));
		assert_ok!(AccountCommitments::set_commitment(RuntimeOrigin::signed(7), None, 0, 0));

		Balances::burn_from(
			&5,
			increase,
			Preservation::Preserve,
			Precision::Exact,
			Fortitude::Force,
		)
		.unwrap();
		start_frame(3, 3);
		assert_eq!(effective_terms(1), Some(choice));
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_percent(50));
		assert_eq!(effective_terms(7), None);
		assert_eq!(AccountCommitments::reward_share(&7), Permill::from_percent(1));
	});
}

#[test]
fn all_wallets_receive_full_rewards_while_circulation_meets_the_program_threshold() {
	new_test_ext().execute_with(|| {
		let choice = terms(365, 500_000_000_000);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(choice),
			0,
			0
		));

		let increase = ProgramExitCirculation::get() - Balances::total_issuance();
		Balances::mint_into(&5, increase).unwrap();
		start_frame(2, 2);
		assert_eq!(AccountCommitments::reward_share(&2), Permill::one());
		assert_eq!(AccountCommitments::reward_share(&7), Permill::one());

		Balances::burn_from(
			&5,
			increase,
			Preservation::Preserve,
			Precision::Exact,
			Fortitude::Force,
		)
		.unwrap();
		start_frame(3, 3);
		assert_eq!(AccountCommitments::reward_share(&2), Permill::from_percent(50));
		assert_eq!(AccountCommitments::reward_share(&7), Permill::from_percent(1));
	});
}

#[test]
fn lower_notice_maximum_preserves_existing_terms_and_limits_their_time_multiplier() {
	new_test_ext().execute_with(|| {
		let owner = RuntimeOrigin::signed(1);
		let choice = terms(365, 500_000_000_000);
		assert_ok!(AccountCommitments::set_commitment(owner.clone(), Some(choice), 0, 0));

		MaxNoticeFrames::set(90);
		assert_eq!(effective_terms(1), Some(choice));
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_percent(50));
		assert_noop!(
			AccountCommitments::set_commitment(
				owner.clone(),
				Some(terms(91, 500_000_000_000)),
				0,
				0
			),
			Error::<Test>::InvalidNotice
		);
		assert_ok!(AccountCommitments::set_commitment(
			owner,
			Some(terms(90, 500_000_000_000)),
			0,
			0
		));
		CurrentFrame::set(276);
		assert_eq!(effective_terms(1), Some(terms(90, 500_000_000_000)));
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_percent(50));
	});
}

#[test]
fn an_existing_commitment_can_exit_when_the_runtime_lowers_the_program_threshold() {
	new_test_ext().execute_with(|| {
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(90, 1_000)),
			0,
			0
		));
		let supply = Balances::total_issuance();
		ProgramExitCirculation::set(supply);
		start_frame(2, 2);

		assert_ok!(AccountCommitments::set_commitment(RuntimeOrigin::signed(1), None, 0, 0));
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(1).commitment, None);
		assert_eq!(AccountCommitments::reward_share(&1), Permill::one());
	});
}

#[test]
fn a_wallet_can_link_after_serving_its_exit_notice() {
	new_test_ext().execute_with(|| {
		let choice = terms(90, 500);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(choice),
			0,
			0
		));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(7),
			Some(choice),
			0,
			0
		));
		assert_noop!(
			AccountCommitments::on_operational_registration(&1, &[1, 7]),
			Error::<Test>::AccountAlreadyCommitted
		);

		assert_ok!(AccountCommitments::set_commitment(RuntimeOrigin::signed(7), None, 0, 0));
		CurrentFrame::set(90);
		assert_noop!(
			AccountCommitments::on_operational_registration(&1, &[1, 7]),
			Error::<Test>::AccountAlreadyCommitted
		);

		CurrentFrame::set(91);
		assert_ok!(AccountCommitments::on_operational_registration(&1, &[1, 7]));
		assert!(!CommitmentsByDefaultAccount::<Test>::contains_key(7));
		assert_eq!(effective_terms(1), Some(choice));
	});
}

#[test]
fn weak_notice_or_exit_target_limits_early_payouts() {
	for (notice, exit, payout) in [
		(30, 1_000_000_000_000, 82_194),
		(180, 1_000_000_000_000, 493_152),
		(365, 1_000_000_000_000, 1_000_000),
		(365, 100_000_000, 10_002),
		(30, 100_000_000, 10_002),
	] {
		new_test_ext().execute_with(|| {
			let supply = 2_000_000 * MICROGONS_PER_ARGON;
			Balances::mint_into(&5, supply - Balances::total_issuance()).unwrap();
			start_frame(2, 2);
			assert_ok!(AccountCommitments::set_commitment(
				RuntimeOrigin::signed(1),
				Some(terms(notice, exit)),
				0,
				0
			));
			assert_eq!(AccountCommitments::reward_share(&1), Permill::from_parts(payout));
		});
	}
}

#[test]
fn existing_and_new_commitments_receive_the_same_rising_rate() {
	new_test_ext().execute_with(|| {
		let choice = terms(180, 1_000_000_000_000);
		let initial = 2_000_000 * MICROGONS_PER_ARGON;
		Balances::mint_into(&5, initial - Balances::total_issuance()).unwrap();
		start_frame(2, 2);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(choice),
			0,
			0
		));
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_parts(493_152));

		let halfway = 500_000_000_000 * MICROGONS_PER_ARGON;
		Balances::mint_into(&5, halfway - Balances::total_issuance()).unwrap();
		start_frame(3, 3);
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_parts(746_575));
		assert_eq!(AccountCommitments::reward_share(&7), Permill::from_percent(1));

		let near_exit = 999_000_000_000 * MICROGONS_PER_ARGON;
		Balances::mint_into(&5, near_exit - Balances::total_issuance()).unwrap();
		start_frame(4, 4);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(7),
			Some(choice),
			0,
			0
		));
		assert_eq!(AccountCommitments::reward_share(&1), Permill::from_parts(999_493));
		assert_eq!(AccountCommitments::reward_share(&7), AccountCommitments::reward_share(&1));

		let program_exit = ProgramExitCirculation::get();
		Balances::mint_into(&5, program_exit - Balances::total_issuance()).unwrap();
		start_frame(5, 5);
		assert_eq!(AccountCommitments::reward_share(&1), Permill::one());
		assert_eq!(AccountCommitments::reward_share(&7), Permill::one());
		assert_eq!(AccountCommitments::reward_share(&9), Permill::one());
	});
}

#[test]
fn repeating_a_lower_target_keeps_the_original_notice_deadline() {
	new_test_ext().execute_with(|| {
		let owner = RuntimeOrigin::signed(1);
		let next = terms(90, 200);
		assert_ok!(AccountCommitments::set_commitment(owner.clone(), Some(terms(30, 2_000)), 0, 0));
		assert_ok!(AccountCommitments::set_commitment(owner.clone(), Some(next), 0, 0));

		let extra = 150 * MICROGONS_PER_ARGON;
		Balances::mint_into(&5, extra).unwrap();
		start_frame(2, 2);
		Balances::burn_from(&5, extra, Preservation::Preserve, Precision::Exact, Fortitude::Force)
			.unwrap();
		start_frame(3, 3);

		assert_ok!(AccountCommitments::set_commitment(owner, Some(next), 0, 0));
		assert_eq!(effective_terms(1), Some(terms(28, 2_000)));
		CurrentFrame::set(31);
		assert_eq!(effective_terms(1), Some(next));
	});
}

#[test]
fn short_notices_and_small_unrounded_exit_targets_are_valid() {
	new_test_ext().execute_with(|| {
		let supply = 2_000_000 * MICROGONS_PER_ARGON;
		Balances::mint_into(&5, supply - Balances::total_issuance()).unwrap();
		start_frame(2, 2);

		let choice = CommitmentTerms { notice_frames: 1, exit_circulation: supply + 1 };
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(choice),
			0,
			0
		));
		assert_eq!(effective_terms(1), Some(choice));
	});
}

#[test]
fn invalid_changes_leave_the_current_commitment_in_force() {
	new_test_ext().execute_with(|| {
		let owner = RuntimeOrigin::signed(1);
		let choice = terms(90, 1_000);
		assert_ok!(AccountCommitments::set_commitment(owner.clone(), Some(choice), 0, 0));
		for (bad, error) in [
			(terms(0, 1_000), Error::<Test>::InvalidNotice),
			(terms(366, 1_000), Error::<Test>::InvalidNotice),
			(terms(90, 100), Error::<Test>::InvalidExitCirculation),
			(terms(90, 1_000_000_000_001), Error::<Test>::InvalidExitCirculation),
		] {
			assert_noop!(AccountCommitments::set_commitment(owner.clone(), Some(bad), 0, 0), error);
		}
		assert_eq!(effective_terms(1), Some(choice));
	});
}

#[test]
fn released_commitments_are_cleared_only_when_all_members_can_link() {
	new_test_ext().execute_with(|| {
		CommitmentsByDefaultAccount::<Test>::mutate(7, |record| {
			record.transfer_in_value_in_microgons = 60
		});
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(7),
			Some(terms(90, 200)),
			0,
			0
		));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(8),
			Some(terms(90, 300)),
			0,
			0
		));

		Balances::mint_into(&5, 100 * MICROGONS_PER_ARGON).unwrap();
		start_frame(2, 2);
		assert_noop!(
			AccountCommitments::on_operational_registration(&1, &[7, 1, 8]),
			Error::<Test>::AccountAlreadyCommitted
		);

		Balances::mint_into(&5, 100 * MICROGONS_PER_ARGON).unwrap();
		start_frame(3, 3);
		assert_ok!(AccountCommitments::on_operational_registration(&1, &[7, 1, 8]));
		assert!(!CommitmentsByDefaultAccount::<Test>::contains_key(7));
		assert!(!CommitmentsByDefaultAccount::<Test>::contains_key(8));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			60
		);
		assert_noop!(
			AccountCommitments::set_commitment(
				RuntimeOrigin::signed(1),
				Some(terms(90, 500)),
				1,
				0
			),
			Error::<Test>::WithdrawableFundsOnlyAtSignup
		);
	});
}

#[test]
fn linking_counts_investment_and_transfer_history_once_per_wallet() {
	new_test_ext().execute_with(|| {
		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.forfeited_earnings_in_microgons = 3;
			record.investment_history_backfilled_to_block = Some(0);
			record.transfer_in_value_in_microgons = 100;
			record.transfer_out_value_in_microgons = 60;
		});
		CommitmentsByDefaultAccount::<Test>::mutate(7, |record| {
			record.forfeited_earnings_in_microgons = 4;
			record.transfer_in_value_in_microgons = 120;
			record.transfer_out_value_in_microgons = 60;
		});
		CommitmentsByDefaultAccount::<Test>::mutate(8, |record| {
			record.transfer_in_value_in_microgons = 50;
			record.transfer_out_value_in_microgons = 50;
		});

		assert_ok!(AccountCommitments::on_operational_registration(&1, &[7, 1, 7, 8]));
		assert!(!CommitmentsByDefaultAccount::<Test>::contains_key(7));
		assert!(!CommitmentsByDefaultAccount::<Test>::contains_key(8));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).investment_history_backfilled_to_block,
			Some(0)
		);
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(1).forfeited_earnings_in_microgons, 7);
		assert_ok!(AccountCommitments::set_commitment(RuntimeOrigin::signed(1), None, 0, 0));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			100
		);
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(1).transfer_in_value_in_microgons, 270);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).transfer_out_value_in_microgons,
			170
		);
	});
}

#[test]
fn paid_referrals_are_held_by_the_claimant_and_can_be_sent_or_recommitted() {
	new_test_ext().execute_with(|| {
		let reason = HoldReason::WithdrawableFunds.into();
		assert_ok!(Balances::mint_into(&2, 16));
		assert_ok!(AccountCommitments::on_referral_reward_paid(&2, 5));
		assert_eq!(Balances::balance_on_hold(&reason, &2), 0);

		assert_ok!(AccountCommitments::record_investment(&1, 100));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(30, 1_000)),
			0,
			0,
		));
		assert_ok!(AccountCommitments::on_referral_reward_paid(&2, 15));
		assert_eq!(Balances::balance_on_hold(&reason, &2), 15);
		assert!(<Balances as ReservableCurrency<u64>>::reserve(&2, 5).is_err());

		let pay = |amount| {
			TransactionalCall::from(RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
				dest: 3,
				value: amount,
			}))
		};
		assert_noop!(pay(5).dispatch(RuntimeOrigin::signed(1)), Error::<Test>::InsufficientNotice);
		let mut filtered = RuntimeOrigin::signed(2);
		filtered.add_filter(|_| false);
		assert!(pay(5).dispatch(filtered).is_err());
		assert_eq!(Balances::balance_on_hold(&reason, &2), 15);

		assert_ok!(pay(5).dispatch(RuntimeOrigin::signed(2)));
		assert_eq!(Balances::balance_on_hold(&reason, &2), 10);
		let history =
			CommitmentsByDefaultAccount::<Test>::get(1).investment_history_backfilled_to_block;
		System::set_block_number(System::block_number() + 1);
		assert_ok!(AccountCommitments::commit_withdrawable_funds(
			RuntimeOrigin::signed(2),
			AssetKind::Argon,
			10,
		));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).investment_history_backfilled_to_block,
			history
		);
		assert_eq!(Balances::balance_on_hold(&reason, &2), 0);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			95
		);

		assert_ok!(AccountCommitments::set_commitment(RuntimeOrigin::signed(1), None, 0, 0));
		assert_ok!(AccountCommitments::on_referral_reward_paid(&2, 3));
		assert_eq!(Balances::balance_on_hold(&reason, &2), 3);
		CurrentFrame::set(31);
		assert_ok!(AccountCommitments::on_referral_reward_paid(&2, 2));
		assert_eq!(Balances::balance_on_hold(&reason, &2), 3);
	});
}

#[test]
fn a_notice_reserves_only_the_requested_asset_and_preserves_the_remaining_commitment() {
	new_test_ext().execute_with(|| {
		let origin = RuntimeOrigin::signed(2);
		assert_ok!(Balances::mint_into(&2, 501));
		assert_ok!(Ownership::mint_into(&2, 301));
		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.transfer_in_value_in_microgons = 702;
		});
		PreviousArgonotQuote::set(Some(3 * MICROGONS_PER_ARGON));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(90, 10_000)),
			0,
			0
		));
		let share = AccountCommitments::reward_share(&2);

		assert_ok!(AccountCommitments::request_withdrawable_funds(
			origin.clone(),
			AssetKind::Argon,
			60
		));
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			origin.clone(),
			AssetKind::Argon,
			40
		));
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			origin.clone(),
			AssetKind::Argonot,
			50
		));
		let reason = HoldReason::WithdrawableFunds.into();
		assert_eq!(Balances::balance_on_hold(&reason, &2), 100);
		assert_eq!(Ownership::balance_on_hold(&reason, &2), 50);
		assert_eq!(Balances::balance(&2), 401);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			452
		);
		assert_eq!(
			WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(2, (AssetKind::Argonot, 91)),
			Some(WithdrawableFunds { amount: 50, value_in_microgons: 150 })
		);

		let pay = |amount| {
			RuntimeCall::Balances(BalancesCall::transfer_keep_alive { dest: 7, value: amount })
		};

		CurrentFrame::set(90);
		assert_noop!(
			TransactionalCall::from(pay(100)).dispatch(origin.clone()),
			Error::<Test>::InsufficientNotice
		);
		CurrentFrame::set(91);
		assert_noop!(
			TransactionalCall::from(pay(1)).dispatch(RuntimeOrigin::signed(1)),
			Error::<Test>::InsufficientNotice
		);
		assert_noop!(
			TransactionalCall::from(pay(101)).dispatch(origin.clone()),
			Error::<Test>::InsufficientNotice
		);
		assert_ok!(TransactionalCall::from(pay(100)).dispatch(origin.clone()));
		assert_eq!(Balances::balance(&7), 100);
		assert_eq!(Balances::balance(&2), 401);
		assert_eq!(AccountCommitments::reward_share(&2), share);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			452
		);
		assert_noop!(
			TransactionalCall::from(pay(1)).dispatch(origin.clone()),
			Error::<Test>::InsufficientNotice
		);

		PreviousArgonotQuote::set(Some(7 * MICROGONS_PER_ARGON));
		assert_ok!(AccountCommitments::commit_withdrawable_funds(
			origin.clone(),
			AssetKind::Argonot,
			20
		));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			512
		);
		let pay_argonot =
			RuntimeCall::Ownership(BalancesCall::transfer_keep_alive { dest: 7, value: 30 });
		assert_ok!(TransactionalCall::from(pay_argonot).dispatch(origin));
		assert_eq!(Ownership::balance(&7), 30);
		assert_eq!(Ownership::balance_on_hold(&reason, &2), 0);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			392
		);
		assert!(WithdrawableFundsByAccountAndMaturityFrame::<Test>::iter_prefix(2)
			.next()
			.is_none());
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(1).transfer_in_value_in_microgons, 702);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).transfer_out_value_in_microgons,
			310
		);
	});
}

#[test]
fn a_failed_payment_preserves_the_notice_and_a_reached_target_releases_it_early() {
	new_test_ext().execute_with(|| {
		let origin = RuntimeOrigin::signed(1);
		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.transfer_in_value_in_microgons = 200;
		});
		let choice = terms(30, 1_000);
		assert_ok!(AccountCommitments::set_commitment(origin.clone(), Some(choice), 0, 0));
		assert_ok!(Balances::mint_into(&1, 501));
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			origin.clone(),
			AssetKind::Argon,
			100
		));
		CirculationAtFrameStart::<Test>::put(choice.exit_circulation);

		let blocked = RuntimeCall::System(frame_system::Call::remark { remark: vec![] });
		assert_ok!(TransactionalCall::from(blocked).dispatch(origin.clone()));

		let mut filtered = origin.clone();
		filtered.add_filter(|_| false);
		let payment =
			RuntimeCall::Balances(BalancesCall::transfer_keep_alive { dest: 3, value: 100 });
		assert!(TransactionalCall::from(payment.clone()).dispatch(filtered).is_err());
		assert_eq!(
			WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(1, (AssetKind::Argon, 31)),
			Some(WithdrawableFunds { amount: 100, value_in_microgons: 100 })
		);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			100
		);
		assert_eq!(Balances::balance_on_hold(&HoldReason::WithdrawableFunds.into(), &1), 100);
		assert_ok!(TransactionalCall::from(payment).dispatch(origin));
		assert_eq!(Balances::balance(&3), 100);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			100
		);
	});
}

#[test]
fn fractional_argonot_notices_round_principal_up_at_approval() {
	new_test_ext().execute_with(|| {
		let wallet = RuntimeOrigin::signed(2);
		let choice = terms(30, 1_000);
		PreviousArgonotQuote::set(Some(MICROGONS_PER_ARGON / 2));
		assert_ok!(Ownership::mint_into(&2, 20_000));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(choice),
			0,
			0
		));
		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.transfer_in_value_in_microgons = 10_000;
		});

		// Each notice recovers investment at the approval price, rounded up to a microgon.
		for remaining in [9_999, 9_998] {
			assert_ok!(AccountCommitments::request_withdrawable_funds(
				wallet.clone(),
				AssetKind::Argonot,
				1
			));
			assert_eq!(
				CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
				remaining
			);
		}
		assert_eq!(
			WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(2, (AssetKind::Argonot, 31)),
			Some(WithdrawableFunds { amount: 2, value_in_microgons: 2 })
		);

		CirculationAtFrameStart::<Test>::put(choice.exit_circulation);
		assert_ok!(AccountCommitments::commit_withdrawable_funds(wallet, AssetKind::Argonot, 2));
		assert_eq!(Ownership::balance_on_hold(&HoldReason::WithdrawableFunds.into(), &2), 0);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			10_000
		);
	});
}

#[test]
fn repeated_partial_argonot_payments_consume_their_reserved_principal() {
	new_test_ext().execute_with(|| {
		let wallet = RuntimeOrigin::signed(2);
		PreviousArgonotQuote::set(Some(MICROGONS_PER_ARGON / 2));
		assert_ok!(Ownership::mint_into(&2, 5));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(1, 1_000)),
			0,
			0
		));
		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.transfer_in_value_in_microgons = 2
		});
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			wallet.clone(),
			AssetKind::Argonot,
			4
		));
		CurrentFrame::set(2);
		for _ in 0..2 {
			let call =
				RuntimeCall::Ownership(BalancesCall::transfer_keep_alive { dest: 7, value: 1 });
			assert_ok!(TransactionalCall::from(call).dispatch(wallet.clone()));
		}
		assert_ok!(AccountCommitments::commit_withdrawable_funds(wallet, AssetKind::Argonot, 2));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			0
		);
	});
}

#[test]
fn partial_recommitments_restore_the_original_principal_and_rounding_remainder() {
	new_test_ext().execute_with(|| {
		assert_ok!(Balances::mint_into(&2, 4));
		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.transfer_in_value_in_microgons = 2;
		});
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(1, 1_000)),
			0,
			0
		));
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			RuntimeOrigin::signed(2),
			AssetKind::Argon,
			3
		));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			0
		);
		assert_noop!(
			AccountCommitments::commit_withdrawable_funds(
				RuntimeOrigin::signed(2),
				AssetKind::Argon,
				4
			),
			Error::<Test>::InsufficientNotice
		);

		for restored in [0, 1, 2] {
			assert_ok!(AccountCommitments::commit_withdrawable_funds(
				RuntimeOrigin::signed(2),
				AssetKind::Argon,
				1
			));
			assert_eq!(
				CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
				restored
			);
		}
		assert!(!WithdrawableFundsByAccountAndMaturityFrame::<Test>::contains_key(
			2,
			(AssetKind::Argon, 2)
		));
		assert_eq!(Balances::balance_on_hold(&HoldReason::WithdrawableFunds.into(), &2), 0);
	});
}

#[test]
fn transfer_all_preserves_the_existential_deposit_and_unused_frozen_notices() {
	use frame_support::traits::{LockableCurrency, WithdrawReasons};

	for (tip_hold, frozen, payment, unused_notice) in [(0, 0, 499, 0), (1, 80, 420, 79)] {
		new_test_ext().execute_with(|| {
			assert_ok!(Balances::mint_into(&2, 500));
			if tip_hold > 0 {
				// Gateway tip holds keep a provider while notices cover the remaining funds.
				System::inc_providers(&2);
				assert_ok!(Balances::hold(&TestHoldReason::GatewayTip, &2, tip_hold));
			}
			assert_ok!(AccountCommitments::set_commitment(
				RuntimeOrigin::signed(1),
				Some(terms(1, 1_000)),
				0,
				0
			));
			assert_ok!(AccountCommitments::request_withdrawable_funds(
				RuntimeOrigin::signed(2),
				AssetKind::Argon,
				499,
			));
			CurrentFrame::set(2);
			Balances::set_lock(*b"transfer", &2, frozen, WithdrawReasons::all());

			let call =
				RuntimeCall::Balances(BalancesCall::transfer_all { dest: 7, keep_alive: true });
			assert_ok!(TransactionalCall::from(call).dispatch(RuntimeOrigin::signed(2)));
			assert_eq!(Balances::balance(&7), payment);
			assert_eq!(Balances::balance(&2), 500 - payment - tip_hold - unused_notice);
			assert_eq!(
				Balances::balance_on_hold(&HoldReason::WithdrawableFunds.into(), &2),
				unused_notice
			);
			assert_eq!(
				WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(2, (AssetKind::Argon, 2))
					.map(|funds| funds.amount),
				(unused_notice > 0).then_some(unused_notice)
			);
			assert_eq!(
				WithdrawalNoticeSlotsByAccount::<Test>::get(2),
				u32::from(unused_notice > 0)
			);
			assert_eq!(
				CommitmentsByDefaultAccount::<Test>::get(1).transfer_out_value_in_microgons,
				payment
			);
		});
	}
}

#[test]
fn refunding_loose_funds_cannot_restore_principal_repaid_by_another_wallet() {
	new_test_ext().execute_with(|| {
		let choice = terms(30, 1_000);
		assert_ok!(Balances::mint_into(&1, 61));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(choice),
			0,
			0
		));
		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.transfer_in_value_in_microgons = 60
		});
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			RuntimeOrigin::signed(1),
			AssetKind::Argon,
			60
		));
		CirculationAtFrameStart::<Test>::put(choice.exit_circulation);

		// A second wallet has a loose transfer in flight when the first wallet spends its notice.
		let id = WithdrawalTransferId::Localchain(1);
		CommitmentsByDefaultAccount::<Test>::try_mutate(1, |record| {
			record.reserve_withdrawal_value(60)
		})
		.unwrap();
		PendingWithdrawalsByTransferId::<Test>::insert(
			id,
			PendingWithdrawal::<Test> {
				account: 2,
				asset: AssetKind::Argon,
				value_in_microgons: 60,
				funds_by_maturity_frame: BoundedVec::default(),
				additional_reserved_value_in_microgons: 60,
			},
		);
		let payment =
			RuntimeCall::Balances(BalancesCall::transfer_keep_alive { dest: 7, value: 60 });
		assert_ok!(TransactionalCall::from(payment).dispatch(RuntimeOrigin::signed(1)));
		assert_ok!(AccountCommitments::refund_withdrawal(id));
		let record = CommitmentsByDefaultAccount::<Test>::get(1);
		assert_eq!(record.available_investment_in_microgons(), 0);
		assert_eq!(record.reserved_withdrawable_value_in_microgons, 0);

		assert_eq!(record.transfer_out_value_in_microgons, 60);
	});
}

#[test]
fn legacy_gateway_refund_and_history_import_can_arrive_in_either_order() {
	for import_first in [false, true] {
		new_test_ext().execute_with(|| {
			InvestmentHistoryBackfilledToBlock::<Test>::put(43);
			PreviousArgonotQuote::set(Some(3 * MICROGONS_PER_ARGON));
			let imports: BoundedVec<_, <Test as Config>::MaxInvestmentImports> = vec![
				InvestmentHistoryImport {
					account: 1,
					transfer_in_value_in_microgons: 8 * MICROGONS_PER_ARGON,
					transfer_out_value_in_microgons: 6 * MICROGONS_PER_ARGON,
				},
			]
			.try_into()
			.unwrap();
			if import_first {
				assert_ok!(AccountCommitments::import_investment(
					RuntimeOrigin::root(), 43, imports.clone(), false
				));
			}

			assert_ok!(<AccountCommitments as GatewayTransferObserver<u64, Balance>>::on_transfer_out_refunded(
				H256::repeat_byte(9), &2, AssetKind::Argonot, 2 * MICROGONS_PER_ARGON
			));
			if !import_first {
				assert_ok!(AccountCommitments::import_investment(
					RuntimeOrigin::root(), 43, imports, false
				));
			}

			let record = CommitmentsByDefaultAccount::<Test>::get(1);
			assert_eq!(record.transfer_in_value_in_microgons, 14 * MICROGONS_PER_ARGON);
			assert_eq!(record.transfer_out_value_in_microgons, 6 * MICROGONS_PER_ARGON);
			assert_eq!(record.available_investment_in_microgons(), 8 * MICROGONS_PER_ARGON);
			assert_eq!(record.reserved_withdrawable_value_in_microgons, 0);
			assert_eq!(record.investment_history_backfilled_to_block, Some(0));
		});
	}
}

#[test]
fn a_full_notice_refund_stays_spendable_after_a_failed_hold_and_retry() {
	for asset in [AssetKind::Argon, AssetKind::Argonot] {
		new_test_ext().execute_with(|| {
			let notices = <<Test as Config>::MaxWithdrawalNotices as Get<u32>>::get();
			let total = Balance::from(notices) * 10;
			CurrentFrame::set(FrameId::from(notices));
			assert_ok!(AccountCommitments::set_commitment(
				RuntimeOrigin::signed(1),
				Some(terms(30, 1_000)),
				0,
				0,
			));
			CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
				record.transfer_in_value_in_microgons = total * 2;
				record.reserved_withdrawable_value_in_microgons = total;
			});
			let id = WithdrawalTransferId::Gateway(H256::repeat_byte(8));
			PendingWithdrawalsByTransferId::<Test>::insert(
				id,
				PendingWithdrawal::<Test> {
					account: 2,
					asset,
					value_in_microgons: total,
					funds_by_maturity_frame: (0..notices)
						.map(|frame| {
							(
								FrameId::from(frame),
								WithdrawableFunds { amount: 10, value_in_microgons: 10 },
							)
						})
						.collect::<Vec<_>>()
						.try_into()
						.unwrap(),
					additional_reserved_value_in_microgons: 0,
				},
			);
			WithdrawalNoticeSlotsByAccount::<Test>::insert(2, notices);

			// A failed refund cannot consume the reservation or leave a partial notice behind.
			assert!(AccountCommitments::refund_withdrawal(id).is_err());
			assert!(PendingWithdrawalsByTransferId::<Test>::contains_key(id));
			assert_eq!(
				WithdrawableFundsByAccountAndMaturityFrame::<Test>::iter_prefix(2).count(),
				0
			);
			assert_eq!(WithdrawalNoticeSlotsByAccount::<Test>::get(2), notices);

			let call = match asset {
				AssetKind::Argon => {
					assert_ok!(Balances::mint_into(&2, total + 1));
					RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
						dest: 7,
						value: total,
					})
				},
				AssetKind::Argonot => {
					assert_ok!(Ownership::mint_into(&2, total + 1));
					RuntimeCall::Ownership(BalancesCall::transfer_keep_alive {
						dest: 7,
						value: total,
					})
				},
			};
			assert_ok!(AccountCommitments::refund_withdrawal(id));
			assert_ok!(AccountCommitments::refund_withdrawal(id));
			assert_eq!(WithdrawalNoticeSlotsByAccount::<Test>::get(2), 1);
			assert_eq!(
				WithdrawableFundsByAccountAndMaturityFrame::<Test>::iter_prefix(2).count(),
				1
			);
			assert_eq!(
				CommitmentsByDefaultAccount::<Test>::get(1)
					.reserved_withdrawable_value_in_microgons,
				total,
			);

			assert_ok!(TransactionalCall::from(call).dispatch(RuntimeOrigin::signed(2)));
			assert_eq!(WithdrawalNoticeSlotsByAccount::<Test>::get(2), 0);
			let record = CommitmentsByDefaultAccount::<Test>::get(1);
			assert_eq!(record.reserved_withdrawable_value_in_microgons, 0);
			assert_eq!(record.transfer_out_value_in_microgons, total);
		});
	}
}

#[test]
fn gateway_requests_from_before_the_fee_exemption_keep_their_full_notice_reservation() {
	for asset in [AssetKind::Argon, AssetKind::Argonot] {
		for finalized in [false, true] {
			new_test_ext().execute_with(|| {
				assert_ok!(Balances::mint_into(&2, 20_301));
				assert_ok!(Ownership::mint_into(&2, 20_301));
				let id = WithdrawalTransferId::Gateway(H256::repeat_byte(7));
				// The previous producer consumed notices for 20,000 principal plus a 300 fee.
				// Encode its stored fields independently of the current PendingWithdrawal type.
				let snapshot = (
					2u64,
					asset,
					20_300u128,
					vec![(1u64, WithdrawableFunds { amount: 20_300, value_in_microgons: 20_300 })],
					0u128,
				)
					.encode();
				frame_support::storage::unhashed::put_raw(
					&PendingWithdrawalsByTransferId::<Test>::hashed_key_for(id),
					&snapshot,
				);
				WithdrawalNoticeSlotsByAccount::<Test>::insert(2, 1);
				CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
					record.transfer_in_value_in_microgons = 30_000;
					record.reserved_withdrawable_value_in_microgons = 20_300;
				});
				PreviousArgonotQuote::set(None);

				if finalized {
					AccountCommitments::finalize_withdrawal(id);
					let record = CommitmentsByDefaultAccount::<Test>::get(1);
					assert_eq!(record.transfer_out_value_in_microgons, 20_300);
					assert_eq!(record.reserved_withdrawable_value_in_microgons, 0);
					assert_eq!(WithdrawalNoticeSlotsByAccount::<Test>::get(2), 0);
				} else {
					assert_ok!(AccountCommitments::refund_withdrawal(id));
					assert_eq!(
						WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(2, (asset, 1))
							.unwrap()
							.amount,
						20_300
					);
					let reason = HoldReason::WithdrawableFunds.into();
					match asset {
						AssetKind::Argon =>
							assert_eq!(Balances::balance_on_hold(&reason, &2), 20_300),
						AssetKind::Argonot =>
							assert_eq!(Ownership::balance_on_hold(&reason, &2), 20_300),
					}
					let record = CommitmentsByDefaultAccount::<Test>::get(1);
					assert_eq!(record.transfer_in_value_in_microgons, 30_000);
					assert_eq!(record.transfer_out_value_in_microgons, 0);
					assert_eq!(record.reserved_withdrawable_value_in_microgons, 20_300);
					assert_eq!(WithdrawalNoticeSlotsByAccount::<Test>::get(2), 1);
				}
				assert!(!PendingWithdrawalsByTransferId::<Test>::contains_key(id));
			});
		}
	}
}

#[test]
fn a_gateway_refund_restores_notices_and_investment_once_after_linking() {
	new_test_ext().execute_with(|| {
		assert_ok!(Balances::mint_into(&2, 500));
		let id = WithdrawalTransferId::Gateway(H256::repeat_byte(7));
		WithdrawableFundsByAccountAndMaturityFrame::<Test>::insert(
			2,
			(AssetKind::Argon, 60),
			WithdrawableFunds { amount: 10, value_in_microgons: 10 },
		);
		assert_ok!(Balances::hold(&HoldReason::WithdrawableFunds.into(), &2, 10));
		WithdrawalNoticeSlotsByAccount::<Test>::insert(2, 3);
		PendingWithdrawalsByTransferId::<Test>::insert(
			id,
			PendingWithdrawal::<Test> {
				account: 2,
				asset: AssetKind::Argon,
				value_in_microgons: 150,
				funds_by_maturity_frame: BoundedVec::try_from(vec![
					(30, WithdrawableFunds { amount: 40, value_in_microgons: 40 }),
					(60, WithdrawableFunds { amount: 60, value_in_microgons: 60 }),
				])
				.unwrap(),
				additional_reserved_value_in_microgons: 50,
			},
		);
		CommitmentsByDefaultAccount::<Test>::mutate(1, |record| {
			record.transfer_in_value_in_microgons = 185;
			record.reserved_withdrawable_value_in_microgons = 160;
		});
		CurrentArgonotQuote::set(None);
		PreviousArgonotQuote::set(None);
		CurrentFrame::set(60);
		assert_ok!(AccountCommitments::refund_withdrawal(id));
		assert_eq!(
			WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(2, (AssetKind::Argon, 30)),
			None
		);
		assert_eq!(
			WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(2, (AssetKind::Argon, 60)),
			Some(WithdrawableFunds { amount: 110, value_in_microgons: 110 })
		);
		let reason = HoldReason::WithdrawableFunds.into();
		assert_eq!(Balances::balance_on_hold(&reason, &2), 110);
		assert_eq!(WithdrawalNoticeSlotsByAccount::<Test>::get(2), 1);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			75
		);
		assert!(!PendingWithdrawalsByTransferId::<Test>::contains_key(id));
		assert_ok!(AccountCommitments::refund_withdrawal(id));
		assert_eq!(Balances::balance_on_hold(&reason, &2), 110);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			75
		);
		assert_ok!(AccountCommitments::commit_withdrawable_funds(
			RuntimeOrigin::signed(2),
			AssetKind::Argon,
			70
		));
		assert_eq!(
			WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(2, (AssetKind::Argon, 60)),
			Some(WithdrawableFunds { amount: 40, value_in_microgons: 40 })
		);
		assert_eq!(
			WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(2, (AssetKind::Argon, 30)),
			None
		);
		System::assert_last_event(
			Event::<Test>::WithdrawableFundsCommitted {
				account: 2,
				asset: AssetKind::Argon,
				amount: 70,
				investment_in_microgons: 70,
			}
			.into(),
		);
		assert_eq!(WithdrawalNoticeSlotsByAccount::<Test>::get(2), 1);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			145
		);
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(1).transfer_in_value_in_microgons, 185);
		assert_eq!(CommitmentsByDefaultAccount::<Test>::get(1).transfer_out_value_in_microgons, 0);
	});
}

#[test]
fn group_boundary_transfers_value_investment_once_and_preserve_exempt_rewards() {
	new_test_ext().execute_with(|| {
		let argon = MICROGONS_PER_ARGON;
		CurrentArgonotQuote::set(Some(7 * argon));
		PreviousArgonotQuote::set(Some(2 * argon));
		assert_ok!(<AccountCommitments as GatewayTransferObserver<u64, Balance>>::on_transfer_in(
			&2,
			AssetKind::Argon,
			100 * argon
		));
		assert_ok!(<AccountCommitments as GatewayTransferObserver<u64, Balance>>::on_transfer_in(
			&2,
			AssetKind::Argonot,
			5 * argon
		));
		assert_ok!(Ownership::mint_into(&2, 5 * argon));
		assert_ok!(Balances::mint_into(&2, 100 * argon));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			110 * argon
		);

		CurrentArgonotQuote::set(Some(11 * argon));
		PreviousArgonotQuote::set(Some(3 * argon));
		let payment =
			RuntimeCall::Ownership(BalancesCall::transfer_keep_alive { dest: 3, value: 2 * argon });
		assert_ok!(TransactionalCall::from(payment).dispatch(RuntimeOrigin::signed(2)));
		assert_eq!(Ownership::balance(&3), 2 * argon);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			104 * argon
		);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(3).available_investment_in_microgons(),
			6 * argon
		);

		// An internal move needs no quote and cannot create a second investment.
		PreviousArgonotQuote::set(None);
		let internal =
			RuntimeCall::Ownership(BalancesCall::transfer_keep_alive { dest: 1, value: argon });
		assert_ok!(TransactionalCall::from(internal).dispatch(RuntimeOrigin::signed(2)));
		let unavailable =
			RuntimeCall::Ownership(BalancesCall::transfer_keep_alive { dest: 3, value: argon });
		assert_noop!(
			TransactionalCall::from(unavailable).dispatch(RuntimeOrigin::signed(2)),
			Error::<Test>::MissingArgonotPrice
		);
		assert_eq!(Ownership::balance(&2), 2 * argon);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			104 * argon
		);

		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(1, 1_000)),
			0,
			0
		));
		assert_ok!(AccountCommitments::on_referral_reward_paid(&2, 21 * argon));
		let exempt =
			RuntimeCall::Balances(BalancesCall::transfer_keep_alive { dest: 3, value: 20 * argon });
		assert_ok!(TransactionalCall::from(exempt).dispatch(RuntimeOrigin::signed(2)));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			84 * argon
		);
		assert_eq!(Balances::balance_on_hold(&HoldReason::WithdrawableFunds.into(), &2), argon);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(3).available_investment_in_microgons(),
			26 * argon
		);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).transfer_in_value_in_microgons,
			110 * argon
		);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).transfer_out_value_in_microgons,
			26 * argon
		);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(3).transfer_in_value_in_microgons,
			26 * argon
		);

		// A failure after currency dispatch must restore the sender and recipient together.
		CommitmentsByDefaultAccount::<Test>::mutate(3, |record| {
			record.transfer_in_value_in_microgons = Balance::MAX
		});
		let payment =
			RuntimeCall::Balances(BalancesCall::transfer_keep_alive { dest: 3, value: argon });
		assert_noop!(
			TransactionalCall::from(payment).dispatch(RuntimeOrigin::signed(2)),
			ArithmeticError::Overflow
		);
		assert_eq!(Balances::balance(&2), 79 * argon);
		assert_eq!(Balances::balance(&3), 20 * argon);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			84 * argon
		);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).transfer_out_value_in_microgons,
			26 * argon
		);
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(3).transfer_in_value_in_microgons,
			Balance::MAX
		);
	});
}

#[test]
fn negative_history_offsets_interim_and_later_investment() {
	new_test_ext().execute_with(|| {
		InvestmentHistoryBackfilledToBlock::<Test>::put(43);
		assert_ok!(Balances::mint_into(&1, 30_001));
		assert_ok!(AccountCommitments::record_investment(&1, 5_000));
		let imports = vec![InvestmentHistoryImport {
			account: 1,
			transfer_in_value_in_microgons: 5_000,
			transfer_out_value_in_microgons: 26_000,
		}]
		.try_into()
		.unwrap();
		assert_ok!(AccountCommitments::import_investment(
			RuntimeOrigin::root(),
			43,
			imports,
			false
		));
		let record = CommitmentsByDefaultAccount::<Test>::get(1);
		assert_eq!(record.transfer_in_value_in_microgons, 10_000);
		assert_eq!(record.transfer_out_value_in_microgons, 26_000);
		assert_eq!(record.reserved_withdrawable_value_in_microgons, 0);
		assert_eq!(record.available_investment_in_microgons(), 0);
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(1, 1_000)),
			1_000,
			0
		));
		assert_ok!(AccountCommitments::commit_withdrawable_funds(
			RuntimeOrigin::signed(1),
			AssetKind::Argon,
			1_000
		));
		assert_ok!(AccountCommitments::record_investment(&1, 15_000));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			0
		);
		assert_ok!(AccountCommitments::record_investment(&1, 2_000));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			1_000
		);

		// Ordinary external payments also keep their excess instead of stopping at zero.
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			RuntimeOrigin::signed(1),
			AssetKind::Argon,
			2_000
		));
		CurrentFrame::set(2);
		let payment =
			RuntimeCall::Balances(BalancesCall::transfer_keep_alive { dest: 7, value: 2_000 });
		assert_ok!(TransactionalCall::from(payment).dispatch(RuntimeOrigin::signed(1)));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).transfer_out_value_in_microgons,
			28_000
		);
		assert_ok!(AccountCommitments::record_investment(&1, 500));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			0
		);
		assert_ok!(AccountCommitments::record_investment(&1, 600));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			100
		);
	});
}

#[test]
fn linking_offsets_one_wallets_deficit_against_anothers_funded_reservations() {
	new_test_ext().execute_with(|| {
		assert_ok!(Balances::mint_into(&1, 21));
		assert_ok!(AccountCommitments::record_investment(&1, 5));
		let payment =
			RuntimeCall::Balances(BalancesCall::transfer_keep_alive { dest: 7, value: 20 });
		assert_ok!(TransactionalCall::from(payment).dispatch(RuntimeOrigin::signed(1)));
		assert_ok!(Balances::mint_into(&3, 31));
		assert_ok!(AccountCommitments::record_investment(&3, 30));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(3),
			Some(terms(1, 1_000)),
			10,
			0
		));
		CirculationAtFrameStart::<Test>::put(ProgramExitCirculation::get());
		assert_ok!(AccountCommitments::on_operational_registration(&1, &[1, 3, 3]));
		let record = CommitmentsByDefaultAccount::<Test>::get(1);
		assert_eq!(record.transfer_in_value_in_microgons, 35);
		assert_eq!(record.transfer_out_value_in_microgons, 20);
		assert_eq!(record.reserved_withdrawable_value_in_microgons, 10);
		assert_eq!(record.available_investment_in_microgons(), 5);
		assert!(!CommitmentsByDefaultAccount::<Test>::contains_key(3));
	});
}

#[test]
fn a_historical_deficit_can_use_the_full_unsigned_balance_range() {
	new_test_ext().execute_with(|| {
		InvestmentHistoryBackfilledToBlock::<Test>::put(43);
		let imports = vec![InvestmentHistoryImport {
			account: 1,
			transfer_in_value_in_microgons: 0,
			transfer_out_value_in_microgons: Balance::MAX - 1,
		}]
		.try_into()
		.unwrap();
		assert_ok!(AccountCommitments::import_investment(
			RuntimeOrigin::root(),
			43,
			imports,
			false
		));
		assert_ok!(AccountCommitments::record_investment(&1, Balance::MAX - 2));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			0
		);
		assert_ok!(AccountCommitments::record_investment(&1, 2));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			1
		);
	});
}

#[test]
fn burning_matured_tokens_does_not_turn_an_internal_burn_into_an_external_outflow() {
	new_test_ext().execute_with(|| {
		assert_ok!(Ownership::mint_into(&2, 21));
		assert_ok!(AccountCommitments::record_investment(&1, 100));
		assert_ok!(AccountCommitments::set_commitment(
			RuntimeOrigin::signed(1),
			Some(terms(1, 1_000)),
			0,
			0
		));
		PreviousArgonotQuote::set(Some(2 * MICROGONS_PER_ARGON));
		assert_ok!(AccountCommitments::request_withdrawable_funds(
			RuntimeOrigin::signed(2),
			AssetKind::Argonot,
			20
		));
		assert_eq!(
			CommitmentsByDefaultAccount::<Test>::get(1).available_investment_in_microgons(),
			60
		);
		CurrentFrame::set(2);
		PreviousArgonotQuote::set(None);
		let burn = RuntimeCall::Ownership(BalancesCall::burn { value: 20, keep_alive: true });
		assert_ok!(TransactionalCall::from(burn).dispatch(RuntimeOrigin::signed(2)));
		let record = CommitmentsByDefaultAccount::<Test>::get(1);
		assert_eq!(record.transfer_in_value_in_microgons, 100);
		assert_eq!(record.transfer_out_value_in_microgons, 0);
		assert_eq!(record.reserved_withdrawable_value_in_microgons, 0);
		assert_eq!(record.available_investment_in_microgons(), 100);
		assert_eq!(Ownership::balance(&2), 1);
	});
}

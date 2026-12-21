use super::*;
use frame_system::RawOrigin;
use polkadot_sdk::frame_benchmarking::v2::*;

#[benchmarks(
	where
		T::Argon: BenchmarkTransferCall<T>,
		T::Argonot: BenchmarkTransferCall<T>,
)]
mod benchmarks {
	use super::*;

	#[benchmark]
	fn activate() {
		ProgramState::<T>::kill();
		let owner: T::AccountId = account("funding", 0, 0);
		T::Argon::mint_into(&owner, T::Argon::minimum_balance().max(1)).unwrap();

		#[extrinsic_call]
		_(RawOrigin::Root);

		assert_eq!(ProgramState::<T>::get(), ProgramStatus::Active);
	}

	#[benchmark]
	fn import_investment(a: Linear<1, 100>) {
		let history_from_block = BlockNumberFor::<T>::one();
		InvestmentHistoryBackfilledToBlock::<T>::put(history_from_block);
		let imports: BoundedVec<_, T::MaxInvestmentImports> = (0..a)
			.map(|i| {
				let account: T::AccountId = account("investment", i, 0);
				CommitmentsByDefaultAccount::<T>::insert(
					&account,
					AccountCommitment { transfer_in_value_in_microgons: 10, ..Default::default() },
				);
				InvestmentHistoryImport {
					account,
					transfer_in_value_in_microgons: 2_000,
					transfer_out_value_in_microgons: 500,
				}
			})
			.collect::<Vec<_>>()
			.try_into()
			.unwrap();

		#[extrinsic_call]
		_(RawOrigin::Root, history_from_block, imports, true);

		let owner: T::AccountId = account("investment", a - 1, 0);
		let imported = CommitmentsByDefaultAccount::<T>::get(owner);
		assert_eq!(imported.available_investment_in_microgons(), 1_510);
		assert_eq!(imported.investment_history_backfilled_to_block, Some(Zero::zero()));
		assert_eq!(InvestmentHistoryBackfilledToBlock::<T>::get(), Some(Zero::zero()));
	}

	#[benchmark]
	fn set_commitment() {
		InvestmentHistoryBackfilledToBlock::<T>::put(BlockNumberFor::<T>::zero());
		ProgramState::<T>::put(ProgramStatus::Active);
		let owner: T::AccountId = account("default", 0, 0);

		let terms = CommitmentTerms { notice_frames: T::MaxNoticeFrames::get() };

		T::Argon::mint_into(&owner, T::Argon::minimum_balance().max(1)).unwrap();

		#[extrinsic_call]
		_(RawOrigin::Signed(owner.clone()), Some(terms));

		assert_eq!(WithdrawalNoticeSlotsByAccount::<T>::get(&owner), 0);
		assert_eq!(Pallet::<T>::active_commitment(&owner), Some(terms));
	}

	#[benchmark]
	fn on_referral_reward_paid() {
		InvestmentHistoryBackfilledToBlock::<T>::put(BlockNumberFor::<T>::zero());
		ProgramState::<T>::put(ProgramStatus::Active);
		let claimant: T::AccountId = account("claimant", 0, 0);
		let amount = T::Argon::minimum_balance().max(1);
		T::Argon::mint_into(&claimant, amount * 2).unwrap();
		let terms = CommitmentTerms { notice_frames: T::MaxNoticeFrames::get() };
		Pallet::<T>::set_commitment(RawOrigin::Signed(claimant.clone()).into(), Some(terms))
			.unwrap();

		#[block]
		{
			Pallet::<T>::on_referral_reward_paid(&claimant, amount).unwrap();
		}

		assert_eq!(
			T::Argon::balance_on_hold(&HoldReason::WithdrawableFunds.into(), &claimant),
			amount
		);
	}

	#[benchmark]
	fn on_frame_start() {
		ProgramState::<T>::put(ProgramStatus::Active);
		let funding: T::AccountId = account("program-exit", 0, 0);
		let increase = T::ProgramExitCirculation::get().saturating_sub(T::Argon::total_issuance());
		T::Argon::mint_into(&funding, increase).unwrap();
		#[block]
		{
			Pallet::<T>::on_frame_start(1);
		}
		assert_eq!(ProgramState::<T>::get(), ProgramStatus::Ended);
	}

	#[benchmark]
	fn merge_account_records(a: Linear<1, { T::AccountSecurity::max_linked_accounts() }>) {
		InvestmentHistoryBackfilledToBlock::<T>::put(BlockNumberFor::<T>::zero());
		ProgramState::<T>::put(ProgramStatus::Active);
		let owner: T::AccountId = account("merge-default", 0, 0);
		let commitment = Commitment {
			initial: CommitmentTerms { notice_frames: T::MaxNoticeFrames::get() },
			changed_at_frame: T::CurrentFrame::get(),
			change: Change::Rolling,
		};
		CommitmentsByDefaultAccount::<T>::insert(
			&owner,
			AccountCommitment { commitment: Some(commitment), ..Default::default() },
		);
		let members: Vec<T::AccountId> = (0..a).map(|i| account("merge-member", i, 0)).collect();
		for member in &members {
			CommitmentsByDefaultAccount::<T>::insert(
				member,
				AccountCommitment {
					commitment: Some(commitment),
					transfer_in_value_in_microgons: 2_000,
					transfer_out_value_in_microgons: 500,
					reserved_withdrawable_value_in_microgons: 100,
					forfeited_earnings_in_microgons: 10,
					investment_history_backfilled_to_block: Some(Zero::zero()),
				},
			);
		}

		#[block]
		{
			Pallet::<T>::merge_account_records(&owner, &members, false).unwrap();
		}

		let merged = CommitmentsByDefaultAccount::<T>::get(owner);
		assert_eq!(merged.available_investment_in_microgons(), 1_400 * Balance::from(a));
		assert_eq!(merged.forfeited_earnings_in_microgons, 10 * Balance::from(a));
		assert!(members
			.iter()
			.all(|member| !CommitmentsByDefaultAccount::<T>::contains_key(member)));
	}

	#[benchmark]
	fn check_registration() {
		InvestmentHistoryBackfilledToBlock::<T>::put(BlockNumberFor::<T>::zero());
		let members: Vec<T::AccountId> = (0..3).map(|i| account("member", i, 0)).collect();
		ProgramState::<T>::put(ProgramStatus::Active);
		let commitment = Commitment {
			initial: CommitmentTerms { notice_frames: T::MaxNoticeFrames::get() },
			changed_at_frame: T::CurrentFrame::get(),
			change: Change::Rolling,
		};
		for member in &members[1..] {
			CommitmentsByDefaultAccount::<T>::insert(
				member,
				AccountCommitment {
					commitment: Some(commitment),
					transfer_in_value_in_microgons: 1,
					..Default::default()
				},
			);
		}

		#[block]
		{
			Pallet::<T>::on_operational_registration(&members[0], &members).unwrap();
		}
		assert!(!CommitmentsByDefaultAccount::<T>::contains_key(&members[1]));
		assert_eq!(
			CommitmentsByDefaultAccount::<T>::get(&members[0]).available_investment_in_microgons(),
			2
		);
	}

	#[benchmark]
	fn record_investment() {
		let owner: T::AccountId = account("investment", 0, 0);
		CommitmentsByDefaultAccount::<T>::insert(
			&owner,
			AccountCommitment {
				transfer_in_value_in_microgons: 2_000,
				reserved_withdrawable_value_in_microgons: 1_000,
				..Default::default()
			},
		);

		#[block]
		{
			Pallet::<T>::record_investment(&owner, 2_000).unwrap();
		}

		let record = CommitmentsByDefaultAccount::<T>::get(owner);
		assert_eq!(record.available_investment_in_microgons(), 3_000);
		assert_eq!(record.reserved_withdrawable_value_in_microgons, 1_000);
		assert_eq!(record.transfer_in_value_in_microgons, 4_000);
	}

	#[benchmark]
	fn active_commitment() {
		let owner = committed_account::<T>();

		#[block]
		{
			core::hint::black_box(Pallet::<T>::active_commitment(&owner));
		}

		assert!(Pallet::<T>::active_commitment(&owner).is_some());
	}

	#[benchmark]
	fn reward_share() {
		let owner = committed_account::<T>();

		#[block]
		{
			core::hint::black_box(Pallet::<T>::reward_share(&owner));
		}

		assert_eq!(ProgramState::<T>::get(), ProgramStatus::Active);
	}

	#[benchmark]
	fn is_fully_committed(w: Linear<1, { T::AccountSecurity::max_linked_accounts() }>) {
		pallet_prelude::benchmarking::set_benchmark_account_security_wallet_count(w);
		let owner = committed_account::<T>();
		CommitmentsByDefaultAccount::<T>::mutate(&owner, |record| {
			record.commitment.as_mut().unwrap().change = Change::Rolling;
		});
		for wallet in T::AccountSecurity::linked_accounts(&owner) {
			WithdrawalNoticeSlotsByAccount::<T>::insert(wallet, 0);
		}

		#[block]
		{
			assert!(Pallet::<T>::is_fully_committed(&owner).0);
		}
	}

	#[benchmark]
	fn request_withdrawable_funds() {
		InvestmentHistoryBackfilledToBlock::<T>::put(BlockNumberFor::<T>::zero());
		ProgramState::<T>::put(ProgramStatus::Active);
		let owner: T::AccountId = account("notice", 0, 0);
		let amount = T::Argonot::minimum_balance().max(MICROGONS_PER_ARGON);
		T::Argon::mint_into(&owner, T::Argon::minimum_balance().max(1) * 2).unwrap();
		T::Argonot::mint_into(&owner, amount * 2).unwrap();
		Pallet::<T>::set_commitment(
			RawOrigin::Signed(owner.clone()).into(),
			Some(CommitmentTerms { notice_frames: T::MaxNoticeFrames::get() }),
		)
		.unwrap();
		CommitmentsByDefaultAccount::<T>::mutate(&owner, |r| {
			r.transfer_in_value_in_microgons = amount * 10
		});

		#[extrinsic_call]
		_(RawOrigin::Signed(owner.clone()), AssetKind::Argonot, amount);

		assert_eq!(
			T::Argonot::balance_on_hold(&HoldReason::WithdrawableFunds.into(), &owner),
			amount
		);
		assert_eq!(WithdrawalNoticeSlotsByAccount::<T>::get(owner), 1);
	}

	#[benchmark]
	fn approve_principal_exit() {
		let owner: T::AccountId = account("principal", 0, 0);
		let amount = T::Argonot::minimum_balance().max(MICROGONS_PER_ARGON);
		let wallets = T::AccountSecurity::linked_accounts(&owner);
		let argons_per_wallet = T::Argon::minimum_balance().max(MICROGONS_PER_ARGON) * 100;
		for wallet in &wallets {
			T::Argon::mint_into(wallet, argons_per_wallet).unwrap();
			T::Argonot::mint_into(wallet, amount * 100).unwrap();
		}
		InvestmentHistoryBackfilledToBlock::<T>::put(BlockNumberFor::<T>::zero());
		ProgramState::<T>::put(ProgramStatus::Active);
		Pallet::<T>::set_commitment(
			RawOrigin::Signed(owner.clone()).into(),
			Some(CommitmentTerms { notice_frames: T::MaxNoticeFrames::get() }),
		)
		.unwrap();
		let wallet_count = wallets.len() as Balance;
		let value = argons_per_wallet * wallet_count +
			Pallet::<T>::investment_value(
				AssetKind::Argonot,
				amount * 100 * wallet_count,
				Rounding::Down,
			)
			.unwrap();
		let investment = value / 2;
		CommitmentsByDefaultAccount::<T>::mutate(&owner, |r| {
			r.transfer_in_value_in_microgons = investment
		});
		let released =
			Pallet::<T>::investment_value(AssetKind::Argonot, amount, Rounding::Up).unwrap();
		let burn_argons = multiply_by_rational_with_rounding(
			released,
			value - investment,
			investment,
			Rounding::Up,
		)
		.unwrap();

		#[extrinsic_call]
		_(RawOrigin::Signed(owner.clone()), AssetKind::Argonot, amount, burn_argons, amount);

		assert_eq!(
			T::Argonot::balance_on_hold(&HoldReason::WithdrawableFunds.into(), &owner),
			amount
		);
		let record = CommitmentsByDefaultAccount::<T>::get(owner);
		assert_eq!(record.available_investment_in_microgons(), investment - released);
		assert!(record.forfeited_earnings_in_microgons > burn_argons);
	}

	#[benchmark]
	fn commit_withdrawable_funds(n: Linear<1, { T::MaxWithdrawalNotices::get() }>) {
		let owner: T::AccountId = account("recommit", 0, 0);
		let pending = queued_notices::<T>(&owner, n);
		let before =
			CommitmentsByDefaultAccount::<T>::get(&owner).available_investment_in_microgons();

		#[extrinsic_call]
		_(
			RawOrigin::Signed(owner.clone()),
			pending.asset,
			pending.funds_by_maturity_frame.iter().map(|(_, f)| f.amount).sum::<Balance>(),
		);

		assert_eq!(WithdrawalNoticeSlotsByAccount::<T>::get(&owner), 0);
		assert_eq!(WithdrawableFundsByAccountAndMaturityFrame::<T>::iter_prefix(&owner).count(), 0);
		assert_eq!(
			CommitmentsByDefaultAccount::<T>::get(owner).available_investment_in_microgons(),
			before + pending.value_in_microgons
		);
	}

	#[benchmark]
	fn prepare_withdrawal(n: Linear<1, { T::MaxWithdrawalNotices::get() }>) {
		let owner: T::AccountId = account("sender", 0, 0);
		let destination: T::AccountId = account("recipient", 0, 0);
		let pending = queued_notices::<T>(&owner, n);
		// After permanent program termination, stored terms impose no notice restriction.
		ProgramState::<T>::put(ProgramStatus::Ended);
		CommitmentsByDefaultAccount::<T>::mutate(&owner, |record| {
			record.commitment = Some(Commitment {
				initial: CommitmentTerms { notice_frames: T::MaxNoticeFrames::get() },
				changed_at_frame: T::CurrentFrame::get(),
				change: Change::Rolling,
			});
		});
		let notice_amount: Balance =
			pending.funds_by_maturity_frame.iter().map(|(_, f)| f.amount).sum();
		let amount = notice_amount + T::Argonot::minimum_balance().max(MICROGONS_PER_ARGON);
		let call = T::Argonot::transfer_call(destination.clone(), amount);

		// After terms end, all notice maturities are eligible. Include the unreserved payment
		// and successful-dispatch accounting; the currency transfer has its own weight.
		#[block]
		{
			let prepared = Pallet::<T>::prepare_withdrawal(&owner, &call).unwrap().unwrap();
			Pallet::<T>::finish_withdrawal(prepared).unwrap();
		}

		assert_eq!(WithdrawalNoticeSlotsByAccount::<T>::get(&owner), 0);
		assert_eq!(WithdrawableFundsByAccountAndMaturityFrame::<T>::iter_prefix(&owner).count(), 0);
		assert!(
			CommitmentsByDefaultAccount::<T>::get(destination).available_investment_in_microgons() >
				0
		);
	}

	#[benchmark]
	fn on_transfer_out_requested() {
		let owner: T::AccountId = account("request", 0, 0);
		let pending = in_flight_notices::<T>(&owner, T::MaxWithdrawalNotices::get());
		TempWithdrawalInProgress::<T>::put(&pending);
		let id = H256::repeat_byte(1);

		#[block]
		{
			<Pallet<T> as GatewayTransferObserver<T::AccountId, Balance>>::on_transfer_out_requested(id);
		}

		assert!(!TempWithdrawalInProgress::<T>::exists());
		assert_eq!(
			PendingWithdrawalsByTransferId::<T>::get(WithdrawalTransferId::Gateway(id)).unwrap(),
			pending
		);
	}

	#[benchmark]
	fn on_transfer_out_refunded(n: Linear<1, { T::MaxWithdrawalNotices::get() }>) {
		let owner: T::AccountId = account("refund", 0, 0);
		assert!(n <= T::MaxWithdrawalNotices::get());
		let pending = in_flight_notices::<T>(&owner, n);
		let id = WithdrawalTransferId::Gateway(H256::repeat_byte(1));
		PendingWithdrawalsByTransferId::<T>::insert(id, &pending);

		// Every consumed notice contributes its original value; only one matured bucket is
		// restored.
		#[block]
		{
			Pallet::<T>::refund_withdrawal(id).unwrap();
		}

		assert!(!PendingWithdrawalsByTransferId::<T>::contains_key(id));
		assert_eq!(WithdrawalNoticeSlotsByAccount::<T>::get(&owner), u32::from(n > 0));
		assert_eq!(
			WithdrawableFundsByAccountAndMaturityFrame::<T>::iter_prefix(owner).count(),
			usize::from(n > 0)
		);
	}

	#[benchmark]
	fn on_transfer_out_finalized(n: Linear<1, { T::MaxWithdrawalNotices::get() }>) {
		assert!(n <= T::MaxWithdrawalNotices::get());
		let owner: T::AccountId = account("finalize", 0, 0);
		let pending = in_flight_notices::<T>(&owner, n);
		let id = WithdrawalTransferId::Gateway(H256::repeat_byte(1));
		PendingWithdrawalsByTransferId::<T>::insert(id, &pending);

		#[block]
		{
			Pallet::<T>::finalize_withdrawal(id);
		}

		assert!(!PendingWithdrawalsByTransferId::<T>::contains_key(id));
		assert_eq!(WithdrawalNoticeSlotsByAccount::<T>::get(owner), 0);
	}

	fn committed_account<T: Config>() -> T::AccountId {
		ProgramState::<T>::put(ProgramStatus::Active);
		let owner: T::AccountId = account("commitment", 0, 0);

		CommitmentsByDefaultAccount::<T>::insert(
			&owner,
			AccountCommitment {
				commitment: Some(Commitment {
					initial: CommitmentTerms { notice_frames: T::MaxNoticeFrames::get() },
					changed_at_frame: T::CurrentFrame::get().saturating_sub(1),
					change: Change::Shorten { notice_frames: 1 },
				}),
				..Default::default()
			},
		);

		owner
	}

	fn queued_notices<T: Config>(owner: &T::AccountId, count: u32) -> PendingWithdrawal<T> {
		let amount = T::Argonot::minimum_balance().max(MICROGONS_PER_ARGON);
		let value =
			Pallet::<T>::investment_value(AssetKind::Argonot, amount, Rounding::Up).unwrap();
		T::Argon::mint_into(owner, T::Argon::minimum_balance().max(1) * 2).unwrap();
		T::Argonot::mint_into(owner, amount * (Balance::from(count) + 3)).unwrap();
		let funds: BoundedVec<_, T::MaxWithdrawalNotices> = (0..count)
			.map(|frame| {
				(FrameId::from(frame), WithdrawableFunds { amount, value_in_microgons: value })
			})
			.collect::<Vec<_>>()
			.try_into()
			.unwrap();
		for (frame, funds) in &funds {
			WithdrawableFundsByAccountAndMaturityFrame::<T>::insert(
				owner,
				(AssetKind::Argonot, *frame),
				funds,
			);
		}
		T::Argonot::hold(
			&HoldReason::WithdrawableFunds.into(),
			owner,
			amount * Balance::from(count),
		)
		.unwrap();
		WithdrawalNoticeSlotsByAccount::<T>::insert(owner, count);
		InvestmentHistoryBackfilledToBlock::<T>::put(BlockNumberFor::<T>::zero());
		ProgramState::<T>::put(ProgramStatus::Active);
		let total_value = value * Balance::from(count);
		CommitmentsByDefaultAccount::<T>::insert(
			owner,
			AccountCommitment {
				transfer_in_value_in_microgons: total_value * 3,
				reserved_withdrawable_value_in_microgons: total_value,
				..Default::default()
			},
		);
		PendingWithdrawal {
			account: owner.clone(),
			asset: AssetKind::Argonot,
			value_in_microgons: total_value,
			funds_by_maturity_frame: funds,
			additional_reserved_value_in_microgons: 0,
		}
	}

	fn in_flight_notices<T: Config>(owner: &T::AccountId, count: u32) -> PendingWithdrawal<T> {
		let mut pending = queued_notices::<T>(owner, count);
		let amount: Balance = pending.funds_by_maturity_frame.iter().map(|(_, f)| f.amount).sum();
		T::Argonot::release(&HoldReason::WithdrawableFunds.into(), owner, amount, Precision::Exact)
			.unwrap();
		WithdrawableFundsByAccountAndMaturityFrame::<T>::drain_prefix(owner).for_each(drop);
		pending.additional_reserved_value_in_microgons = 1;
		CommitmentsByDefaultAccount::<T>::mutate(owner, |r| r.reserve_withdrawal_value(1).unwrap());
		pending
	}

	#[cfg(test)]
	impl_benchmark_test_suite!(Pallet, crate::mock::new_test_ext(), crate::mock::Test);
}

/// Construct a transfer for the configured currency, whose balances instance varies by runtime.
trait BenchmarkTransferCall<T: Config> {
	fn transfer_call(destination: T::AccountId, amount: Balance) -> T::RuntimeCall;
}

impl<T, I: 'static> BenchmarkTransferCall<T> for BalancesPallet<T, I>
where
	T: Config + BalancesConfig<I, Balance = Balance>,
	T::RuntimeCall: From<BalancesCall<T, I>>,
{
	fn transfer_call(destination: T::AccountId, amount: Balance) -> T::RuntimeCall {
		BalancesCall::<T, I>::transfer_keep_alive {
			dest: T::Lookup::unlookup(destination),
			value: amount,
		}
		.into()
	}
}

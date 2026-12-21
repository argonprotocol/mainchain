use crate::*;
#[cfg(feature = "try-runtime")]
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use frame_support::{migrations::VersionedMigration, traits::UncheckedOnRuntimeUpgrade};

/// Convert spec 164/165 records, cap treasury notice at 90 frames, and enroll operators for a year.
pub type MigrateToV2<T, OperatorVaults> = VersionedMigration<
	1,
	2,
	Upgrade<T, OperatorVaults>,
	Pallet<T>,
	<T as frame_system::Config>::DbWeight,
>;

pub struct Upgrade<T, OperatorVaults>(PhantomData<(T, OperatorVaults)>);

impl<T: Config, OperatorVaults: Get<Vec<T::AccountId>>> UncheckedOnRuntimeUpgrade
	for Upgrade<T, OperatorVaults>
{
	fn on_runtime_upgrade() -> Weight {
		let supply = v1::CirculationAtFrameStart::<T>::take().unwrap_or_default();
		let activated = v1::Activated::<T>::take();
		let status = if supply >= T::ProgramExitCirculation::get() {
			ProgramStatus::Ended
		} else if activated {
			ProgramStatus::Active
		} else {
			ProgramStatus::Inactive
		};
		ProgramState::<T>::put(status);

		let frame = T::CurrentFrame::get();
		let program_exit = T::ProgramExitCirculation::get();
		let operator_vaults = OperatorVaults::get();
		let operator_count = operator_vaults.len() as u64;
		let operators = operator_vaults
			.into_iter()
			.map(|vault| T::AccountSecurity::default_account(&vault))
			.collect::<BTreeSet<_>>();
		let mut records = 0u64;
		CommitmentsByDefaultAccount::<T>::translate::<v1::AccountCommitment<BlockNumberFor<T>>, _>(
			|account, record| {
				records = records.saturating_add(1);
				let max_notice = if operators.contains(&account) {
					T::MaxNoticeFrames::get()
				} else {
					Pallet::<T>::treasury_full_reward_notice_frames()
				};
				Some(record.into_current(supply, frame, program_exit, max_notice))
			},
		);
		for default in &operators {
			if let Err(error) = T::AccountSecurity::register_account_group(default) {
				log::error!(target: "runtime::account-commitments", "Operator financial group registration failed for {default:?}: {error:?}");
			}
			if status != ProgramStatus::Ended {
				CommitmentsByDefaultAccount::<T>::mutate(default, |record| {
					record.commitment =
						Some(Pallet::<T>::operator_commitment(record.commitment, frame));
				});
			}
		}
		T::DbWeight::get()
			.reads_writes(records.saturating_add(3), records.saturating_add(3))
			.saturating_add(T::DbWeight::get().reads_writes(
				operator_count.saturating_add(operators.len() as u64).saturating_add(1),
				operators.len() as u64,
			))
			.saturating_add(
				weights::WalletWeights::<T>::default_account().saturating_mul(operator_count),
			)
			.saturating_add(
				weights::WalletWeights::<T>::register_account_group()
					.saturating_mul(operators.len() as u64),
			)
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, sp_runtime::TryRuntimeError> {
		let supply = v1::CirculationAtFrameStart::<T>::get().unwrap_or_default();
		let program_state = if supply >= T::ProgramExitCirculation::get() {
			ProgramStatus::Ended
		} else if v1::Activated::<T>::get() {
			ProgramStatus::Active
		} else {
			ProgramStatus::Inactive
		};
		let frame = T::CurrentFrame::get();
		let program_exit = T::ProgramExitCirculation::get();
		let operators = OperatorVaults::get()
			.into_iter()
			.map(|vault| T::AccountSecurity::default_account(&vault))
			.collect::<BTreeSet<_>>();
		let mut records = v1::CommitmentsByDefaultAccount::<T>::iter()
			.map(|(account, record)| {
				let max_notice = if operators.contains(&account) {
					T::MaxNoticeFrames::get()
				} else {
					Pallet::<T>::treasury_full_reward_notice_frames()
				};
				(account, record.into_current(supply, frame, program_exit, max_notice))
			})
			.collect::<BTreeMap<_, _>>();
		if program_state != ProgramStatus::Ended {
			for default in operators {
				let record = records.entry(default).or_default();
				record.commitment =
					Some(Pallet::<T>::operator_commitment(record.commitment, frame));
			}
		}
		ensure!(
			!TempWithdrawalInProgress::<T>::exists(),
			"withdrawal dispatch must be complete before migration"
		);
		Ok(MigrationSnapshot {
			program_state,
			records: records.into_iter().collect(),
			withdrawals: withdrawal_state::<T>(),
		}
		.encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), sp_runtime::TryRuntimeError> {
		let snapshot =
			MigrationSnapshot::<T::AccountId, BlockNumberFor<T>>::decode(&mut state.as_slice())
				.map_err(|_| "invalid commitment migration snapshot")?;
		ensure!(
			ProgramState::<T>::get() == snapshot.program_state,
			"incorrect commitment program state"
		);
		ensure!(!v1::Activated::<T>::exists(), "old activation state remains");
		ensure!(!v1::CirculationAtFrameStart::<T>::exists(), "old circulation snapshot remains");
		ensure!(
			CommitmentsByDefaultAccount::<T>::iter().count() == snapshot.records.len(),
			"commitment record count changed"
		);
		for (account, record) in snapshot.records {
			ensure!(
				CommitmentsByDefaultAccount::<T>::get(account) == record,
				"commitment terms or accounting changed"
			);
		}
		ensure!(
			withdrawal_state::<T>() == snapshot.withdrawals,
			"withdrawal balances or accounting changed"
		);

		Ok(())
	}
}

#[cfg(feature = "try-runtime")]
fn withdrawal_state<T: Config>() -> [u8; 32] {
	let notices = WithdrawableFundsByAccountAndMaturityFrame::<T>::iter().collect::<Vec<_>>();
	let slots = WithdrawalNoticeSlotsByAccount::<T>::iter().collect::<Vec<_>>();
	let pending = PendingWithdrawalsByTransferId::<T>::iter().collect::<Vec<_>>();
	let wallets = notices
		.iter()
		.map(|(wallet, _, _)| wallet.clone())
		.chain(pending.iter().map(|(_, transfer)| transfer.account.clone()))
		.collect::<BTreeSet<_>>();
	let reason = HoldReason::WithdrawableFunds.into();
	let balances = wallets
		.into_iter()
		.map(|wallet| {
			let argon = (
				T::Argon::total_balance(&wallet),
				T::Argon::total_balance_on_hold(&wallet),
				T::Argon::balance_on_hold(&reason, &wallet),
			);
			let argonot = (
				T::Argonot::total_balance(&wallet),
				T::Argonot::total_balance_on_hold(&wallet),
				T::Argonot::balance_on_hold(&reason, &wallet),
			);
			(wallet, argon, argonot)
		})
		.collect::<Vec<_>>();
	(notices, slots, pending, balances, T::Argon::total_issuance(), T::Argonot::total_issuance())
		.using_encoded(sp_core::hashing::blake2_256)
}

#[cfg(feature = "try-runtime")]
#[derive(Encode, Decode)]
struct MigrationSnapshot<AccountId, BlockNumber> {
	program_state: ProgramStatus,
	records: Vec<(AccountId, AccountCommitment<BlockNumber>)>,
	withdrawals: [u8; 32],
}

/// Input SCALE layouts for spec 164/165 commitment records.
pub(crate) mod v1 {
	use super::*;

	#[frame_support::storage_alias]
	pub type Activated<T: Config> = StorageValue<Pallet<T>, bool, ValueQuery>;
	#[frame_support::storage_alias]
	pub type CirculationAtFrameStart<T: Config> = StorageValue<Pallet<T>, Balance>;
	#[frame_support::storage_alias]
	pub type CommitmentsByDefaultAccount<T: Config> = StorageMap<
		Pallet<T>,
		Blake2_128Concat,
		<T as frame_system::Config>::AccountId,
		AccountCommitment<BlockNumberFor<T>>,
		ValueQuery,
	>;

	#[frame_support::storage_alias]
	pub type WithdrawableFundsByAccountAndMaturityFrame<T: Config> = StorageDoubleMap<
		Pallet<T>,
		Blake2_128Concat,
		<T as frame_system::Config>::AccountId,
		Twox64Concat,
		(AssetKind, FrameId),
		WithdrawableFunds,
		OptionQuery,
	>;

	#[derive(Clone, Copy, Debug, PartialEq, Eq, Encode, Decode)]
	pub struct CommitmentTerms {
		pub notice_frames: FrameId,
		pub exit_circulation: Balance,
	}

	#[derive(Clone, Copy, Debug, PartialEq, Eq, Encode, Decode)]
	pub enum Change {
		Rolling,
		Shorten { notice_frames: FrameId },
		Replace(Option<CommitmentTerms>),
	}

	#[derive(Clone, Copy, Debug, PartialEq, Eq, Encode, Decode)]
	pub struct Commitment {
		pub initial: CommitmentTerms,
		pub changed_at_frame: FrameId,
		pub change: Change,
	}

	#[derive(Clone, Default, Debug, PartialEq, Eq, Encode, Decode)]
	pub struct AccountCommitment<BlockNumber> {
		pub has_enrolled: bool,
		pub commitment: Option<Commitment>,
		#[codec(compact)]
		pub reserved_withdrawable_value_in_microgons: Balance,
		#[codec(compact)]
		pub transfer_in_value_in_microgons: Balance,
		#[codec(compact)]
		pub transfer_out_value_in_microgons: Balance,
		#[codec(compact)]
		pub forfeited_earnings_in_microgons: Balance,
		pub investment_history_backfilled_to_block: Option<BlockNumber>,
	}

	impl<BlockNumber> AccountCommitment<BlockNumber> {
		pub(super) fn into_current(
			self,
			supply: Balance,
			frame: FrameId,
			program_exit: Balance,
			max_notice: FrameId,
		) -> crate::AccountCommitment<BlockNumber> {
			let commitment = self.commitment.and_then(|record| {
				let remaining = record
					.initial
					.notice_frames
					.saturating_sub(frame.saturating_sub(record.changed_at_frame));
				let effective = match record.change {
					Change::Replace(next) if remaining == 0 => next?,
					_ => record.initial,
				};
				// A previously released commitment must not become binding again at the new target.
				if supply >= effective.exit_circulation.min(program_exit) {
					return None
				}
				let change = match record.change {
					Change::Rolling => crate::Change::Rolling,
					Change::Shorten { notice_frames } =>
						crate::Change::Shorten { notice_frames: notice_frames.min(max_notice) },
					Change::Replace(next) =>
						crate::Change::Replace(next.map(|terms| crate::CommitmentTerms {
							notice_frames: terms.notice_frames.min(max_notice),
						})),
				};
				// Shorten existing treasury terms without restarting notice already served.
				Some(crate::Commitment {
					initial: crate::CommitmentTerms {
						notice_frames: record.initial.notice_frames.min(max_notice),
					},
					changed_at_frame: record.changed_at_frame,
					change,
				})
			});
			crate::AccountCommitment {
				commitment,
				reserved_withdrawable_value_in_microgons: self
					.reserved_withdrawable_value_in_microgons,
				transfer_in_value_in_microgons: self.transfer_in_value_in_microgons,
				transfer_out_value_in_microgons: self.transfer_out_value_in_microgons,
				forfeited_earnings_in_microgons: self.forfeited_earnings_in_microgons,
				investment_history_backfilled_to_block: self.investment_history_backfilled_to_block,
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::mock::*;
	use frame_support::assert_ok;
	use polkadot_sdk::{pallet_balances::Call as BalancesCall, sp_runtime::traits::Dispatchable};

	#[test]
	fn migration_preserves_accounting_and_served_notice_without_reviving_released_terms() {
		use crate::migrations::{v1, MigrateToV2};
		use frame_support::traits::OnRuntimeUpgrade;

		new_test_ext().execute_with(|| {
			CurrentFrame::set(30);
			RegisteredOperatorAccounts::set(vec![1]);
			ProgramState::<Test>::kill();
			StorageVersion::new(1).put::<AccountCommitments>();
			v1::Activated::<Test>::put(true);
			v1::CirculationAtFrameStart::<Test>::put(100 * MICROGONS_PER_ARGON);
			let original = v1::CommitmentTerms {
				notice_frames: 365,
				exit_circulation: ProgramExitCirculation::get(),
			};
			for (account, notice_frames, change) in [
				(1, 365, v1::Change::Rolling),
				(3, 365, v1::Change::Shorten { notice_frames: 180 }),
				(4, 365, v1::Change::Replace(None)),
				(
					6,
					365,
					v1::Change::Replace(Some(v1::CommitmentTerms {
						notice_frames: 180,
						..original
					})),
				),
				(8, 365, v1::Change::Rolling),
				(10, 45, v1::Change::Rolling),
			] {
				v1::CommitmentsByDefaultAccount::<Test>::insert(
					account,
					v1::AccountCommitment {
						has_enrolled: true,
						commitment: Some(v1::Commitment {
							initial: v1::CommitmentTerms { notice_frames, ..original },
							changed_at_frame: 10,
							change,
						}),
						reserved_withdrawable_value_in_microgons: 10,
						transfer_in_value_in_microgons: 300,
						transfer_out_value_in_microgons: 40,
						forfeited_earnings_in_microgons: 12,
						investment_history_backfilled_to_block: Some(0),
					},
				);
			}
			v1::CommitmentsByDefaultAccount::<Test>::insert(
				7,
				v1::AccountCommitment {
					has_enrolled: true,
					commitment: Some(v1::Commitment {
						initial: v1::CommitmentTerms {
							notice_frames: 90,
							exit_circulation: 50 * MICROGONS_PER_ARGON,
						},
						changed_at_frame: 1,
						change: v1::Change::Rolling,
					}),
					transfer_in_value_in_microgons: 100,
					reserved_withdrawable_value_in_microgons: 20,
					..Default::default()
				},
			);
			v1::CommitmentsByDefaultAccount::<Test>::insert(
				9,
				v1::AccountCommitment {
					transfer_in_value_in_microgons: 25,
					transfer_out_value_in_microgons: 40,
					investment_history_backfilled_to_block: Some(43),
					..Default::default()
				},
			);
			assert_ok!(Balances::mint_into(&1, 100));
			assert_ok!(Balances::hold(&HoldReason::WithdrawableFunds.into(), &1, 10));
			v1::WithdrawableFundsByAccountAndMaturityFrame::<Test>::insert(
				1,
				(AssetKind::Argon, 250),
				WithdrawableFunds { amount: 10, value_in_microgons: 10 },
			);
			WithdrawalNoticeSlotsByAccount::<Test>::insert(1, 1);
			let id = WithdrawalTransferId::Gateway(H256::repeat_byte(7));
			let pending = PendingWithdrawal::<Test> {
				account: 7,
				asset: AssetKind::Argon,
				value_in_microgons: 20,
				funds_by_maturity_frame: BoundedVec::default(),
				additional_reserved_value_in_microgons: 20,
			};
			PendingWithdrawalsByTransferId::<Test>::insert(id, pending.clone());

			#[cfg(feature = "try-runtime")]
			let snapshot = MigrateToV2::<Test, RegisteredOperatorAccounts>::pre_upgrade().unwrap();
			MigrateToV2::<Test, RegisteredOperatorAccounts>::on_runtime_upgrade();
			#[cfg(feature = "try-runtime")]
			assert_ok!(MigrateToV2::<Test, RegisteredOperatorAccounts>::post_upgrade(snapshot));

			assert_eq!(StorageVersion::get::<AccountCommitments>(), StorageVersion::new(2));
			assert_eq!(ProgramState::<Test>::get(), ProgramStatus::Active);
			assert!(!v1::Activated::<Test>::exists());
			assert!(!v1::CirculationAtFrameStart::<Test>::exists());
			for account in [1, 3, 4, 6, 8, 10] {
				let record = CommitmentsByDefaultAccount::<Test>::get(account);
				assert_eq!(record.reserved_withdrawable_value_in_microgons, 10);
				assert_eq!(record.transfer_in_value_in_microgons, 300);
				assert_eq!(record.transfer_out_value_in_microgons, 40);
				assert_eq!(record.forfeited_earnings_in_microgons, 12);
				assert_eq!(record.investment_history_backfilled_to_block, Some(0));
				assert_eq!(record.commitment.unwrap().changed_at_frame, 10);
			}
			assert_eq!(effective_terms(1), Some(terms(365)));
			assert_eq!(effective_terms(10), Some(terms(45)));
			for account in [3, 8] {
				assert_eq!(effective_terms(account), Some(terms(90)));
			}
			for account in [4, 6] {
				assert_eq!(effective_terms(account), Some(terms(70)));
			}
			assert_eq!(effective_terms(7), None);
			let never_enrolled = CommitmentsByDefaultAccount::<Test>::get(9);
			assert_eq!(never_enrolled.commitment, None);
			assert_eq!(never_enrolled.transfer_in_value_in_microgons, 25);
			assert_eq!(never_enrolled.transfer_out_value_in_microgons, 40);
			assert_eq!(never_enrolled.investment_history_backfilled_to_block, Some(43));
			assert_eq!(PendingWithdrawalsByTransferId::<Test>::get(id), Some(pending));
			assert_eq!(Balances::balance_on_hold(&HoldReason::WithdrawableFunds.into(), &1), 10);
			assert_eq!(WithdrawalNoticeSlotsByAccount::<Test>::get(1), 1);
			assert_eq!(
				WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(1, (AssetKind::Argon, 250)),
				Some(WithdrawableFunds { amount: 10, value_in_microgons: 10 })
			);

			CurrentFrame::set(100);
			assert_eq!(effective_terms(3), Some(terms(90)));
			assert_eq!(effective_terms(4), None);
			assert_eq!(effective_terms(6), Some(terms(90)));
			assert_ok!(AccountCommitments::on_transfer_out_refunded(
				H256::repeat_byte(7),
				&7,
				AssetKind::Argon,
				20
			));
			let refunded = CommitmentsByDefaultAccount::<Test>::get(7);
			assert_eq!(refunded.reserved_withdrawable_value_in_microgons, 0);
			assert_eq!(refunded.transfer_in_value_in_microgons, 100);
			assert_eq!(refunded.transfer_out_value_in_microgons, 0);
		});
	}

	#[test]
	fn migration_enrolls_every_operator_without_restarting_approved_withdrawals_or_crediting_history(
	) {
		use crate::migrations::{v1, MigrateToV2};
		use frame_support::traits::OnRuntimeUpgrade;

		new_test_ext().execute_with(|| {
			CurrentFrame::set(30);
			RegisteredOperatorAccounts::set(vec![2, 3, 4, 6, 7, 8, 9]);
			StorageVersion::new(1).put::<AccountCommitments>();
			ProgramState::<Test>::kill();
			v1::Activated::<Test>::put(true);
			v1::CirculationAtFrameStart::<Test>::put(100 * MICROGONS_PER_ARGON);
			let original = v1::CommitmentTerms {
				notice_frames: 365,
				exit_circulation: ProgramExitCirculation::get(),
			};
			for (account, commitment) in [
				(1, None),
				(
					3,
					Some(v1::Commitment {
						initial: v1::CommitmentTerms { notice_frames: 90, ..original },
						changed_at_frame: 10,
						change: v1::Change::Rolling,
					}),
				),
				(
					4,
					Some(v1::Commitment {
						initial: original,
						changed_at_frame: 10,
						change: v1::Change::Rolling,
					}),
				),
				(6, None),
				(
					7,
					Some(v1::Commitment {
						initial: original,
						changed_at_frame: 10,
						change: v1::Change::Replace(None),
					}),
				),
				(
					8,
					Some(v1::Commitment {
						initial: v1::CommitmentTerms {
							exit_circulation: 50 * MICROGONS_PER_ARGON,
							..original
						},
						changed_at_frame: 10,
						change: v1::Change::Rolling,
					}),
				),
			] {
				v1::CommitmentsByDefaultAccount::<Test>::insert(
					account,
					v1::AccountCommitment {
						has_enrolled: commitment.is_some(),
						commitment,
						transfer_in_value_in_microgons: 777,
						transfer_out_value_in_microgons: 5,
						forfeited_earnings_in_microgons: 12,
						investment_history_backfilled_to_block: Some(if account == 1 {
							0
						} else {
							43
						}),
						..Default::default()
					},
				);
			}
			assert_ok!(Balances::mint_into(&3, 100));
			assert_ok!(Balances::hold(&HoldReason::WithdrawableFunds.into(), &3, 10));
			v1::CommitmentsByDefaultAccount::<Test>::mutate(3, |record| {
				record.reserved_withdrawable_value_in_microgons = 10;
			});
			v1::WithdrawableFundsByAccountAndMaturityFrame::<Test>::insert(
				3,
				(AssetKind::Argon, 60),
				WithdrawableFunds { amount: 10, value_in_microgons: 10 },
			);
			WithdrawalNoticeSlotsByAccount::<Test>::insert(3, 1);

			#[cfg(feature = "try-runtime")]
			let snapshot = MigrateToV2::<Test, RegisteredOperatorAccounts>::pre_upgrade().unwrap();
			MigrateToV2::<Test, RegisteredOperatorAccounts>::on_runtime_upgrade();
			#[cfg(feature = "try-runtime")]
			assert_ok!(MigrateToV2::<Test, RegisteredOperatorAccounts>::post_upgrade(snapshot));

			for account in [1, 3, 4, 6, 7, 8] {
				let record = CommitmentsByDefaultAccount::<Test>::get(account);
				assert_eq!(record.commitment.unwrap().initial, terms(365));
				assert_eq!(record.commitment.unwrap().change, Change::Rolling);
				assert_eq!(
					record.commitment.unwrap().changed_at_frame,
					if account == 4 { 10 } else { 30 }
				);
				assert_eq!(record.transfer_in_value_in_microgons, 777);
				assert_eq!(record.transfer_out_value_in_microgons, 5);
				assert_eq!(record.forfeited_earnings_in_microgons, 12);
				assert_eq!(
					record.investment_history_backfilled_to_block,
					Some(if account == 1 { 0 } else { 43 })
				);
			}
			assert_eq!(effective_terms(2), Some(terms(365)));
			let created = CommitmentsByDefaultAccount::<Test>::get(9);
			assert_eq!(created.commitment.unwrap().initial, terms(365));
			assert_eq!(created.transfer_in_value_in_microgons, 0);
			assert_eq!(created.investment_history_backfilled_to_block, None);
			assert_eq!(
				CommitmentsByDefaultAccount::<Test>::get(3)
					.reserved_withdrawable_value_in_microgons,
				10
			);
			assert_eq!(Balances::balance_on_hold(&HoldReason::WithdrawableFunds.into(), &3), 10);
			assert_eq!(
				WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(3, (AssetKind::Argon, 60)),
				Some(WithdrawableFunds { amount: 10, value_in_microgons: 10 })
			);
			CurrentFrame::set(60);
			let payment =
				RuntimeCall::Balances(BalancesCall::transfer_keep_alive { dest: 10, value: 10 });
			assert_ok!(TransactionalCall::from(payment).dispatch(RuntimeOrigin::signed(3)));
			assert_eq!(Balances::balance(&10), 10);
			assert_eq!(
				CommitmentsByDefaultAccount::<Test>::get(3).transfer_out_value_in_microgons,
				15
			);
			assert_eq!(effective_terms(3), Some(terms(365)));
			let after = CommitmentsByDefaultAccount::<Test>::get(3);
			MigrateToV2::<Test, RegisteredOperatorAccounts>::on_runtime_upgrade();
			assert_eq!(CommitmentsByDefaultAccount::<Test>::get(3), after);
		});
	}

	#[test]
	fn migration_preserves_argonot_notices_and_pending_settlement_or_refund() {
		use crate::migrations::{v1, MigrateToV2};
		use frame_support::traits::OnRuntimeUpgrade;

		for finalized in [false, true] {
			new_test_ext().execute_with(|| {
				CurrentFrame::set(30);
				StorageVersion::new(1).put::<AccountCommitments>();
				ProgramState::<Test>::kill();
				v1::Activated::<Test>::put(true);
				v1::CirculationAtFrameStart::<Test>::put(100 * MICROGONS_PER_ARGON);
				v1::CommitmentsByDefaultAccount::<Test>::insert(
					1,
					v1::AccountCommitment {
						has_enrolled: true,
						commitment: Some(v1::Commitment {
							initial: v1::CommitmentTerms {
								notice_frames: 365,
								exit_circulation: ProgramExitCirculation::get(),
							},
							changed_at_frame: 1,
							change: v1::Change::Rolling,
						}),
						transfer_in_value_in_microgons: 300,
						transfer_out_value_in_microgons: 40,
						reserved_withdrawable_value_in_microgons: 190,
						..Default::default()
					},
				);
				assert_ok!(Balances::mint_into(&2, 51));
				assert_ok!(Ownership::mint_into(&2, 101));
				let reason = HoldReason::WithdrawableFunds.into();
				assert_ok!(Balances::hold(&reason, &2, 10));
				assert_ok!(Ownership::hold(&reason, &2, 30));
				assert_ok!(Ownership::hold(&TestHoldReason::GatewayTip, &2, 20));
				v1::WithdrawableFundsByAccountAndMaturityFrame::<Test>::insert(
					2,
					(AssetKind::Argon, 250),
					WithdrawableFunds { amount: 10, value_in_microgons: 10 },
				);
				v1::WithdrawableFundsByAccountAndMaturityFrame::<Test>::insert(
					2,
					(AssetKind::Argonot, 500),
					WithdrawableFunds { amount: 30, value_in_microgons: 90 },
				);
				WithdrawalNoticeSlotsByAccount::<Test>::insert(2, 3);
				let id = WithdrawalTransferId::Gateway(H256::repeat_byte(8));
				PendingWithdrawalsByTransferId::<Test>::insert(
					id,
					PendingWithdrawal::<Test> {
						account: 2,
						asset: AssetKind::Argonot,
						value_in_microgons: 90,
						funds_by_maturity_frame: vec![(
							20,
							WithdrawableFunds { amount: 10, value_in_microgons: 70 },
						)]
						.try_into()
						.unwrap(),
						additional_reserved_value_in_microgons: 20,
					},
				);
				PreviousArgonotQuote::set(None);
				#[cfg(feature = "try-runtime")]
				let snapshot = MigrateToV2::<Test, RegisteredOperatorAccounts>::pre_upgrade().unwrap();
				MigrateToV2::<Test, RegisteredOperatorAccounts>::on_runtime_upgrade();
				#[cfg(feature = "try-runtime")]
				assert_ok!(MigrateToV2::<Test, RegisteredOperatorAccounts>::post_upgrade(snapshot));

				assert_eq!(Ownership::total_balance(&2), 101);
				assert_eq!(Ownership::balance_on_hold(&reason, &2), 30);
				assert_eq!(Ownership::balance_on_hold(&TestHoldReason::GatewayTip, &2), 20);
				assert_eq!(Balances::balance_on_hold(&reason, &2), 10);
				assert_eq!(
					WithdrawableFundsByAccountAndMaturityFrame::<Test>::iter_prefix(2).count(),
					2
				);
				assert_eq!(
					WithdrawableFundsByAccountAndMaturityFrame::<Test>::get(
						2,
						(AssetKind::Argonot, 500)
					),
					Some(WithdrawableFunds { amount: 30, value_in_microgons: 90 })
				);
				assert_eq!(WithdrawalNoticeSlotsByAccount::<Test>::get(2), 3);
				let pending = PendingWithdrawalsByTransferId::<Test>::get(id).unwrap();
				assert_eq!(pending.funds_by_maturity_frame.len(), 1);
				assert_eq!(pending.additional_reserved_value_in_microgons, 20);
				assert_eq!(
					CommitmentsByDefaultAccount::<Test>::get(1)
						.reserved_withdrawable_value_in_microgons,
					190
				);

				if finalized {
					AccountCommitments::finalize_withdrawal(id);
					AccountCommitments::finalize_withdrawal(id);
				} else {
					assert_eq!(AccountCommitments::refund_withdrawal(id), Ok(true));
					assert_eq!(AccountCommitments::refund_withdrawal(id), Ok(false));
				}
				let record = CommitmentsByDefaultAccount::<Test>::get(1);
				assert_eq!(
					record.reserved_withdrawable_value_in_microgons,
					if finalized { 100 } else { 170 }
				);
				assert_eq!(record.transfer_in_value_in_microgons, 300);
				assert_eq!(
					record.transfer_out_value_in_microgons,
					if finalized { 130 } else { 40 }
				);
				assert_eq!(
					Ownership::balance_on_hold(&reason, &2),
					if finalized { 30 } else { 40 }
				);
				assert_eq!(
					WithdrawalNoticeSlotsByAccount::<Test>::get(2),
					if finalized { 2 } else { 3 }
				);
				assert_eq!(
					WithdrawableFundsByAccountAndMaturityFrame::<Test>::iter_prefix(2).count(),
					if finalized { 2 } else { 3 }
				);

				CurrentFrame::set(250);
				let payment =
					RuntimeCall::Balances(BalancesCall::transfer_keep_alive { dest: 7, value: 10 });
				assert_ok!(TransactionalCall::from(payment).dispatch(RuntimeOrigin::signed(2)));
				assert_eq!(
					CommitmentsByDefaultAccount::<Test>::get(1)
						.reserved_withdrawable_value_in_microgons,
					if finalized { 90 } else { 160 }
				);
				assert_eq!(
					WithdrawalNoticeSlotsByAccount::<Test>::get(2),
					if finalized { 1 } else { 2 }
				);
			});
		}
	}

	#[test]
	fn migration_initializes_program_state_once_and_retains_permanent_termination() {
		use crate::migrations::{v1, MigrateToV2};
		use frame_support::traits::OnRuntimeUpgrade;

		for (activated, reached_exit, expected) in [
			(false, false, ProgramStatus::Inactive),
			(true, false, ProgramStatus::Active),
			(false, true, ProgramStatus::Ended),
			(true, true, ProgramStatus::Ended),
		] {
			new_test_ext().execute_with(|| {
				ProgramState::<Test>::kill();
				RegisteredOperatorAccounts::set(vec![3]);
				StorageVersion::new(1).put::<AccountCommitments>();
				v1::Activated::<Test>::put(activated);
				if reached_exit {
					v1::CirculationAtFrameStart::<Test>::put(ProgramExitCirculation::get());
				}
				#[cfg(feature = "try-runtime")]
				let snapshot = MigrateToV2::<Test, RegisteredOperatorAccounts>::pre_upgrade().unwrap();
				MigrateToV2::<Test, RegisteredOperatorAccounts>::on_runtime_upgrade();
				#[cfg(feature = "try-runtime")]
				assert_ok!(MigrateToV2::<Test, RegisteredOperatorAccounts>::post_upgrade(snapshot));
				assert_eq!(ProgramState::<Test>::get(), expected);
				if expected == ProgramStatus::Ended {
					assert!(!CommitmentsByDefaultAccount::<Test>::contains_key(3));
				} else {
					assert_eq!(
						CommitmentsByDefaultAccount::<Test>::get(3).commitment.unwrap().initial,
						terms(365)
					);
					assert_eq!(effective_terms(3).is_some(), activated);
				}
				MigrateToV2::<Test, RegisteredOperatorAccounts>::on_runtime_upgrade();
				assert_eq!(ProgramState::<Test>::get(), expected);
				start_frame(2, 2);
				assert_eq!(ProgramState::<Test>::get(), expected);
			});
		}
	}
}

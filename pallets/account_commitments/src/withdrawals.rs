use super::*;
use crate::weights::ProviderWeightAdapter;

/// Identifier for a withdrawal that settles later. Native wallet transfers settle during dispatch.
#[derive(
	Clone,
	Copy,
	Debug,
	PartialEq,
	Eq,
	Encode,
	Decode,
	DecodeWithMemTracking,
	MaxEncodedLen,
	TypeInfo,
	PartialOrd,
	Ord,
)]
pub enum WithdrawalTransferId {
	/// Outbound request recorded by the crosschain gateway.
	Gateway(H256),
	/// Mainchain-to-localchain request recorded by the Localchain transfer pallet.
	Localchain(TransferToLocalchainId),
}

/// Withdrawable funds and investment value used by a transfer until settlement or refund.
#[derive(
	Encode,
	Decode,
	DecodeWithMemTracking,
	MaxEncodedLen,
	TypeInfo,
	CloneNoBound,
	PartialEqNoBound,
	EqNoBound,
	DebugNoBound,
)]
#[scale_info(skip_type_params(T))]
pub struct PendingWithdrawal<T: Config> {
	/// Wallet whose loose tokens funded the transfer.
	pub account: T::AccountId,
	/// Asset denomination of the withdrawal notices.
	pub asset: AssetKind,
	/// Full payment value, including any transfer tip, in ARGON microgons at request. Settlement
	/// records this value without repricing; refunds leave the outgoing total unchanged.
	pub value_in_microgons: Balance,
	/// Reserved principal and its approval value, keyed by the original mining frame of maturity.
	/// Requests made before the service-fee exemption may also reserve tokens for the fee.
	pub funds_by_maturity_frame: BoundedVec<(FrameId, WithdrawableFunds), T::MaxWithdrawalNotices>,
	/// Microgons reserved for this payment beyond its withdrawable funds.
	pub additional_reserved_value_in_microgons: Balance,
}

pub(crate) struct PreparedWithdrawal<T: Config> {
	pending: PendingWithdrawal<T>,
	unused_notice_amount: Balance,
	amount: Balance,
	is_asynchronous: bool,
	destination: Option<T::AccountId>,
}

impl<T: Config> Pallet<T> {
	pub(crate) fn is_withdrawal(call: &T::RuntimeCall) -> bool {
		T::Argon::is_withdrawal(call) ||
			T::Argonot::is_withdrawal(call) ||
			T::AccountCommitments::get_call_transfer(call).is_some()
	}

	/// Prepare external payment accounting for every wallet. Active commitments additionally
	/// require eligible notice funds; released commitments may still have holds to release.
	/// Runs inside the dispatcher's storage layer, immediately before the actual payment.
	pub(crate) fn prepare_withdrawal(
		account: &T::AccountId,
		call: &T::RuntimeCall,
	) -> Result<Option<PreparedWithdrawal<T>>, DispatchError> {
		let is_native_argon = T::Argon::is_withdrawal(call);
		let is_native_argonot = T::Argonot::is_withdrawal(call);
		let asynchronous_transfer = T::AccountCommitments::get_call_transfer(call);
		let asset = if is_native_argon {
			AssetKind::Argon
		} else if is_native_argonot {
			AssetKind::Argonot
		} else if let Some(transfer) = asynchronous_transfer {
			transfer.asset
		} else {
			return Ok(None)
		};

		let default_account = T::AccountSecurity::default_account(account);
		let destination = if is_native_argon {
			T::Argon::destination(call)?
		} else if is_native_argonot {
			T::Argonot::destination(call)?
		} else {
			None
		};

		if let Some(destination) = &destination {
			if destination == account {
				return Ok(None)
			}

			if T::AccountSecurity::default_account(destination) == default_account {
				return Ok(None)
			}
		}

		let committed = Self::active_commitment(account).is_some();
		let frame = T::CurrentFrame::get();
		let mut eligible_notices = Vec::new();
		let mut released_notice_amount: Balance = 0;
		for ((notice_asset, maturity_frame), funds) in
			WithdrawableFundsByAccountAndMaturityFrame::<T>::iter_prefix(account)
		{
			if notice_asset != asset {
				continue
			}
			if committed && maturity_frame > frame {
				continue
			}

			ensure!(
				eligible_notices.len() < T::MaxWithdrawalNotices::get() as usize,
				Error::<T>::TooManyWithdrawalNotices
			);
			released_notice_amount = released_notice_amount
				.checked_add(funds.amount)
				.ok_or(ArithmeticError::Overflow)?;
			eligible_notices.push((maturity_frame, funds));
		}

		eligible_notices.sort_unstable_by_key(|(maturity_frame, _)| *maturity_frame);
		let reason = HoldReason::WithdrawableFunds.into();
		if released_notice_amount > 0 {
			match asset {
				AssetKind::Argon =>
					T::Argon::release(&reason, account, released_notice_amount, Precision::Exact)?,
				AssetKind::Argonot =>
					T::Argonot::release(&reason, account, released_notice_amount, Precision::Exact)?,
			};
		}

		// transfer_all includes eligible notice funds once their holds are released.
		let amount = if is_native_argon {
			T::Argon::withdrawal_amount(account, call)
		} else if is_native_argonot {
			T::Argonot::withdrawal_amount(account, call)
		} else {
			asynchronous_transfer.map(|transfer| transfer.amount)
		}
		.ok_or(Error::<T>::UnsupportedWithdrawal)?;

		let amount_from_notices = released_notice_amount.min(amount);
		let amount_beyond_notices = amount - amount_from_notices;

		if committed {
			ensure!(amount_beyond_notices == 0, Error::<T>::InsufficientNotice);
		}

		let fee = asynchronous_transfer.map(|transfer| transfer.fee).unwrap_or_default();
		let total_payment = amount.ensure_add(fee)?;
		let mut pending = PendingWithdrawal::<T> {
			account: account.clone(),
			asset,
			// A native burn destroys assets inside the account; it is not an external payment.
			value_in_microgons: if asynchronous_transfer.is_none() && destination.is_none() {
				0
			} else {
				Self::investment_value(asset, total_payment, Rounding::Up)?
			},
			funds_by_maturity_frame: BoundedVec::default(),
			additional_reserved_value_in_microgons: 0,
		};

		// Async fees cannot use unspent notices. Native transfer_all recalculates its amount
		// during dispatch, so its unused holds must still be restored only on completion.
		let is_asynchronous = asynchronous_transfer.is_some();
		let unused_notice_amount = released_notice_amount - amount_from_notices;
		if is_asynchronous {
			if unused_notice_amount > 0 {
				match asset {
					AssetKind::Argon => T::Argon::hold(&reason, account, unused_notice_amount)?,
					AssetKind::Argonot => T::Argonot::hold(&reason, account, unused_notice_amount)?,
				}
			}
		}
		ensure!(total_payment <= Self::loose_balance(account, asset), TokenError::FundsUnavailable);

		let mut notice_amount_to_consume = amount_from_notices;
		let mut removed_notice_count = 0u32;
		for (maturity_frame, mut funds) in eligible_notices {
			let consumed = funds.amount.min(notice_amount_to_consume);
			if consumed == 0 {
				break
			}

			notice_amount_to_consume.saturating_reduce(consumed);
			pending
				.funds_by_maturity_frame
				.try_push((maturity_frame, funds.take(consumed, Rounding::Up)?))
				.map_err(|_| Error::<T>::TooManyWithdrawalNotices)?;

			if funds.amount == 0 {
				WithdrawableFundsByAccountAndMaturityFrame::<T>::remove(
					account,
					(asset, maturity_frame),
				);
				removed_notice_count.saturating_accrue(1);
			} else {
				WithdrawableFundsByAccountAndMaturityFrame::<T>::insert(
					account,
					(asset, maturity_frame),
					funds,
				);
			}
		}

		// Notices retain their approval value for refunds. Reserve any extra needed at the
		// transfer's price; settlement releases the original reservations and records the payment.
		let mut notice_value: Balance = 0;
		for (_, funds) in &pending.funds_by_maturity_frame {
			notice_value.ensure_add_assign(funds.value_in_microgons)?;
		}
		pending.additional_reserved_value_in_microgons =
			pending.value_in_microgons.saturating_sub(notice_value);
		if pending.additional_reserved_value_in_microgons > 0 {
			CommitmentsByDefaultAccount::<T>::try_mutate(&default_account, |record| {
				record.reserve_withdrawal_value(pending.additional_reserved_value_in_microgons)
			})?;
		}

		if !pending.funds_by_maturity_frame.is_empty() {
			WithdrawalNoticeSlotsByAccount::<T>::try_mutate(account, |slots| -> DispatchResult {
				slots.saturating_reduce(removed_notice_count);
				if is_asynchronous {
					slots.saturating_accrue(pending.funds_by_maturity_frame.len() as u32);
					ensure!(
						*slots <= T::MaxWithdrawalNotices::get(),
						Error::<T>::TooManyWithdrawalNotices
					);
				}
				Ok(())
			})?;
		}

		// Preserve the request's value until settlement, even without notice or investment usage.
		if is_asynchronous {
			TempWithdrawalInProgress::<T>::put(&pending);
		}

		Ok(Some(PreparedWithdrawal {
			pending,
			unused_notice_amount,
			amount,
			is_asynchronous,
			destination,
		}))
	}

	pub(crate) fn finish_withdrawal(withdrawal: PreparedWithdrawal<T>) -> DispatchResult {
		let PreparedWithdrawal {
			pending,
			unused_notice_amount,
			amount,
			is_asynchronous,
			destination,
		} = withdrawal;
		if let Some(destination) = destination {
			let received_value = Self::investment_value(pending.asset, amount, Rounding::Down)?;
			Self::record_investment(&destination, received_value)?;
		}

		if is_asynchronous {
			TempWithdrawalInProgress::<T>::kill();
		} else {
			if unused_notice_amount > 0 {
				let reason = HoldReason::WithdrawableFunds.into();
				match pending.asset {
					AssetKind::Argon =>
						T::Argon::hold(&reason, &pending.account, unused_notice_amount)?,
					AssetKind::Argonot =>
						T::Argonot::hold(&reason, &pending.account, unused_notice_amount)?,
				}
			}
			Self::record_transfer_out(&pending);
		}

		Self::deposit_event(Event::Withdrawn {
			account: pending.account,
			asset: pending.asset,
			amount,
		});
		Ok(())
	}

	/// Record a completed group outflow at the movement's original valuation.
	fn record_transfer_out(pending: &PendingWithdrawal<T>) {
		if pending.value_in_microgons == 0 &&
			pending.additional_reserved_value_in_microgons == 0 &&
			pending.funds_by_maturity_frame.is_empty()
		{
			return
		}

		let default = T::AccountSecurity::default_account(&pending.account);
		CommitmentsByDefaultAccount::<T>::mutate(default, |record| {
			let mut reserved = pending.additional_reserved_value_in_microgons;
			for (_, funds) in &pending.funds_by_maturity_frame {
				reserved.saturating_accrue(funds.value_in_microgons);
			}
			record.reserved_withdrawable_value_in_microgons.saturating_reduce(reserved);
			record
				.transfer_out_value_in_microgons
				.saturating_accrue(pending.value_in_microgons);
		});
	}
}

impl<T: Config> GatewayTransferObserver<T::AccountId, Balance> for Pallet<T> {
	type Weights = ProviderWeightAdapter<T>;

	fn on_transfer_in(
		recipient: &T::AccountId,
		asset: AssetKind,
		amount: Balance,
	) -> DispatchResult {
		Self::record_investment(recipient, Self::investment_value(asset, amount, Rounding::Down)?)
	}

	fn on_transfer_out_requested(id: H256) {
		if let Some(pending) = TempWithdrawalInProgress::<T>::take() {
			PendingWithdrawalsByTransferId::<T>::insert(WithdrawalTransferId::Gateway(id), pending);
		}
	}

	fn on_transfer_out_finalized(id: H256) {
		Self::finalize_withdrawal(WithdrawalTransferId::Gateway(id));
	}

	fn on_transfer_out_refunded(
		id: H256,
		recipient: &T::AccountId,
		asset: AssetKind,
		amount: Balance,
	) -> DispatchResult {
		if Self::refund_withdrawal(WithdrawalTransferId::Gateway(id))? {
			return Ok(())
		}

		// Requests predating live accounting have no reservation. Their debit belongs to
		// historical backfill; record the returned funds in live accounting.
		Self::record_investment(recipient, Self::investment_value(asset, amount, Rounding::Down)?)
	}
}

impl<T: Config> Pallet<T> {
	pub(crate) fn finalize_withdrawal(id: WithdrawalTransferId) {
		let Some(pending) = PendingWithdrawalsByTransferId::<T>::take(id) else { return };
		Self::record_transfer_out(&pending);
		if pending.funds_by_maturity_frame.is_empty() {
			return
		}
		WithdrawalNoticeSlotsByAccount::<T>::mutate(pending.account, |slots| {
			slots.saturating_reduce(pending.funds_by_maturity_frame.len() as u32);
		});
	}

	pub(crate) fn refund_withdrawal(id: WithdrawalTransferId) -> Result<bool, DispatchError> {
		PendingWithdrawalsByTransferId::<T>::try_mutate_exists(id, |entry| {
			let Some(pending) = entry.as_ref() else { return Ok(false) };

			// These notices already authorized a payment. A refund remains immediately
			// withdrawable, retaining its original approval value without recreating old buckets.
			let mut refunded = WithdrawableFunds::default();
			for (_, funds) in &pending.funds_by_maturity_frame {
				refunded.try_accrue(*funds)?;
			}
			if refunded.amount > 0 {
				let maturity_frame = T::CurrentFrame::get();
				let previous = WithdrawableFundsByAccountAndMaturityFrame::<T>::get(
					&pending.account,
					(pending.asset, maturity_frame),
				);
				let added_slot = previous.is_none();
				let mut restored = refunded;
				restored.try_accrue(previous.unwrap_or_default())?;

				let reason = HoldReason::WithdrawableFunds.into();
				match pending.asset {
					AssetKind::Argon => T::Argon::hold(&reason, &pending.account, refunded.amount)?,
					AssetKind::Argonot =>
						T::Argonot::hold(&reason, &pending.account, refunded.amount)?,
				}
				WithdrawableFundsByAccountAndMaturityFrame::<T>::insert(
					&pending.account,
					(pending.asset, maturity_frame),
					restored,
				);
				WithdrawalNoticeSlotsByAccount::<T>::mutate(&pending.account, |slots| {
					slots.saturating_reduce(pending.funds_by_maturity_frame.len() as u32);
					slots.saturating_accrue(u32::from(added_slot));
				});
			}

			if pending.additional_reserved_value_in_microgons > 0 {
				let default = T::AccountSecurity::default_account(&pending.account);
				CommitmentsByDefaultAccount::<T>::try_mutate(default, |record| {
					record.release_withdrawal_value(pending.additional_reserved_value_in_microgons)
				})?;
			}

			*entry = None;
			Ok(true)
		})
	}
}

impl<T: Config> LocalchainTransferObserver<T::AccountId, Balance> for Pallet<T> {
	type Weights = ProviderWeightAdapter<T>;

	fn on_transfer_in(recipient: &T::AccountId, amount: Balance) -> DispatchResult {
		Self::record_investment(recipient, amount)
	}

	fn on_requested(id: TransferToLocalchainId) {
		if let Some(pending) = TempWithdrawalInProgress::<T>::take() {
			PendingWithdrawalsByTransferId::<T>::insert(
				WithdrawalTransferId::Localchain(id),
				pending,
			);
		}
	}

	fn on_finalized(id: TransferToLocalchainId) {
		Self::finalize_withdrawal(WithdrawalTransferId::Localchain(id));
	}

	fn on_refunded(
		id: TransferToLocalchainId,
		recipient: &T::AccountId,
		amount: Balance,
	) -> DispatchResult {
		if Self::refund_withdrawal(WithdrawalTransferId::Localchain(id))? {
			return Ok(())
		}

		Self::record_investment(recipient, amount)
	}
}

use alloc::{boxed::Box, vec::Vec};
use argon_primitives::{
	ethereum::{LiquidRepayAuthorization, UniswapPurchase},
	AccountId as ArgonAccountId, EthereumBlockNumber, GatewayTransferObserver,
	OperationalAccountsHook, Signature, TickProvider, UniswapPurchaseProvider,
};
use codec::DecodeAll;
use frame_support::{
	ensure,
	storage::with_storage_layer,
	traits::fungible::{Inspect, Mutate, MutateHold},
};
use pallet_prelude::*;

use super::{
	AssetKind, ChainConfig, ChainConfigBySourceChain, Config,
	CouncilApprovalQueueByDestinationChainAndNonce, Error, Event, GatewayActivityNonce,
	GatewayState, GatewaySyncPause, GatewaySyncPauseReason, GlobalIssuanceCouncilByHash,
	HoldReason, MintingAuthoritiesBySigner,
	MintingAuthorityActivationRepaymentPricingByDestinationChain, MintingAuthorityState,
	NextCouncilRotationFrameByDestinationChain, Pallet, SourceChain, SwapPurchaseEvidence,
	TransferOutById, TransferToArgonActivity, H160, H256,
};

pub(crate) enum DecodedGatewayActivity<T: Config> {
	TransferToArgon {
		from: H160,
		gateway: H160,
		token: H160,
		to: [u8; 32],
		amount: T::Balance,
		gateway_state: GatewayState<T::Balance>,
	},
	TransferToArgonFromSwap {
		chain_id: u64,
		buyer: H160,
		gateway: H160,
		token: H160,
		to: [u8; 32],
		amount: T::Balance,
		purchase: Box<SwapPurchaseEvidence>,
		purchase_timestamp: u64,
		gateway_state: GatewayState<T::Balance>,
	},
	MintingAuthorityActivated {
		destination_signing_key: H160,
		microgon_collateral: T::Balance,
		micronot_collateral: T::Balance,
		coactivation_count: u32,
		shared_signature_count: u32,
		relayer_argon_account_id: [u8; 32],
		approval_hash: H256,
		gateway_state: GatewayState<T::Balance>,
	},
	GlobalIssuanceCouncilRotated {
		council_hash: H256,
		approval_hash: H256,
		relayer_argon_account_id: [u8; 32],
		gateway_state: GatewayState<T::Balance>,
	},
	MintingAuthorityDeactivated {
		destination_signing_key: H160,
		microgon_collateral: T::Balance,
		micronot_collateral: T::Balance,
		approval_hash: H256,
		relayer_argon_account_id: [u8; 32],
		gateway_state: GatewayState<T::Balance>,
	},
	TransferOutOfArgonFinalized {
		transfer_id: H256,
		asset: AssetKind,
		amount: T::Balance,
		minting_authority_collateral: Vec<GatewayMintingAuthorityCollateral<T>>,
		gateway_state: GatewayState<T::Balance>,
	},
	TransferOutOfArgonCanceled {
		transfer_id: H256,
		gateway_state: GatewayState<T::Balance>,
	},
}

impl<T: Config> DecodedGatewayActivity<T> {
	pub(crate) fn gateway_activity_nonce(&self) -> GatewayActivityNonce {
		self.gateway_state().gateway_activity_nonce
	}

	pub(crate) fn gateway_state(&self) -> &GatewayState<T::Balance> {
		match self {
			Self::TransferToArgon { gateway_state, .. } |
			Self::TransferToArgonFromSwap { gateway_state, .. } |
			Self::MintingAuthorityActivated { gateway_state, .. } |
			Self::GlobalIssuanceCouncilRotated { gateway_state, .. } |
			Self::MintingAuthorityDeactivated { gateway_state, .. } |
			Self::TransferOutOfArgonFinalized { gateway_state, .. } |
			Self::TransferOutOfArgonCanceled { gateway_state, .. } => gateway_state,
		}
	}
}

/// One collateral participation row emitted by Ethereum when a transfer-out reaches finality.
pub(crate) struct GatewayMintingAuthorityCollateral<T: Config> {
	/// Authority signer that Ethereum treated as responsible for this finalized slice.
	pub signing_key: H160,
	/// Argon-denominated backing that was actually consumed by finalization.
	pub microgon_collateral: T::Balance,
	/// Argonot-denominated backing that was actually consumed by finalization.
	pub micronot_collateral: T::Balance,
}

pub(crate) enum GatewayActivityApplyError {
	Pause { failed_gateway_activity_nonce: GatewayActivityNonce, reason: GatewaySyncPauseReason },
	Reject(DispatchError),
}

/// Applied gateway state together with conservative owner-work units for weight reclamation.
pub(crate) type GatewayActivityApplyResult<T> =
	Result<(GatewayState<<T as Config>::Balance>, u32), GatewayActivityApplyError>;

/// Authenticated source-block activities, independent of the proof used to establish them.
pub(crate) struct GatewayActivityBlock<T: Config> {
	pub block_number: EthereumBlockNumber,
	pub activities: Vec<Result<DecodedGatewayActivity<T>, DispatchError>>,
}

pub(crate) struct GatewayActivityBlockOutcome<T: Config> {
	/// Owner-work units for requests, reservation rows and authority/council settlements.
	/// Each unit is conservatively charged as one maximum-size request cleanup.
	pub transfer_cleanup_operations: u32,
	pub latest_gateway_state: Option<GatewayState<T::Balance>>,
	pub pause: Option<GatewaySyncPause>,
}

impl From<DispatchError> for GatewayActivityApplyError {
	fn from(error: DispatchError) -> Self {
		Self::Reject(error)
	}
}

struct GatewayActivityContext<T: Config> {
	transfer_cleanup_operations: u32,
	source_chain: SourceChain,
	gateway_state: GatewayState<T::Balance>,
}

enum GatewayCirculationAdjustment<Balance> {
	DecreaseArgon(Balance),
	DecreaseArgonot(Balance),
	IncreaseArgon(Balance),
	IncreaseArgonot(Balance),
}

impl<T: Config> GatewayActivityContext<T> {
	fn new(
		source_chain: SourceChain,
		gateway_state: GatewayState<T::Balance>,
		expected_gateway_activity_nonce: GatewayActivityNonce,
	) -> Result<Self, DispatchError> {
		// A relayer can submit an authentic activity out of order. Reject that input without
		// pausing; only the canonical next activity can establish a business-state mismatch.
		ensure!(
			gateway_state.gateway_activity_nonce ==
				expected_gateway_activity_nonce.saturating_add(1),
			Error::<T>::UnexpectedGatewayActivityNonce,
		);
		Ok(Self { source_chain, gateway_state, transfer_cleanup_operations: 0 })
	}

	fn applied(self) -> (GatewayState<T::Balance>, u32) {
		(self.gateway_state, self.transfer_cleanup_operations)
	}

	fn pause(&self, reason: GatewaySyncPauseReason) -> GatewayActivityApplyError {
		GatewayActivityApplyError::Pause {
			failed_gateway_activity_nonce: self.gateway_state.gateway_activity_nonce,
			reason,
		}
	}

	fn pause_result<R>(
		&self,
		reason: GatewaySyncPauseReason,
	) -> Result<R, GatewayActivityApplyError> {
		Err(self.pause(reason))
	}

	fn ensure_local_approval_hash(
		&self,
		approval_hash: H256,
	) -> Result<(), GatewayActivityApplyError> {
		let Some(queue_entry) = CouncilApprovalQueueByDestinationChainAndNonce::<T>::get(
			self.source_chain,
			self.gateway_state.argon_approvals_nonce,
		) else {
			return Err(self.pause(GatewaySyncPauseReason::GatewayStateDrift));
		};

		if queue_entry.approval_hash != approval_hash {
			return Err(self.pause(GatewaySyncPauseReason::GatewayStateDrift));
		}

		Ok(())
	}

	fn gateway_circulation_matches_local_state(
		&self,
		adjustment: Option<GatewayCirculationAdjustment<T::Balance>>,
	) -> bool {
		let burn_account = Pallet::<T>::burn_account(self.source_chain);
		let pending_transfer_out_circulation =
			Pallet::<T>::pending_transfer_out_circulation(self.source_chain);
		let mut expected_argon_circulation = T::NativeCurrency::balance(&burn_account)
			.saturating_sub(pending_transfer_out_circulation.argon_circulation);
		let mut expected_argonot_circulation = T::OwnershipCurrency::balance(&burn_account)
			.saturating_sub(pending_transfer_out_circulation.argonot_circulation);

		if let Some(adjustment) = adjustment {
			match adjustment {
				GatewayCirculationAdjustment::DecreaseArgon(amount) => {
					if let Some(x) = expected_argon_circulation.checked_sub(&amount) {
						expected_argon_circulation = x
					} else {
						return false;
					}
				},
				GatewayCirculationAdjustment::DecreaseArgonot(amount) => {
					if let Some(x) = expected_argonot_circulation.checked_sub(&amount) {
						expected_argonot_circulation = x
					} else {
						return false;
					}
				},
				GatewayCirculationAdjustment::IncreaseArgon(amount) => {
					expected_argon_circulation = expected_argon_circulation.saturating_add(amount);
				},
				GatewayCirculationAdjustment::IncreaseArgonot(amount) => {
					expected_argonot_circulation =
						expected_argonot_circulation.saturating_add(amount);
				},
			}
		}

		self.gateway_state.argon_circulation == expected_argon_circulation &&
			self.gateway_state.argonot_circulation == expected_argonot_circulation
	}

	fn ensure_gateway_circulation_matches_local_state(
		&self,
		adjustment: Option<GatewayCirculationAdjustment<T::Balance>>,
	) -> Result<(), GatewayActivityApplyError> {
		if self.gateway_circulation_matches_local_state(adjustment) {
			return Ok(());
		}

		Err(self.pause(GatewaySyncPauseReason::GatewayStateDrift))
	}
}

impl<T: Config> Pallet<T> {
	pub(crate) fn apply_gateway_activity_block(
		source_chain: SourceChain,
		starting_nonce: GatewayActivityNonce,
		block: GatewayActivityBlock<T>,
	) -> Result<GatewayActivityBlockOutcome<T>, DispatchError> {
		let mut expected_nonce = starting_nonce;
		let mut outcome = GatewayActivityBlockOutcome {
			transfer_cleanup_operations: 0,
			latest_gateway_state: None,
			pause: None,
		};
		for activity in block.activities {
			match Self::apply_proved_gateway_activity(source_chain, expected_nonce, activity) {
				Ok((state, cleanup_operations)) => {
					outcome.transfer_cleanup_operations =
						outcome.transfer_cleanup_operations.saturating_add(cleanup_operations);
					expected_nonce = state.gateway_activity_nonce;
					outcome.latest_gateway_state = Some(state);
				},
				Err(GatewayActivityApplyError::Pause { failed_gateway_activity_nonce, reason }) => {
					outcome.pause = Some(GatewaySyncPause {
						last_good_gateway_activity_nonce: expected_nonce,
						failed_gateway_activity_nonce,
						reason,
					});
					return Ok(outcome);
				},
				Err(GatewayActivityApplyError::Reject(error)) => return Err(error),
			}
		}

		// Expiry follows the supplied activities, using their block rather than the proof anchor.
		match Self::expire_transfer_outs_through_block(source_chain, block.block_number) {
			Ok(cleanup_operations) => {
				outcome.transfer_cleanup_operations =
					outcome.transfer_cleanup_operations.saturating_add(cleanup_operations);
			},
			Err(reason) => {
				outcome.pause = Some(GatewaySyncPause {
					last_good_gateway_activity_nonce: expected_nonce,
					failed_gateway_activity_nonce: expected_nonce,
					reason,
				});
			},
		}
		Ok(outcome)
	}

	fn apply_proved_gateway_activity(
		source_chain: SourceChain,
		expected_nonce: GatewayActivityNonce,
		activity: Result<DecodedGatewayActivity<T>, DispatchError>,
	) -> GatewayActivityApplyResult<T> {
		// Receipt membership alone does not identify the next journal activity: admin logs have
		// no activity nonce. Reject decode failures without pausing. Subsequent activities must
		// still pass the contiguous-nonce check, so an unknown journal event cannot be skipped.
		let decoded_activity = activity.map_err(GatewayActivityApplyError::Reject)?;
		// A pause rolls back this activity without undoing earlier successful activities.
		with_storage_layer(|| {
			Self::apply_decoded_gateway_activity(source_chain, expected_nonce, decoded_activity)
		})
	}

	pub(crate) fn resolve_source_asset_kind(
		source_chain: SourceChain,
		gateway: &H160,
		token: &H160,
	) -> Result<AssetKind, DispatchError> {
		let config = ChainConfigBySourceChain::<T>::get(source_chain)
			.ok_or(Error::<T>::UnsupportedSource)?;

		match config {
			ChainConfig::Evm { gateway: active_gateway, argon_token, argonot_token, .. } => {
				ensure!(*gateway == active_gateway, Error::<T>::UnsupportedGateway);

				if *token == argon_token {
					return Ok(AssetKind::Argon);
				}
				if *token == argonot_token {
					return Ok(AssetKind::Argonot);
				}

				Err(Error::<T>::UnsupportedToken.into())
			},
		}
	}

	fn argon_account_id(bytes: [u8; 32]) -> T::AccountId {
		ArgonAccountId::new(bytes)
	}

	fn apply_transfer_to_argon_activity(
		context: GatewayActivityContext<T>,
		from: H160,
		asset: AssetKind,
		to: [u8; 32],
		amount: T::Balance,
	) -> GatewayActivityApplyResult<T> {
		let to = Self::argon_account_id(to);

		let transfer = TransferToArgonActivity::<T> {
			gateway_activity_nonce: context.gateway_state.gateway_activity_nonce,
			from,
			asset,
			to,
			amount,
		};

		if transfer.amount != T::Balance::default() {
			let mint_result = match transfer.asset {
				AssetKind::Argon => Self::mint_to::<T::NativeCurrency>(
					context.source_chain,
					transfer.amount,
					&transfer.to,
				),
				AssetKind::Argonot => Self::mint_to::<T::OwnershipCurrency>(
					context.source_chain,
					transfer.amount,
					&transfer.to,
				),
			};
			if let Err(error) = mint_result {
				if error == Error::<T>::InsufficientLiquidity.into() {
					return context.pause_result(GatewaySyncPauseReason::GatewayStateDrift);
				}
				return Err(error.into());
			}

			Self::record_transfer_in(&transfer.to, transfer.asset, transfer.amount);
			T::GatewayTransferObserver::on_transfer_in(
				&transfer.to,
				transfer.asset,
				transfer.amount,
			)?;
			if transfer.asset == AssetKind::Argon {
				T::OperationalAccountsHook::account_uniswap_argon_transfers_in_updated(
					&transfer.to,
				);
			}
		}
		Self::deposit_event(Event::TransferToArgonSettled {
			source_chain: context.source_chain,
			transfer,
		});
		Ok(context.applied())
	}

	fn apply_minting_authority_activation(
		mut context: GatewayActivityContext<T>,
		destination_signing_key: H160,
		microgon_collateral: T::Balance,
		micronot_collateral: T::Balance,
		coactivation_count: u32,
		shared_signature_count: u32,
		relayer_argon_account_id: [u8; 32],
	) -> GatewayActivityApplyResult<T> {
		context.transfer_cleanup_operations = 1;
		let relayer_argon_account_id = Self::argon_account_id(relayer_argon_account_id);
		let mut repayment_amount = T::Balance::default();
		let mut destination_chain = None;

		MintingAuthoritiesBySigner::<T>::try_mutate_exists(
			destination_signing_key,
			|authority| -> Result<(), GatewaySyncPauseReason> {
				let Some(authority) = authority.as_mut() else {
					return Err(GatewaySyncPauseReason::MintingAuthorityNotFound);
				};
				if authority.destination_chain != context.source_chain ||
					authority.destination_signing_key != destination_signing_key ||
					authority.gateway_remaining_microgon_collateral != microgon_collateral ||
					authority.gateway_remaining_micronot_collateral != micronot_collateral
				{
					return Err(GatewaySyncPauseReason::MintingAuthorityMismatch);
				}
				if authority.state != MintingAuthorityState::PendingActivation {
					return Err(GatewaySyncPauseReason::UnexpectedMintingAuthorityState);
				}

				destination_chain = Some(authority.destination_chain);
				let activation_base_repayment_quote = authority.activation_base_repayment_quote;
				let activation_signature_repayment_quote =
					authority.activation_signature_repayment_quote;
				let held_repayment_amount = activation_base_repayment_quote
					.saturating_add(activation_signature_repayment_quote);
				if held_repayment_amount != T::Balance::default() {
					let refund_amount;
					if authority.account_id == relayer_argon_account_id {
						repayment_amount = held_repayment_amount;
						refund_amount = T::Balance::default();
					} else {
						let actual_signature_repayment_quote = if shared_signature_count == 0 {
							T::Balance::default()
						} else {
							let pricing =
									MintingAuthorityActivationRepaymentPricingByDestinationChain::<T>::get(
										authority.destination_chain,
									)
									.ok_or(
										GatewaySyncPauseReason::MintingAuthorityActivationRepaymentMismatch,
									)?;
							let single_signature_repayment_quote =
								Self::minting_authority_activation_gas_repayment_due(
									&pricing,
									pricing.signature_gas_cost,
								)
								.map_err(|_| {
									GatewaySyncPauseReason::MintingAuthorityActivationRepaymentMismatch
								})?;
							single_signature_repayment_quote
								.saturating_mul(shared_signature_count.into())
						};
						let coactivation_count: u128 = coactivation_count.max(1).into();
						let shared_signature_repayment_quote = actual_signature_repayment_quote
							.into()
							.saturating_add(coactivation_count.saturating_sub(1))
							.saturating_div(coactivation_count);
						let requested_repayment_amount = activation_base_repayment_quote
							.saturating_add(shared_signature_repayment_quote.into());
						repayment_amount = requested_repayment_amount.min(held_repayment_amount);
						refund_amount = held_repayment_amount.saturating_sub(repayment_amount);
					}

					T::NativeCurrency::burn_held(
						&HoldReason::MintingAuthorityActivationRepayment.into(),
						&authority.account_id,
						held_repayment_amount,
						Precision::Exact,
						Fortitude::Force,
					)
					.map_err(|_| {
						GatewaySyncPauseReason::MintingAuthorityActivationRepaymentMismatch
					})?;

					if repayment_amount != T::Balance::default() &&
						T::NativeCurrency::mint_into(&relayer_argon_account_id, repayment_amount)
							.is_err()
					{
						repayment_amount = T::Balance::default();
					}
					if refund_amount != T::Balance::default() {
						let _ = T::NativeCurrency::mint_into(&authority.account_id, refund_amount);
					}
					if T::NativeCurrency::balance_on_hold(
						&HoldReason::MintingAuthorityActivationRepayment.into(),
						&authority.account_id,
					) == T::Balance::default()
					{
						let _ = frame_system::Pallet::<T>::dec_providers(&authority.account_id);
					}
				}
				authority.state = MintingAuthorityState::Active;
				Ok(())
			},
		)
		.map_err(|reason| context.pause(reason))?;

		Self::deposit_event(Event::MintingAuthorityActivationFinalized {
			source_chain: context.source_chain,
			destination_signing_key,
		});
		Self::deposit_event(Event::MintingAuthorityActivationCompleted {
			destination_chain: destination_chain
				.expect("mutated activation authority must expose destination chain"),
			destination_signing_key,
			relayer_argon_account_id,
			repayment_amount,
		});
		Ok(context.applied())
	}

	fn apply_minting_authority_deactivation(
		mut context: GatewayActivityContext<T>,
		destination_signing_key: H160,
		microgon_collateral: T::Balance,
		micronot_collateral: T::Balance,
	) -> GatewayActivityApplyResult<T> {
		context.transfer_cleanup_operations =
			Self::invalidate_all_transfer_reservations(destination_signing_key)
				.map_err(|reason| context.pause(reason))?
				.saturating_add(1);

		let mut authority_account_id = None;
		let mut local_microgon_collateral = T::Balance::default();
		let mut local_micronot_collateral = T::Balance::default();
		MintingAuthoritiesBySigner::<T>::try_mutate_exists(
			destination_signing_key,
			|maybe_authority| -> Result<(), GatewaySyncPauseReason> {
				let Some(authority) = maybe_authority.as_mut() else {
					return Err(GatewaySyncPauseReason::MintingAuthorityNotFound);
				};
				if authority.destination_chain != context.source_chain {
					return Err(GatewaySyncPauseReason::MintingAuthorityMismatch);
				}

				authority_account_id = Some(authority.account_id.clone());
				local_microgon_collateral = authority.gateway_remaining_microgon_collateral;
				local_micronot_collateral = authority.gateway_remaining_micronot_collateral;
				*maybe_authority = None;
				Ok(())
			},
		)
		.map_err(|reason| context.pause(reason))?;

		let burn_microgon_collateral = local_microgon_collateral
			.checked_sub(&microgon_collateral)
			.ok_or_else(|| context.pause(GatewaySyncPauseReason::MintingAuthorityMismatch))?;
		let burn_micronot_collateral = local_micronot_collateral
			.checked_sub(&micronot_collateral)
			.ok_or_else(|| context.pause(GatewaySyncPauseReason::MintingAuthorityMismatch))?;
		let authority_account_id =
			authority_account_id.expect("mutated authority must expose authority account");

		// The gateway's remaining collateral is canonical here. Any local excess means collateral
		// was consumed off-chain and must be burned before the proven remainder is released.
		Self::burn_minting_authority_collateral(
			authority_account_id.clone(),
			burn_microgon_collateral,
			burn_micronot_collateral,
		)
		.map_err(|_| context.pause(GatewaySyncPauseReason::GatewayStateDrift))?;
		Self::release_minting_authority_collateral(
			authority_account_id.clone(),
			microgon_collateral,
			micronot_collateral,
		)
		.map_err(|_| context.pause(GatewaySyncPauseReason::GatewayStateDrift))?;
		Self::deposit_event(Event::MintingAuthorityDeactivationFinalized {
			source_chain: context.source_chain,
			destination_signing_key,
		});
		Ok(context.applied())
	}

	fn apply_global_issuance_council_rotation(
		mut context: GatewayActivityContext<T>,
		council_hash: H256,
	) -> GatewayActivityApplyResult<T> {
		context.transfer_cleanup_operations = 1;
		let council = GlobalIssuanceCouncilByHash::<T>::get(council_hash)
			.ok_or_else(|| context.pause(GatewaySyncPauseReason::GlobalIssuanceCouncilNotFound))?;
		let prunable_council_hash = Self::roll_active_global_issuance_council(
			context.source_chain,
			council_hash,
			council.epoch_microgons_per_argonot,
		);
		Self::activate_global_issuance_council_signers(context.source_chain, &council);
		NextCouncilRotationFrameByDestinationChain::<T>::insert(
			context.source_chain,
			T::CurrentFrameId::get().saturating_add(T::CouncilRotationFrames::get()),
		);

		if let Some(prunable_council_hash) = prunable_council_hash {
			Self::prune_global_issuance_council_if_unreferenced(
				context.source_chain,
				prunable_council_hash,
			);
		}

		Ok(context.applied())
	}

	pub(crate) fn apply_decoded_gateway_activity(
		source_chain: SourceChain,
		expected_gateway_activity_nonce: GatewayActivityNonce,
		decoded_activity: DecodedGatewayActivity<T>,
	) -> GatewayActivityApplyResult<T> {
		let mut context = GatewayActivityContext::new(
			source_chain,
			decoded_activity.gateway_state().clone(),
			expected_gateway_activity_nonce,
		)
		.map_err(GatewayActivityApplyError::from)?;

		match decoded_activity {
			DecodedGatewayActivity::TransferToArgon {
				from, gateway, token, to, amount, ..
			} => {
				let asset = match Self::resolve_source_asset_kind(source_chain, &gateway, &token) {
					Ok(asset) => asset,
					Err(_) => return context.pause_result(GatewaySyncPauseReason::UnsupportedToken),
				};
				let transfer_adjustment = match asset {
					AssetKind::Argon => GatewayCirculationAdjustment::DecreaseArgon(amount),
					AssetKind::Argonot => GatewayCirculationAdjustment::DecreaseArgonot(amount),
				};
				context
					.ensure_gateway_circulation_matches_local_state(Some(transfer_adjustment))?;

				Self::apply_transfer_to_argon_activity(context, from, asset, to, amount)
			},
			DecodedGatewayActivity::TransferToArgonFromSwap {
				chain_id,
				buyer,
				gateway,
				token,
				to,
				amount,
				purchase,
				purchase_timestamp,
				..
			} => {
				if Self::resolve_source_asset_kind(source_chain, &gateway, &token) !=
					Ok(AssetKind::Argon)
				{
					return context.pause_result(GatewaySyncPauseReason::UnsupportedToken);
				}
				context.ensure_gateway_circulation_matches_local_state(Some(
					GatewayCirculationAdjustment::DecreaseArgon(amount),
				))?;
				let to = Self::argon_account_id(to);
				if let Err(error) = Self::mint_to::<T::NativeCurrency>(source_chain, amount, &to) {
					if error == Error::<T>::InsufficientLiquidity.into() {
						return context.pause_result(GatewaySyncPauseReason::GatewayStateDrift);
					}
					return Err(error.into());
				}
				let timestamp_millis = purchase_timestamp.checked_mul(1_000).ok_or_else(|| {
					GatewayActivityApplyError::Reject(Error::<T>::InvalidGatewayActivity.into())
				})?;
				let purchase_tick = T::TickProvider::ticker().tick_for_time(timestamp_millis);
				let mut repay_liquid_id = purchase.repay_liquid_id;
				if let Some(liquid_id) = repay_liquid_id {
					// An unauthorized sender can fund an ordinary buy, but cannot lock the
					// recipient's Liquid against close or ratchet.
					let authorization = LiquidRepayAuthorization { ethereum_sender: buyer };
					let authorized =
						match Signature::decode_all(&mut purchase.repay_signature.as_slice()) {
							Ok(signature) => authorization.verify(&signature, &to),
							Err(_) => false,
						};
					if !authorized {
						repay_liquid_id = None;
						Self::deposit_event(Event::LiquidRepaymentUnauthorized {
							source_chain,
							gateway_activity_nonce: context.gateway_state.gateway_activity_nonce,
							account: to.clone(),
							liquid_id,
						});
					}
				}

				let transferred_purchase = UniswapPurchase {
					gateway_activity_nonce: context.gateway_state.gateway_activity_nonce,
					repay_liquid_id,
					chain_id,
					pool_manager: purchase.pool_manager,
					pool_id: purchase.pool_id,
					usdc_token: purchase.usdc_token,
					usdc_spent: purchase.usdc_spent,
					principal: amount.into(),
					sqrt_price_before_x96: purchase.sqrt_price_before_x96,
					sqrt_price_after_x96: purchase.sqrt_price_after_x96,
					tick: purchase_tick,
				};
				// Failed admission must undo its holds and records while preserving delivery.
				let admission = with_storage_layer(|| {
					T::UniswapPurchaseProvider::record_transferred_purchase(
						&to,
						&transferred_purchase,
					)
				});
				if let Err(error) = admission {
					Self::deposit_event(Event::UniswapPurchaseAdmissionFailed {
						source_chain,
						gateway_activity_nonce: context.gateway_state.gateway_activity_nonce,
						account: to.clone(),
						error,
					});
				}
				if amount != T::Balance::default() {
					T::GatewayTransferObserver::on_transfer_in(&to, AssetKind::Argon, amount)?;
				}

				Self::deposit_event(Event::TransferToArgonFromSwapSettled {
					source_chain,
					purchase,
					purchase_tick,
					transfer: TransferToArgonActivity::<T> {
						gateway_activity_nonce: context.gateway_state.gateway_activity_nonce,
						from: buyer,
						asset: AssetKind::Argon,
						to,
						amount,
					},
				});
				Ok(context.applied())
			},
			DecodedGatewayActivity::MintingAuthorityActivated {
				destination_signing_key,
				microgon_collateral,
				micronot_collateral,
				coactivation_count,
				shared_signature_count,
				relayer_argon_account_id,
				approval_hash,
				..
			} => {
				context.ensure_gateway_circulation_matches_local_state(None)?;
				context.ensure_local_approval_hash(approval_hash)?;
				Self::apply_minting_authority_activation(
					context,
					destination_signing_key,
					microgon_collateral,
					micronot_collateral,
					coactivation_count,
					shared_signature_count,
					relayer_argon_account_id,
				)
			},
			DecodedGatewayActivity::GlobalIssuanceCouncilRotated {
				council_hash,
				approval_hash,
				..
			} => {
				context.ensure_gateway_circulation_matches_local_state(None)?;
				context.ensure_local_approval_hash(approval_hash)?;
				Self::apply_global_issuance_council_rotation(context, council_hash)
			},
			DecodedGatewayActivity::MintingAuthorityDeactivated {
				destination_signing_key,
				microgon_collateral,
				micronot_collateral,
				approval_hash,
				..
			} => {
				context.ensure_gateway_circulation_matches_local_state(None)?;
				context.ensure_local_approval_hash(approval_hash)?;
				Self::apply_minting_authority_deactivation(
					context,
					destination_signing_key,
					microgon_collateral,
					micronot_collateral,
				)
			},
			DecodedGatewayActivity::TransferOutOfArgonFinalized {
				transfer_id,
				asset,
				amount,
				minting_authority_collateral,
				..
			} => {
				let finalized_transfer = if let Some(transfer) =
					TransferOutById::<T>::get(transfer_id)
				{
					if transfer.asset != asset || transfer.amount != amount {
						return context.pause_result(GatewaySyncPauseReason::GatewayStateDrift);
					}
					Some(match transfer.asset {
						AssetKind::Argon =>
							GatewayCirculationAdjustment::IncreaseArgon(transfer.amount),
						AssetKind::Argonot =>
							GatewayCirculationAdjustment::IncreaseArgonot(transfer.amount),
					})
				} else {
					Some(match asset {
						AssetKind::Argon => GatewayCirculationAdjustment::IncreaseArgon(amount),
						AssetKind::Argonot => GatewayCirculationAdjustment::IncreaseArgonot(amount),
					})
				};
				context.ensure_gateway_circulation_matches_local_state(finalized_transfer)?;
				context.transfer_cleanup_operations = Self::finalize_transfer_out_from_gateway(
					context.source_chain,
					transfer_id,
					asset,
					amount,
					minting_authority_collateral,
				)
				.map_err(|reason| context.pause(reason))?;
				Ok(context.applied())
			},
			DecodedGatewayActivity::TransferOutOfArgonCanceled { transfer_id, .. } => {
				context.ensure_gateway_circulation_matches_local_state(None)?;
				context.transfer_cleanup_operations =
					Self::cancel_transfer_out_from_gateway(context.source_chain, transfer_id)
						.map_err(|reason| context.pause(reason))?;
				Ok(context.applied())
			},
		}
	}
}

#[cfg(test)]
mod test {
	use super::DecodedGatewayActivity;
	use crate::tests::*;
	use alloy_primitives::{B256, U160};
	use alloy_sol_types::{SolEvent, SolType};
	use argon_ethereum_contracts::minting_gateway::{
		GatewayActivityState as ContractGatewayActivityState, GlobalIssuanceCouncilRotated,
		MintingAuthorityActivated,
		MintingAuthorityCollateral as ContractMintingAuthorityCollateral,
		MintingAuthorityDeactivated, SwapPurchase,
		TransferOutOfArgonCanceled as ContractTransferOutOfArgonCanceled,
		TransferOutOfArgonFinalized as ContractTransferOutOfArgonFinalized,
		TransferToArgonFromSwapStarted, TransferToArgonStarted,
	};
	use argon_primitives::{
		bitcoin::LiquidId,
		ethereum::{
			EthereumCombinedReceiptProof, EthereumExecutionBlockProof, EthereumReceiptProofReceipt,
			LiquidRepayAuthorization,
		},
		CrosschainTransferProvider, EthereumLog, EthereumReceiptLog,
		GatewayTransferObserverWeightInfo, Signature, UniswapPurchase, MICROGONS_PER_ARGON,
	};
	use polkadot_sdk::{
		frame_support::{
			dispatch::GetDispatchInfo,
			traits::{OnFinalize, OnInitialize, UnfilteredDispatchable},
		},
		sp_core::{sr25519, Pair},
		sp_io::hashing::keccak_256,
	};

	const NATIVE_PURCHASE_CASES: [(&str, Option<LiquidId>); 2] = [
		(include_str!("../../../chains/ethereum/fixtures/uniswap-v4-purchase.json"), None),
		(
			include_str!("../../../chains/ethereum/fixtures/uniswap-v4-purchase-refund.json"),
			Some(1),
		),
	];

	#[test]
	fn successful_proofs_return_unused_cleanup_weight_to_the_block() {
		for (use_storage_proof, queued_approvals) in [
			(false, 0),
			(true, 0),
			(false, 3),
			(true, 3),
			(false, 100),
			(true, 100),
			(false, 101),
			(true, 101),
		] {
			new_test_ext().execute_with(|| {
				assert_ok!(CrosschainTransfer::set_chain_config(
					RuntimeOrigin::root(),
					SourceChain::Ethereum,
					chain_config()
				));
				if queued_approvals > 0 {
					configure_single_member_ethereum_council(
						account(9),
						1,
						1_000,
						&council_signing_pair(1),
					);
					let council_hash = ActiveGlobalIssuanceCouncilByDestinationChain::<Test>::get(
						SourceChain::Ethereum,
					)
					.unwrap();
					for nonce in 1..=queued_approvals {
						CouncilApprovalQueueByDestinationChainAndNonce::<Test>::insert(
							SourceChain::Ethereum,
							nonce as u64,
							CouncilApprovalQueueEntry::<Test> {
								approving_council_hash: council_hash,
								target: CouncilApprovalTargetId::MintingAuthorityActivation(h160(
									nonce as u8,
								)),
								target_payload_hash: H256::zero(),
								due_frame_id: 1,
								previous_approval_hash: H256::zero(),
								approval_hash: H256::zero(),
								approved_total_weight: 0,
								signatures: Default::default(),
							},
						);
					}
					NextCouncilApprovalQueueNonceByDestinationChain::<Test>::insert(
						SourceChain::Ethereum,
						queued_approvals as u64,
					);
				}

				let burn = CrosschainTransfer::burn_account(SourceChain::Ethereum);
				assert_ok!(Balances::mint_into(&burn, 1_000));
				let activity = argon_activity_log_with_circulation(account(2), 1, 100, 900, 0);
				let call = if use_storage_proof {
					crate::Call::<Test>::prove_gateway_activity_storage {
						source_chain: SourceChain::Ethereum,
						previous_gateway_activity_nonce: 0,
						proof: storage_proof(1, H256::zero(), vec![activity]),
					}
				} else {
					crate::Call::<Test>::prove_gateway_activity {
						source_chain: SourceChain::Ethereum,
						previous_gateway_activity_nonce: 0,
						proof_batch: proof_batch(vec![activity_logs(vec![activity])]),
					}
				};

				let info = call.get_dispatch_info();
				let previous_block_weight = System::block_weight().total();
				System::register_extra_weight_unchecked(info.call_weight, info.class);
				let post = call
					.dispatch_bypass_filter(RuntimeOrigin::signed(account(1)))
					.expect("valid incoming proof");
				assert_eq!(Balances::balance(&account(2)), 100);
				assert_eq!(Balances::balance(&burn), 900);
				assert_eq!(post.pays_fee, Pays::No);
				let used = post.actual_weight.expect("successful proof reports its actual weight");
				let unused_cleanup = crate::weights::pending_transfer_cleanup::<Test>(100)
					.saturating_sub(crate::weights::pending_transfer_cleanup::<Test>(
						queued_approvals,
					));
				assert_eq!(used, info.call_weight.saturating_sub(unused_cleanup));
				assert_ok!(System::reclaim_weight(&info, &post));
				assert_eq!(
					System::block_weight().total(),
					previous_block_weight.saturating_add(used)
				);
			});
		}
	}

	#[test]
	fn failed_purchase_admission_preserves_delivery_and_does_not_block_later_activity() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			CurrentTick::set(100);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config()
			));
			let burn = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn, 200_000_000));
			let owner_pair = sr25519::Pair::from_seed(&[2; 32]);
			let owner = TestAccountId::from(owner_pair.public());
			let log = purchase_activity_log(owner.clone(), 1, 100_000_000, 100_000_000, 60);
			let mut event = TransferToArgonFromSwapStarted::decode_raw_log_validate(
				log.topics.iter().map(|topic| topic.0),
				&log.data,
			)
			.unwrap();
			event.purchase.repayLiquidId = 42;
			event.purchase.repaySignature =
				Signature::from(owner_pair.sign(
					&LiquidRepayAuthorization { ethereum_sender: h160(0x11) }.signing_payload(),
				))
				.encode()
				.into();
			let log = EthereumLog { data: event.encode_data().try_into().unwrap(), ..log };
			let proof = proof_batch(vec![activity_logs(vec![
				log,
				argon_activity_log_with_circulation(account(3), 2, 100_000_000, 0, 0),
			])]);

			RejectPurchaseAdmission::set(true);
			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof.clone()
			));
			assert_eq!(Balances::balance(&burn), 0);
			assert_eq!(Balances::balance(&owner), 100_000_000);
			assert_eq!(Balances::balance(&account(3)), 100_000_000);
			assert!(RecordedPurchases::get().is_empty());
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.unwrap()
					.gateway_activity_nonce,
				2
			);
			assert!(!GatewaySyncPauseBySourceChain::<Test>::contains_key(SourceChain::Ethereum));
			System::assert_has_event(
				Event::<Test>::UniswapPurchaseAdmissionFailed {
					source_chain: SourceChain::Ethereum,
					gateway_activity_nonce: 1,
					account: owner.clone(),
					error: TokenError::FundsUnavailable.into(),
				}
				.into(),
			);

			// Clearing the cause does not let this purchase be admitted later or paid twice.
			RejectPurchaseAdmission::set(false);
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					0,
					proof
				),
				Error::<Test>::UnexpectedPreviousGatewayActivityNonce
			);
			assert!(RecordedPurchases::get().is_empty());
			assert_eq!(Balances::balance(&owner), 100_000_000);
			assert_eq!(
				ReceivedTransfers::get(),
				vec![
					(owner, AssetKind::Argon, 100_000_000),
					(account(3), AssetKind::Argon, 100_000_000),
				]
			);
		});
	}

	#[test]
	fn minimum_inbound_transfers_fund_a_new_account_in_both_currencies() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			ExistentialDeposit::set(10_000);
			OwnershipExistentialDeposit::set(10_000);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config()
			));
			let burn = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn, 30_000));
			assert_ok!(Ownership::mint_into(&burn, 30_000));
			let issuance = (Balances::total_issuance(), Ownership::total_issuance());
			let recipient = account(2);
			assert_eq!(System::providers(&recipient), 0);
			let logs = vec![
				transfer_to_argon_started_log(
					h160(0x21),
					h160(0x11),
					h160(0x31),
					10_000,
					recipient.clone().into(),
					1,
					0,
					20_000,
					30_000,
				),
				transfer_to_argon_started_log(
					h160(0x21),
					h160(0x11),
					h160(0x32),
					10_000,
					recipient.clone().into(),
					2,
					0,
					20_000,
					20_000,
				),
			];
			let proof = proof_batch(vec![activity_logs(logs)]);
			RejectTransferIn::set(true);
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					0,
					proof.clone()
				),
				DispatchError::Other("investment accounting unavailable")
			);
			assert_eq!(Balances::balance(&recipient), 0);
			assert_eq!(Balances::balance(&burn), 30_000);
			RejectTransferIn::set(false);
			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof
			));
			assert_eq!(
				(Balances::balance(&recipient), Ownership::balance(&recipient)),
				(10_000, 10_000)
			);
			assert_eq!((Balances::balance(&burn), Ownership::balance(&burn)), (20_000, 20_000));
			assert_eq!((Balances::total_issuance(), Ownership::total_issuance()), issuance);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.unwrap()
					.gateway_activity_nonce,
				2
			);
			assert!(!GatewaySyncPauseBySourceChain::<Test>::contains_key(SourceChain::Ethereum));
		});
	}

	#[test]
	fn cancellation_and_expiry_refund_the_minimum_transfer_before_releasing_its_tip() {
		for (asset, expire) in [
			(AssetKind::Argon, false),
			(AssetKind::Argon, true),
			(AssetKind::Argonot, false),
			(AssetKind::Argonot, true),
		] {
			let amount = 10_000;
			new_test_ext().execute_with(|| {
				System::set_block_number(1);
				ExistentialDeposit::set(10_000);
				OwnershipExistentialDeposit::set(10_000);
				configure_single_member_ethereum_council(
					account(10),
					1,
					20_000,
					&council_signing_pair(20),
				);
				let burn = CrosschainTransfer::burn_account(SourceChain::Ethereum);
				assert_ok!(Balances::mint_into(&burn, 30_000));
				assert_ok!(Ownership::mint_into(&burn, 30_000));
				let user = account(2);
				assert_ok!(Balances::mint_into(&user, 30_000));
				assert_ok!(Ownership::mint_into(&user, 30_000));
				assert_ok!(CrosschainTransfer::transfer_out(
					RuntimeOrigin::signed(user.clone()),
					SourceChain::Ethereum,
					asset,
					h160(0x71),
					amount
				));
				let transfer_id = transfer_out_id(&user, 1);
				let request = TransferOutById::<Test>::get(transfer_id).unwrap();
				assert_ok!(Balances::transfer(
					&user,
					&account(1),
					Balances::balance(&user),
					Preservation::Expendable
				));
				assert_ok!(Ownership::transfer(
					&user,
					&account(1),
					Ownership::balance(&user),
					Preservation::Expendable
				));
				assert_eq!(Balances::balance(&user), 0);
				assert_eq!(Ownership::balance(&user), 0);
				let issuance = (Balances::total_issuance(), Ownership::total_issuance());
				let proof = if expire {
					proof_batch_at_block(
						request.valid_until_ethereum_block + 1,
						vec![activity_logs(vec![argon_activity_log(account(3), 1, 0)])],
					)
				} else {
					proof_batch(vec![activity_logs(vec![transfer_out_of_argon_canceled_log(
						transfer_id,
						1,
						0,
					)])])
				};
				assert_ok!(CrosschainTransfer::prove_gateway_activity(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					0,
					proof
				));
				assert!(!GatewaySyncPauseBySourceChain::<Test>::contains_key(
					SourceChain::Ethereum
				));
				assert!(!TransferOutById::<Test>::contains_key(transfer_id));
				assert_eq!(Balances::balance(&burn), 30_000);
				assert_eq!(Ownership::balance(&burn), 30_000);
				let refunded = amount + request.minting_authority_tip;
				let expected = match asset {
					AssetKind::Argon => (refunded, 0),
					AssetKind::Argonot => (0, refunded),
				};
				assert_eq!((Balances::balance(&user), Ownership::balance(&user)), expected);
				assert_eq!(
					Balances::balance_on_hold(
						&HoldReason::TransferOutMintingAuthorityTip.into(),
						&user
					),
					0
				);
				assert_eq!(
					Ownership::balance_on_hold(
						&HoldReason::TransferOutMintingAuthorityTip.into(),
						&user
					),
					0
				);
				assert_eq!((Balances::total_issuance(), Ownership::total_issuance()), issuance);
				assert_eq!(System::providers(&user), 1);
				assert_eq!(
					GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
						.unwrap()
						.gateway_activity_nonce,
					1
				);
				System::assert_has_event(
					Event::<Test>::TransferOutCanceled {
						source_chain: SourceChain::Ethereum,
						transfer_id,
					}
					.into(),
				);
			});
		}
	}

	#[test]
	fn purchases_keep_evidence_and_source_time_without_operational_credit() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			CurrentTick::set(999);
			CurrentTicker::set(argon_primitives::tick::Ticker::new(10_000, 2));
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config()
			));
			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn_account, 10_000));
			let recipient = account(2);
			let mut proof = proof_batch(vec![
				activity_logs(vec![
					purchase_activity_log(recipient.clone(), 1, 1_000, 9_000, 60),
					argon_activity_log_with_circulation(recipient.clone(), 2, 250, 8_750, 0),
				]),
				activity_logs(vec![purchase_activity_log(recipient.clone(), 3, 500, 8_250, 71)]),
			]);
			proof.blocks[0].target_block_number = 10;
			proof.blocks[1].target_block_number = 11;
			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof
			));
			assert_eq!(Balances::balance(&recipient), 1_750);
			assert_eq!(Balances::balance(&burn_account), 8_250);
			let transfers = TransferTotalsByAccount::<Test>::get(&recipient);
			assert_eq!(transfers.microgons_in, 250);
			assert_eq!(transfers.argon_transfers_in_count, 1);
			assert_eq!(ArgonFlowUpdates::get(), vec![(recipient.clone(), 250)]);
			assert_eq!(
				ReceivedTransfers::get(),
				vec![
					(recipient.clone(), AssetKind::Argon, 1_000),
					(recipient.clone(), AssetKind::Argon, 250),
					(recipient.clone(), AssetKind::Argon, 500),
				]
			);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.unwrap()
					.gateway_activity_nonce,
				3
			);
			let purchases: Vec<_> = System::events()
				.into_iter()
				.filter_map(|record| {
					if let RuntimeEvent::CrosschainTransfer(
						Event::TransferToArgonFromSwapSettled {
							transfer,
							purchase,
							purchase_tick,
							..
						},
					) = record.event
					{
						Some((transfer, purchase, purchase_tick))
					} else {
						None
					}
				})
				.collect();
			assert_eq!(purchases.len(), 2);
			for ((transfer, purchase, tick), (amount, expected_tick)) in
				purchases.into_iter().zip([(1_000u128, 6u64), (500, 7)])
			{
				assert_eq!(tick, expected_tick);
				assert_eq!(transfer.amount, amount);
				assert_eq!(purchase.usdc_token, h160(0x41));
				assert_eq!(purchase.usdc_spent, U256::from(amount));
				assert_eq!(purchase.argon_bought, U256::from(amount * 1_000_000_000_000u128));
				assert_eq!(purchase.pool_manager, h160(0x51));
				assert_eq!(purchase.pool_id, H256::repeat_byte(0x61));
				assert_eq!(purchase.sqrt_price_before_x96, U256::from(100));
				assert_eq!(purchase.sqrt_price_after_x96, U256::from(101));
			}
		});
	}

	#[test]
	fn purchase_circulation_drift_pauses_and_can_retry_without_double_credit() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config()
			));
			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn_account, 10_000));
			let recipient = account(2);
			let proof = proof_batch(vec![activity_logs(vec![purchase_activity_log(
				recipient.clone(),
				1,
				1_000,
				8_000,
				60,
			)])]);
			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof.clone()
			));
			assert_eq!(Balances::balance(&recipient), 0);
			assert_eq!(GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum), None);
			assert_eq!(
				GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum)
					.unwrap()
					.reason,
				GatewaySyncPauseReason::GatewayStateDrift
			);
			assert_ok!(Balances::burn_from(
				&burn_account,
				1_000,
				Preservation::Expendable,
				Precision::Exact,
				Fortitude::Force
			));
			assert_ok!(CrosschainTransfer::unpause_gateway(
				RuntimeOrigin::root(),
				SourceChain::Ethereum
			));
			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof
			));
			assert_eq!(Balances::balance(&recipient), 1_000);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(&recipient),
				AccountTransferTotals::default()
			);
			assert!(ArgonFlowUpdates::get().is_empty());
		});
	}

	#[test]
	fn native_purchase_logs_reconstruct_the_actual_gateway_storage_root() {
		assert_eq!(
			<<TransferToArgonFromSwapStarted as SolEvent>::DataTuple<'_> as SolType>::ENCODED_SIZE,
			None
		);
		for (source, expected_repay_liquid_id) in NATIVE_PURCHASE_CASES {
			let fixture: serde_json::Value = serde_json::from_str(source).unwrap();
			let native_log: alloy_primitives::Log =
				serde_json::from_value(fixture["eventLog"].clone()).unwrap();
			let event = TransferToArgonFromSwapStarted::decode_raw_log_validate(
				native_log.topics().iter().copied(),
				&native_log.data.data,
			)
			.unwrap();
			let log = EthereumLog {
				address: H160::from_slice(native_log.address.as_slice()),
				topics: native_log
					.topics()
					.iter()
					.map(|topic| H256::from_slice(topic.as_slice()))
					.collect::<Vec<_>>()
					.try_into()
					.unwrap(),
				data: native_log.data.data.to_vec().try_into().unwrap(),
			};
			let config = ChainConfig::Evm {
				chain_id: fixture["chainId"].as_str().unwrap().parse().unwrap(),
				gateway: log.address,
				argon_token: H160::from_slice(event.token.as_slice()),
				argonot_token: h160(0x32),
			};
			let mut truncated = log.clone();
			// Remove a whole ABI word, including signature data rather than just its padding.
			truncated.data.truncate(log.data.len().saturating_sub(32));
			assert_eq!(
				CrosschainTransfer::decode_evm_gateway_activity(&config, &truncated).err(),
				Some(Error::<Test>::InvalidGatewayActivity.into())
			);
			let mut invalid_offset = log.clone();
			invalid_offset.data[0] = u8::MAX;
			assert_eq!(
				CrosschainTransfer::decode_evm_gateway_activity(&config, &invalid_offset).err(),
				Some(Error::<Test>::InvalidGatewayActivity.into())
			);
			let activity = CrosschainTransfer::decode_evm_gateway_activity(&config, &log).unwrap();
			let DecodedGatewayActivity::TransferToArgonFromSwap { purchase, .. } = &activity else {
				panic!("Expected a purchase activity");
			};
			assert_eq!(purchase.repay_liquid_id, expected_repay_liquid_id);
			let seed: B256 = fixture["activityRootSeed"].as_str().unwrap().parse().unwrap();
			let expected: B256 = fixture["activityRoot"].as_str().unwrap().parse().unwrap();
			assert_eq!(
				ethereum_contracts::append_activity_root(
					seed,
					B256::from(activity.leaf_hash(&config).0)
				),
				expected
			);
		}
	}

	#[test]
	fn storage_purchase_metadata_is_committed_and_tampering_cannot_credit_funds() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			CurrentTick::set(999);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config()
			));
			let owner = sr25519::Pair::from_seed(&[2; 32]);
			let recipient = TestAccountId::from(owner.public());
			let burn = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn, 10_000));
			let log = purchase_activity_log(recipient.clone(), 1, 1_000, 9_000, 60);
			let mut event = TransferToArgonFromSwapStarted::decode_raw_log_validate(
				log.topics.iter().map(|t| t.0),
				&log.data,
			)
			.unwrap();
			event.purchase.repayLiquidId = 1;
			event.purchase.repaySignature =
				Signature::from(owner.sign(
					&LiquidRepayAuthorization { ethereum_sender: h160(0x11) }.signing_payload(),
				))
				.encode()
				.into();
			let log = EthereumLog { data: event.encode_data().try_into().unwrap(), ..log };
			let proof = storage_proof(10, H256::zero(), vec![log.clone()]);

			let mut changed_timestamp = event.clone();
			changed_timestamp.purchase.timestamp += 1;
			let mut changed_liquid = event.clone();
			changed_liquid.purchase.repayLiquidId += 1;
			let mut changed_authorization = event.clone();
			changed_authorization.purchase.repaySignature = Default::default();

			// The source commitment covers the repayment selection and owner authorization.
			for forged_event in [changed_timestamp, changed_liquid, changed_authorization] {
				let forged_log = EthereumLog {
					data: forged_event.encode_data().try_into().unwrap(),
					..log.clone()
				};
				let mut forged = proof.clone();
				forged.activity_logs = vec![forged_log].try_into().unwrap();
				assert_noop!(
					CrosschainTransfer::prove_gateway_activity_storage(
						RuntimeOrigin::signed(account(1)),
						SourceChain::Ethereum,
						0,
						forged
					),
					Error::<Test>::InvalidProof
				);
				assert!(RecordedPurchases::get().is_empty());
			}
			assert_eq!(Balances::balance(&recipient), 0);
			assert_ok!(CrosschainTransfer::prove_gateway_activity_storage(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof.clone()
			));
			assert_eq!(Balances::balance(&recipient), 1_000);
			assert_eq!(
				RecordedPurchases::get(),
				vec![(
					recipient.clone(),
					UniswapPurchase {
						gateway_activity_nonce: 1,
						repay_liquid_id: Some(1),
						chain_id: 1,
						pool_manager: h160(0x51),
						pool_id: H256::repeat_byte(0x61),
						usdc_token: h160(0x41),
						usdc_spent: U256::from(1_000),
						principal: 1_000,
						sqrt_price_before_x96: U256::from(100),
						sqrt_price_after_x96: U256::from(101),
						tick: 60,
					}
				)]
			);
			assert!(System::events().iter().any(|record| matches!(
				&record.event,
				RuntimeEvent::CrosschainTransfer(Event::TransferToArgonFromSwapSettled {
					purchase_tick: 60,
					..
				})
			)));
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity_storage(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					0,
					proof
				),
				Error::<Test>::UnexpectedPreviousGatewayActivityNonce
			);
			assert_eq!(Balances::balance(&recipient), 1_000);
			assert_eq!(RecordedPurchases::get().len(), 1);
		});
	}

	#[test]
	fn repayment_sender_authorization_does_not_block_delivery_or_later_admission() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			CurrentTick::set(999);
			LatestExecutionBlockTimestamp::set(Some(60_000));
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config()
			));

			let owner = sr25519::Pair::from_seed(&[2; 32]);
			let recipient = TestAccountId::from(owner.public());
			let sender = h160(0x11);
			let message = LiquidRepayAuthorization { ethereum_sender: sender }.signing_payload();
			let signature = Signature::from(owner.sign(&message)).encode();
			let other_recipient = account(99);
			let amount = 100 * MICROGONS_PER_ARGON;
			let burn = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn, 10 * amount));

			// The same authorization works for later buys by that wallet, including another Liquid.
			let purchases = [
				(recipient.clone(), sender, signature.clone()),
				(recipient.clone(), sender, Vec::new()),
				(recipient.clone(), sender, vec![0xff; 66]),
				(recipient.clone(), h160(0x12), signature.clone()),
				(other_recipient.clone(), sender, signature.clone()),
				(recipient.clone(), sender, signature),
			];
			let logs = purchases
				.into_iter()
				.enumerate()
				.map(|(index, (to, buyer, signature))| {
					let nonce = index as u64 + 1;
					let log = purchase_activity_log(
						to,
						nonce,
						amount,
						(10 - u128::from(nonce)) * amount,
						60,
					);
					let mut event = TransferToArgonFromSwapStarted::decode_raw_log_validate(
						log.topics.iter().map(|topic| topic.0),
						&log.data,
					)
					.unwrap();
					event.purchase.buyer = buyer.0.into();
					event.purchase.repayLiquidId = nonce;
					event.purchase.repaySignature = signature.into();
					EthereumLog { data: event.encode_data().try_into().unwrap(), ..log }
				})
				.collect();

			assert_ok!(CrosschainTransfer::prove_gateway_activity_storage(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				storage_proof(10, H256::zero(), logs)
			));
			assert_eq!(Balances::balance(&recipient), 5 * amount);
			assert_eq!(Balances::balance(&other_recipient), amount);
			assert_eq!(Balances::balance(&burn), 4 * amount);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.unwrap()
					.gateway_activity_nonce,
				6
			);
			assert_eq!(
				RecordedPurchases::get()
					.iter()
					.map(|(_, buy)| (buy.gateway_activity_nonce, buy.repay_liquid_id))
					.collect::<Vec<_>>(),
				vec![(1, Some(1)), (2, None), (3, None), (4, None), (5, None), (6, Some(6)),]
			);
			assert!(!System::events().iter().any(|record| matches!(
				record.event,
				RuntimeEvent::CrosschainTransfer(Event::UniswapPurchaseAdmissionFailed { .. })
			)));
			let unauthorized = System::events()
				.into_iter()
				.filter_map(|record| match record.event {
					RuntimeEvent::CrosschainTransfer(Event::LiquidRepaymentUnauthorized {
						gateway_activity_nonce,
						..
					}) => Some(gateway_activity_nonce),
					_ => None,
				})
				.collect::<Vec<_>>();
			assert_eq!(unauthorized, vec![2, 3, 4, 5]);
		});
	}

	fn purchase_activity_log(
		recipient: TestAccountId,
		nonce: u64,
		amount: Balance,
		circulation: Balance,
		timestamp: u64,
	) -> EthereumLog {
		use alloy_primitives::U256;

		let event = TransferToArgonFromSwapStarted {
			purchase: SwapPurchase {
				repayLiquidId: 0,
				repaySignature: Default::default(),
				timestamp,
				buyer: [0x11; 20].into(),
				argonAccountId: destination_bytes(&recipient).into(),
				usdcToken: [0x41; 20].into(),
				usdcSpent: U256::from(amount),
				argonBought: U256::from(amount * 1_000_000_000_000u128),
				poolManager: [0x51; 20].into(),
				poolId: [0x61; 32].into(),
				sqrtPriceBeforeX96: U160::from(100),
				sqrtPriceAfterX96: U160::from(101),
			},
			token: [0x31; 20].into(),
			amount,
			gatewayState: ContractGatewayActivityState {
				gatewayActivityNonce: nonce,
				argonApprovalsNonce: 0,
				argonCirculation: circulation,
				argonotCirculation: 0,
			},
		};
		EthereumLog {
			address: h160(0x21),
			topics: vec![H256::from_slice(
				TransferToArgonFromSwapStarted::SIGNATURE_HASH.as_slice(),
			)]
			.try_into()
			.unwrap(),
			data: event.encode_data().try_into().unwrap(),
		}
	}

	#[test]
	fn receipt_proofs_split_one_ethereum_block_across_argon_blocks_without_replays() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config()
			));
			let burn = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn, 10_000));
			let recipient = account(2);
			let ethereum_block_number = 10;
			let activity_count = u64::from(ethereum_contracts::MAX_GATEWAY_ACTIVITIES_PER_BLOCK);
			let activities_per_receipt = MaxActivitiesPerReceiptProof::get() as usize;
			let activities_per_submission =
				activities_per_receipt * MaxReceiptProofsPerExtrinsic::get() as usize;
			let logs = (1..=activity_count)
				.map(|nonce| {
					argon_activity_log_with_circulation(
						recipient.clone(),
						nonce,
						1,
						10_000 - u128::from(nonce),
						0,
					)
				})
				.collect::<Vec<_>>();
			assert!(logs.len() > activities_per_submission);
			let payloads = logs
				.chunks(activities_per_submission)
				.map(|logs| {
					proof_batch_at_block(
						ethereum_block_number,
						logs.chunks(activities_per_receipt)
							.map(|logs| activity_logs(logs.to_vec()))
							.collect(),
					)
				})
				.collect::<Vec<_>>();
			assert_eq!(payloads.len(), 2);

			let mut previous_nonce = 0;
			for (index, payload) in payloads.into_iter().enumerate() {
				assert_eq!(System::block_number(), index as u64 + 1);
				assert!(payload
					.blocks
					.iter()
					.all(|block| block.target_block_number == ethereum_block_number));
				let submitted_activities =
					payload.blocks.iter().map(|block| block.receipt_logs.len()).sum::<usize>();
				let expected_nonce = previous_nonce + submitted_activities as u64;
				assert_ok!(CrosschainTransfer::prove_gateway_activity(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					previous_nonce,
					payload.clone()
				));
				assert_eq!(
					GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
						.unwrap()
						.gateway_activity_nonce,
					expected_nonce
				);
				assert_eq!(Balances::balance(&recipient), u128::from(expected_nonce));
				assert_eq!(Balances::balance(&burn), 10_000 - u128::from(expected_nonce));
				let totals = TransferTotalsByAccount::<Test>::get(&recipient);
				assert_eq!(totals.microgons_in, u128::from(expected_nonce));
				assert_eq!(u64::from(totals.argon_transfers_in_count), expected_nonce);
				let expected_updates = (1..=expected_nonce)
					.map(|nonce| (recipient.clone(), u128::from(nonce)))
					.collect::<Vec<_>>();
				assert_eq!(ArgonFlowUpdates::get(), expected_updates);

				advance_argon_block();
				assert_noop!(
					CrosschainTransfer::prove_gateway_activity(
						RuntimeOrigin::signed(account(1)),
						SourceChain::Ethereum,
						previous_nonce,
						payload.clone()
					),
					Error::<Test>::UnexpectedPreviousGatewayActivityNonce
				);
				// Updating the submitted cursor must not make an old chunk payable again.
				assert_noop!(
					CrosschainTransfer::prove_gateway_activity(
						RuntimeOrigin::signed(account(1)),
						SourceChain::Ethereum,
						expected_nonce,
						payload
					),
					Error::<Test>::UnexpectedGatewayActivityNonce
				);
				assert_eq!(Balances::balance(&recipient), u128::from(expected_nonce));
				assert_eq!(Balances::balance(&burn), 10_000 - u128::from(expected_nonce));
				assert_eq!(TransferTotalsByAccount::<Test>::get(&recipient), totals);
				assert_eq!(ArgonFlowUpdates::get(), expected_updates);
				assert!(System::events().is_empty());
				previous_nonce = expected_nonce;
			}
			assert_eq!(System::block_number(), 3);
			assert_eq!(previous_nonce, activity_count);
		});
	}

	#[test]
	fn receipt_then_storage_resumes_the_same_ethereum_block_in_later_argon_blocks() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config()
			));
			let burn = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn, 10_000));
			let recipient = account(2);
			let first = argon_activity_log_with_circulation(recipient.clone(), 1, 100, 9_900, 0);
			let second = purchase_activity_log(recipient.clone(), 2, 200, 9_700, 71);
			let proof = storage_proof(10, H256::repeat_byte(7), vec![first.clone(), second]);

			// An upgraded chain can already be midway through a locator via receipt proofs.
			let receipt_batch = proof_batch_at_block(10, vec![activity_logs(vec![first])]);
			let call = Call::<Test>::prove_gateway_activity {
				source_chain: SourceChain::Ethereum,
				previous_gateway_activity_nonce: 0,
				proof_batch: receipt_batch.clone(),
			};
			let mut original_encoding = vec![8];
			original_encoding.extend(
				(SourceChain::Ethereum, codec::Compact(0u64), receipt_batch.clone()).encode(),
			);
			assert_eq!(call.encode(), original_encoding);
			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				receipt_batch
			));
			assert_eq!(Balances::balance(&recipient), 100);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.unwrap()
					.gateway_activity_nonce,
				1
			);
			advance_argon_block();
			assert_eq!(System::block_number(), 2);
			assert_ok!(CrosschainTransfer::prove_gateway_activity_storage(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				1,
				proof.clone()
			));
			assert_eq!(Balances::balance(&recipient), 300);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(&recipient).argon_transfers_in_count,
				1
			);
			assert_eq!(ArgonFlowUpdates::get(), vec![(recipient.clone(), 100)]);

			advance_argon_block();
			assert_eq!(System::block_number(), 3);
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity_storage(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					1,
					proof.clone()
				),
				Error::<Test>::UnexpectedPreviousGatewayActivityNonce
			);
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity_storage(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					2,
					proof
				),
				Error::<Test>::InvalidProof
			);
			let third = argon_activity_log(recipient.clone(), 3, 300);
			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				2,
				proof_batch(vec![activity_logs(vec![third])])
			));
			let fourth = storage_proof(
				11,
				H256::repeat_byte(8),
				vec![argon_activity_log(recipient.clone(), 4, 400)],
			);
			assert_ok!(CrosschainTransfer::prove_gateway_activity_storage(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				3,
				fourth
			));
			assert_eq!(Balances::balance(&recipient), 1_000);
			assert_eq!(Balances::balance(&burn), 9_000);
			let totals = TransferTotalsByAccount::<Test>::get(&recipient);
			assert_eq!(totals.argon_transfers_in_count, 3);
			assert_eq!(totals.microgons_in, 800);
			assert_eq!(
				ArgonFlowUpdates::get(),
				vec![(recipient.clone(), 100), (recipient.clone(), 400), (recipient.clone(), 800)]
			);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.unwrap()
					.gateway_activity_nonce,
				4
			);
		});
	}

	#[test]
	fn storage_proofs_authenticate_the_consumed_prefix_and_seed_before_writing() {
		new_test_ext().execute_with(|| {
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config()
			));
			assert_ok!(Balances::mint_into(
				&CrosschainTransfer::burn_account(SourceChain::Ethereum),
				10_000
			));
			let first = argon_activity_log_with_circulation(account(2), 1, 100, 9_900, 0);
			let second = argon_activity_log_with_circulation(account(2), 2, 200, 9_700, 0);
			let proof = storage_proof(10, H256::repeat_byte(7), vec![first.clone(), second]);
			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![first])])
			));
			let mut bad_prefix = proof.clone();
			let mut bad_logs = proof.activity_logs.to_vec();
			bad_logs[0] = argon_activity_log_with_circulation(account(3), 1, 100, 9_900, 0);
			bad_prefix.activity_logs = bad_logs.try_into().unwrap();
			let mut bad_seed = proof.clone();
			bad_seed.activity_root_seed = H256::zero();
			let mut omitted_prefix = proof.clone();
			omitted_prefix.activity_logs = proof.activity_logs[1..].to_vec().try_into().unwrap();
			let mut overflowing_range = proof.clone();
			overflowing_range.storage_proof.slots[0].value =
				CrosschainTransfer::gateway_activity_locator_range_slot_value(10, 0, u64::MAX);
			let mut wrong_slots = proof.clone();
			wrong_slots.storage_proof.slots.as_mut().swap(0, 1);
			let gap = storage_proof(11, H256::zero(), vec![argon_activity_log(account(2), 3, 100)]);
			for invalid in
				[bad_prefix, bad_seed, omitted_prefix, overflowing_range, wrong_slots, gap]
			{
				assert_noop!(
					CrosschainTransfer::prove_gateway_activity_storage(
						RuntimeOrigin::signed(account(1)),
						SourceChain::Ethereum,
						1,
						invalid
					),
					Error::<Test>::InvalidProof
				);
			}
			ProofVerificationAllowed::set(false);
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity_storage(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					1,
					proof
				),
				Error::<Test>::InvalidProof
			);
			assert_eq!(Balances::balance(&account(2)), 100);
			assert_eq!(Balances::balance(&account(3)), 0);
		});
	}

	#[test]
	fn storage_proofs_resume_a_paused_ethereum_block_in_a_later_argon_block() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			let operator = account(40);
			let relayer = account(41);
			let council_pair = council_signing_pair(11);
			let authority_pair = council_signing_pair(12);
			let signing_key = council_signer(&authority_pair);
			configure_single_member_ethereum_council(operator.clone(), 13, 10_000, &council_pair);
			assert_ok!(Balances::mint_into(&operator, 10_000));
			assert_ok!(CrosschainTransfer::register_minting_authority(
				RuntimeOrigin::signed(operator.clone()),
				SourceChain::Ethereum,
				signing_key,
				minting_authority_registration_signature(&authority_pair, &operator),
				10_000,
				0,
				None,
			));
			assert_ok!(CrosschainTransfer::approve_queue_entries(
				RuntimeOrigin::signed(operator.clone()),
				SourceChain::Ethereum,
				bounded_vec![minting_authority_approval_signature(&council_pair, 1)],
			));
			let repayment_hold = RuntimeHoldReason::CrosschainTransfer(
				HoldReason::MintingAuthorityActivationRepayment,
			);
			assert_eq!(Balances::balance_on_hold(&repayment_hold, &operator), 150);
			// Break only local reimbursement backing, not the Ethereum activity sequence.
			assert_ok!(Balances::release(&repayment_hold, &operator, 150, Precision::Exact));

			let burn = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn, 10_000));
			let activation = MintingAuthorityActivated {
				signingKey: AlloyAddress::from_slice(signing_key.as_bytes()),
				microgonCollateral: 10_000,
				micronotCollateral: 0,
				coactivationCount: 1,
				sharedSignatureCount: 1,
				approvalHash: approval_hash_for_queue_nonce(1).0.into(),
				relayerArgonAccountId: destination_bytes(&relayer).into(),
				gatewayState: ContractGatewayActivityState {
					gatewayActivityNonce: 2,
					argonApprovalsNonce: 1,
					argonCirculation: 9_900,
					argonotCirculation: 0,
				},
			};
			let proof = storage_proof(
				10,
				H256::zero(),
				vec![
					argon_activity_log_with_circulation(account(2), 1, 100, 9_900, 0),
					EthereumLog {
						address: h160(0x21),
						topics: vec![
							H256::from(MintingAuthorityActivated::SIGNATURE_HASH.0),
							indexed_address_word(signing_key),
						]
						.try_into()
						.unwrap(),
						data: activation.encode_data().try_into().unwrap(),
					},
					transfer_to_argon_started_log(
						h160(0x21),
						h160(0x11),
						h160(0x31),
						200,
						destination_bytes(&account(2)),
						3,
						1,
						9_700,
						0,
					),
				],
			);
			let result = CrosschainTransfer::prove_gateway_activity_storage(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof.clone(),
			);
			assert!(matches!(result, Ok(info) if info.pays_fee == Pays::No));
			assert_eq!(Balances::balance(&account(2)), 100);
			assert_eq!(Balances::balance(&burn), 9_900);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.unwrap()
					.gateway_activity_nonce,
				1
			);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(account(2)).argon_transfers_in_count,
				1
			);
			let pause = GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum).unwrap();
			assert_eq!(pause.last_good_gateway_activity_nonce, 1);
			assert_eq!(pause.failed_gateway_activity_nonce, 2);
			assert_eq!(
				pause.reason,
				GatewaySyncPauseReason::MintingAuthorityActivationRepaymentMismatch
			);
			assert_eq!(Balances::balance(&relayer), 0);
			assert_eq!(
				MintingAuthoritiesBySigner::<Test>::get(signing_key).unwrap().state,
				MintingAuthorityState::PendingActivation
			);

			advance_argon_block();
			assert_eq!(System::block_number(), 2);
			assert_eq!(
				GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(pause)
			);
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity_storage(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					1,
					proof.clone()
				),
				Error::<Test>::GatewaySyncPaused
			);

			// Restore the local repayment hold, without changing the Ethereum events or root.
			assert_ok!(Balances::hold(&repayment_hold, &operator, 150));
			assert_ok!(CrosschainTransfer::unpause_gateway(
				RuntimeOrigin::root(),
				SourceChain::Ethereum
			));
			assert_ok!(CrosschainTransfer::prove_gateway_activity_storage(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				1,
				proof.clone()
			));
			assert_eq!(Balances::balance(&account(2)), 300);
			assert_eq!(Balances::balance(&burn), 9_700);
			assert_eq!(Balances::balance(&relayer), 150);
			assert_eq!(Balances::balance_on_hold(&repayment_hold, &operator), 0);
			assert_eq!(
				MintingAuthoritiesBySigner::<Test>::get(signing_key).unwrap().state,
				MintingAuthorityState::Active
			);
			assert_eq!(TransferTotalsByAccount::<Test>::get(account(2)).microgons_in, 300);
			assert_eq!(ArgonFlowUpdates::get(), vec![(account(2), 100), (account(2), 300)]);
			let settled_nonces = System::events()
				.into_iter()
				.filter_map(|record| match record.event {
					RuntimeEvent::CrosschainTransfer(Event::TransferToArgonSettled {
						transfer,
						..
					}) => Some(transfer.gateway_activity_nonce),
					_ => None,
				})
				.collect::<Vec<_>>();
			assert_eq!(settled_nonces, vec![3]);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(account(2)).argon_transfers_in_count,
				2
			);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.unwrap()
					.gateway_activity_nonce,
				3
			);
			assert!(GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum).is_none());
			advance_argon_block();
			assert_eq!(System::block_number(), 3);
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity_storage(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					1,
					proof.clone()
				),
				Error::<Test>::UnexpectedPreviousGatewayActivityNonce
			);
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity_storage(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					3,
					proof
				),
				Error::<Test>::InvalidProof
			);
			assert_eq!(Balances::balance(&account(2)), 300);
			assert_eq!(Balances::balance(&burn), 9_700);
			assert_eq!(Balances::balance(&relayer), 150);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(account(2)).argon_transfers_in_count,
				2
			);
			assert_eq!(ArgonFlowUpdates::get(), vec![(account(2), 100), (account(2), 300)]);
			assert!(System::events().is_empty());
		});
	}

	#[test]
	fn storage_expiry_refunds_all_requests_at_the_consumed_locator_and_rejects_replay() {
		new_test_ext().execute_with(|| {
			configure_single_member_ethereum_council(
				account(10),
				1,
				20_000,
				&council_signing_pair(20),
			);
			let user = account(2);
			assert_ok!(Balances::mint_into(&user, 6_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x71),
				5_000
			));
			let other_users = (77..94).map(account).collect::<Vec<_>>();
			for other_user in &other_users {
				assert_ok!(Balances::mint_into(other_user, 6_000));
				assert_ok!(CrosschainTransfer::transfer_out(
					RuntimeOrigin::signed(other_user.clone()),
					SourceChain::Ethereum,
					AssetKind::Argon,
					h160(0x72),
					5_000,
				));
			}
			let transfer_id = transfer_out_id(&user, 1);
			let deadline =
				TransferOutById::<Test>::get(transfer_id).unwrap().valid_until_ethereum_block;
			let before_expiry_weight = crate::weights::gateway_transfer_cleanup_weight::<Test>(
				SourceChain::Ethereum,
				deadline,
			);
			let after_expiry_weight = crate::weights::gateway_transfer_cleanup_weight::<Test>(
				SourceChain::Ethereum,
				deadline + 1,
			);
			assert_eq!(
				after_expiry_weight.saturating_sub(before_expiry_weight),
				<MockGatewayTransferObserver as GatewayTransferObserverWeightInfo>::on_transfer_out_refunded().saturating_mul(18),
			);
			// The storage anchor is newer than this locator. It must not expire the transfer.
			LatestExecutionBlockNumber::set(Some(deadline + 10));
			let before_expiry = storage_proof(
				deadline,
				H256::repeat_byte(7),
				vec![argon_activity_log(account(3), 1, 0)],
			);
			assert_ok!(CrosschainTransfer::prove_gateway_activity_storage(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				before_expiry
			));
			assert!(TransferOutById::<Test>::contains_key(transfer_id));
			assert!(Balances::balance(&user) < 6_000);

			let after_expiry = storage_proof(
				deadline + 1,
				H256::repeat_byte(8),
				vec![argon_activity_log(account(3), 2, 0)],
			);
			let declared_weight = crate::weights::gateway_storage_proof_weight::<Test>(
				SourceChain::Ethereum, &after_expiry,
			);
			let post = CrosschainTransfer::prove_gateway_activity_storage(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				1,
				after_expiry.clone()
			).expect("valid expiry proof");
			let unused_cleanup = crate::weights::pending_transfer_cleanup::<Test>(100)
				.saturating_sub(crate::weights::pending_transfer_cleanup::<Test>(18));
			assert!(unused_cleanup.ref_time() > 0);
			assert_eq!(post.actual_weight, Some(declared_weight.saturating_sub(unused_cleanup)));
			assert!(TransferOutById::<Test>::iter().next().is_none());
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.unwrap()
					.gateway_activity_nonce,
				2
			);

			for other_user in other_users {
				assert_eq!(Balances::balance(&other_user), 6_000);
			}
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity_storage(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					2,
					after_expiry,
				),
				Error::<Test>::InvalidProof
			);
			assert!(!TransferOutById::<Test>::contains_key(transfer_id));
			assert_eq!(Balances::balance(&user), 6_000);
			assert_eq!(
				NonTerminalTransferOutCountByDestinationChain::<Test>::get(SourceChain::Ethereum),
				0
			);
			assert!(PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum)
				.is_empty());
			assert_eq!(
				PendingTransferOutCirculationByDestinationChain::<Test>::get(SourceChain::Ethereum)
					.argon_circulation,
				0
			);

			let cancellation = transfer_out_of_argon_canceled_log(transfer_id, 3, 0);
			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				2,
				proof_batch(vec![activity_logs(vec![cancellation])])
			));
			assert_eq!(Balances::balance(&user), 6_000);
		});
	}

	#[test]
	fn storage_expiry_failure_preserves_progress_and_recovers_after_repair_and_later_activity() {
		new_test_ext().execute_with(|| {
			configure_single_member_ethereum_council(
				account(10),
				1,
				20_000,
				&council_signing_pair(20),
			);
			let user = account(2);
			assert_ok!(Balances::mint_into(&user, 6_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x71),
				5_000
			));
			let transfer_id = transfer_out_id(&user, 1);
			let transfer = TransferOutById::<Test>::get(transfer_id).unwrap();
			let hold_reason =
				RuntimeHoldReason::CrosschainTransfer(HoldReason::TransferOutMintingAuthorityTip);
			assert_ok!(Balances::release(
				&hold_reason,
				&user,
				transfer.minting_authority_tip,
				Precision::Exact
			));
			let burn = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn, 1_000));
			let proof = storage_proof(
				transfer.valid_until_ethereum_block + 1,
				H256::zero(),
				vec![argon_activity_log(account(3), 1, 100)],
			);
			let post = CrosschainTransfer::prove_gateway_activity_storage(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof,
			)
			.expect("valid proof records its business pause");
			assert!(post.actual_weight.is_none());
			assert_eq!(Balances::balance(&account(3)), 100);
			assert_eq!(Balances::balance(&burn), 5_900);
			assert_eq!(Balances::balance(&user), 1_000);
			assert!(TransferOutById::<Test>::contains_key(transfer_id));
			assert_eq!(
				NonTerminalTransferOutCountByDestinationChain::<Test>::get(SourceChain::Ethereum),
				1
			);
			assert_eq!(
				PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum).len(),
				1
			);
			assert_eq!(
				PendingTransferOutCirculationByDestinationChain::<Test>::get(SourceChain::Ethereum)
					.argon_circulation,
				5_000
			);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.unwrap()
					.gateway_activity_nonce,
				1
			);
			assert_eq!(
				GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum)
					.unwrap()
					.last_good_gateway_activity_nonce,
				1
			);

			assert_ok!(Balances::hold(&hold_reason, &user, transfer.minting_authority_tip));
			assert_ok!(CrosschainTransfer::unpause_gateway(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
			));
			assert!(TransferOutById::<Test>::contains_key(transfer_id));
			let next_proof = storage_proof(
				transfer.valid_until_ethereum_block + 2,
				H256::repeat_byte(1),
				vec![argon_activity_log(account(3), 2, 100)],
			);
			assert_ok!(CrosschainTransfer::prove_gateway_activity_storage(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				1,
				next_proof,
			));
			assert_eq!(Balances::balance(&account(3)), 200);
			assert_eq!(Balances::balance(&burn), 800);
			assert_eq!(Balances::balance(&user), 6_000);
			assert_eq!(Balances::balance_on_hold(&hold_reason, &user), 0);
			assert!(!TransferOutById::<Test>::contains_key(transfer_id));
			assert_eq!(
				NonTerminalTransferOutCountByDestinationChain::<Test>::get(SourceChain::Ethereum),
				0
			);
			assert!(PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum)
				.is_empty());
			assert_eq!(
				PendingTransferOutCirculationByDestinationChain::<Test>::get(SourceChain::Ethereum)
					.argon_circulation,
				0
			);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.unwrap()
					.gateway_activity_nonce,
				2
			);
			assert!(GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum).is_none());
		});
	}

	#[test]
	fn storage_proofs_have_pool_keys_and_become_stale_after_either_proof_path_advances() {
		new_test_ext().execute_with(|| {
			assert_ok!(CrosschainTransfer::set_chain_config(RuntimeOrigin::root(), SourceChain::Ethereum, chain_config()));
			let log = argon_activity_log(account(2), 1, 0);
			let proof = storage_proof(10, H256::zero(), vec![log.clone()]);
			let call = RuntimeCall::CrosschainTransfer(Call::<Test>::prove_gateway_activity_storage { source_chain: SourceChain::Ethereum, previous_gateway_activity_nonce: 0, proof });
			let first_key = <CrosschainTransfer as CallTxPoolKeyProvider<RuntimeCall, TestAccountId>>::key_for(&call, Some(&account(1)));
			assert!(first_key.is_some());
			assert_eq!(first_key, <CrosschainTransfer as CallTxPoolKeyProvider<RuntimeCall, TestAccountId>>::key_for(&call, Some(&account(2))));
			assert_ok!(<CrosschainTransfer as CallTxValidityProvider<RuntimeCall, TestAccountId>>::validate(&call, Some(&account(1))));
			assert_ok!(CrosschainTransfer::prove_gateway_activity(RuntimeOrigin::signed(account(1)), SourceChain::Ethereum, 0, proof_batch(vec![activity_logs(vec![log])])));
			assert!(matches!(<CrosschainTransfer as CallTxValidityProvider<RuntimeCall, TestAccountId>>::validate(&call, Some(&account(1))), Err(TransactionValidityError::Invalid(InvalidTransaction::Stale))));
		});
	}

	#[test]
	fn prove_gateway_activity_pays_argon_records_microgons_in_and_ignores_zero_amounts() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));
			assert_eq!(
				ChainConfigBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(chain_config()),
			);

			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert!(System::providers(&burn_account) > 0);
			assert_ok!(Balances::mint_into(&burn_account, 10_000));

			let recipient = account(2);
			let result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![argon_activity_log(
					recipient.clone(),
					1,
					1_250,
				)])]),
			);

			assert!(matches!(result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(Balances::balance(&recipient), 1_250);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewayState::<Balance> {
					last_synced_source_block_time: None,
					gateway_activity_nonce: 1,
					argon_approvals_nonce: 0,
					argon_circulation: 8_750,
					argonot_circulation: 0,
				}),
			);
			assert_eq!(
				CrosschainTransfer::account_transfer_totals(&recipient),
				AccountTransferTotals {
					microgons_in: 1_250,
					argon_transfers_in_count: 1,
					..Default::default()
				},
			);
			assert_eq!(ArgonFlowUpdates::get(), vec![(recipient.clone(), 1_250)]);
			assert!(System::events().iter().any(|record| match &record.event {
				RuntimeEvent::CrosschainTransfer(Event::TransferToArgonSettled {
					source_chain: SourceChain::Ethereum,
					transfer,
				}) => {
					transfer ==
						&TransferToArgonActivity::<Test> {
							gateway_activity_nonce: 1,
							from: h160(0x11),
							asset: AssetKind::Argon,
							to: recipient.clone(),
							amount: 1_250,
						}
				},
				_ => false,
			}));
			assert!(System::events().iter().any(|record| match &record.event {
				RuntimeEvent::CrosschainTransfer(Event::GatewayStateAdvanced {
					source_chain: SourceChain::Ethereum,
					gateway_state,
				}) => {
					gateway_state ==
						&GatewayState::<Balance> {
							last_synced_source_block_time: None,
							gateway_activity_nonce: 1,
							argon_approvals_nonce: 0,
							argon_circulation: 8_750,
							argonot_circulation: 0,
						}
				},
				_ => false,
			}));
			let zero_amount_recipient = account(9);
			let zero_result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				1,
				proof_batch(vec![activity_logs(vec![argon_activity_log(
					zero_amount_recipient.clone(),
					2,
					0,
				)])]),
			);

			assert!(matches!(zero_result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(Balances::balance(&zero_amount_recipient), 0);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewayState::<Balance> {
					last_synced_source_block_time: None,
					gateway_activity_nonce: 2,
					argon_approvals_nonce: 0,
					argon_circulation: 8_750,
					argonot_circulation: 0,
				}),
			);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(&zero_amount_recipient),
				AccountTransferTotals::default(),
			);
			assert_eq!(
				ReceivedTransfers::get(),
				vec![(recipient.clone(), AssetKind::Argon, 1_250)]
			);
			assert_eq!(ArgonFlowUpdates::get(), vec![(recipient, 1_250)]);
		});
	}

	#[test]
	fn prove_gateway_activity_pays_argonot_from_burn_account() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));

			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Ownership::mint_into(&burn_account, 777));

			let recipient = account(3);
			let result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![argonot_activity_log(
					recipient.clone(),
					1,
					777,
				)])]),
			);

			assert!(matches!(result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(Ownership::balance(&recipient), 777);
			assert_eq!(
				ReceivedTransfers::get(),
				vec![(recipient.clone(), AssetKind::Argonot, 777)]
			);
			assert_eq!(Ownership::balance(&burn_account), 0);
			assert_eq!(
				CrosschainTransfer::account_transfer_totals(&recipient),
				AccountTransferTotals {
					micronots_in: 777,
					argonot_transfers_in_count: 1,
					..Default::default()
				},
			);
			assert!(ArgonFlowUpdates::get().is_empty());
		});
	}

	#[test]
	fn prove_gateway_activity_records_minting_authority_activation_and_prunes_older_synced_queue_entries(
	) {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			let owner_vault_operator = account(31);
			let council_pair = council_signing_pair(3);
			let minting_authority_pair = council_signing_pair(4);
			let signing_key = council_signer(&minting_authority_pair);

			configure_single_member_ethereum_council(
				owner_vault_operator.clone(),
				8,
				10_000,
				&council_pair,
			);
			assert_ok!(Balances::mint_into(&owner_vault_operator, 10_000));
			assert_ok!(Ownership::mint_into(&owner_vault_operator, 500));
			assert_ok!(set_argonot_securitization(owner_vault_operator.clone(), 200));
			assert_ok!(CrosschainTransfer::register_minting_authority(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				SourceChain::Ethereum,
				signing_key,
				minting_authority_registration_signature(
					&minting_authority_pair,
					&owner_vault_operator,
				),
				10_000,
				0,
				None,
			));
			let approval_signature = minting_authority_approval_signature(&council_pair, 1);
			assert_ok!(CrosschainTransfer::approve_queue_entries(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				SourceChain::Ethereum,
				bounded_vec![approval_signature],
			));

			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![minting_authority_activated_log(
					10_000,
					0,
					signing_key,
					owner_vault_operator.clone(),
					1,
					1,
					approval_hash_for_queue_nonce(1),
					1,
					1,
				)])]),
			));

			assert_eq!(
				MintingAuthoritiesBySigner::<Test>::get(signing_key),
				Some(MintingAuthority::<Test> {
					account_id: owner_vault_operator.clone(),
					destination_chain: SourceChain::Ethereum,
					destination_signing_key: signing_key,
					state: MintingAuthorityState::Active,
					gateway_remaining_microgon_collateral: 10_000,
					gateway_remaining_micronot_collateral: 0,
					pending_reserved_microgon_collateral: 0,
					pending_reserved_micronot_collateral: 0,
					active_pending_transfer_ids: bounded_vec![],
					activation_approval_queue_nonce: 1,
					activation_base_repayment_quote: 100,
					activation_signature_repayment_quote: 50,
					deactivation_approval_queue_nonce: None,
				}),
			);
			let activation_entry = CouncilApprovalQueueByDestinationChainAndNonce::<Test>::get(
				SourceChain::Ethereum,
				1,
			)
			.expect("last local synced queue entry should remain as previous-hash anchor");
			assert_eq!(
				CrosschainTransfer::previous_gateway_update_hash(SourceChain::Ethereum, 2),
				Ok(activation_entry.approval_hash),
			);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewayState::<Balance> {
					last_synced_source_block_time: None,
					gateway_activity_nonce: 1,
					argon_approvals_nonce: 1,
					argon_circulation: 0,
					argonot_circulation: 0,
				}),
			);
			assert_ok!(CrosschainTransfer::deactivate_minting_authority(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				signing_key,
			));

			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn_account, 500));
			let recipient = account(33);
			let (argon_circulation, argonot_circulation) =
				current_gateway_circulation_after(Some((AssetKind::Argon, 5)), None);
			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				1,
				proof_batch(vec![activity_logs(vec![transfer_to_argon_started_log(
					h160(0x21),
					h160(0x11),
					h160(0x31),
					5,
					destination_bytes(&recipient),
					2,
					2,
					argon_circulation,
					argonot_circulation,
				)])]),
			));

			assert!(
				CouncilApprovalQueueByDestinationChainAndNonce::<Test>::get(
					SourceChain::Ethereum,
					1
				)
				.is_none(),
				"older fully-synced queue entries should be pruned",
			);
			let retained_entry = CouncilApprovalQueueByDestinationChainAndNonce::<Test>::get(
				SourceChain::Ethereum,
				2,
			)
			.expect("latest local synced queue entry should be retained");
			assert_eq!(
				CrosschainTransfer::previous_gateway_update_hash(SourceChain::Ethereum, 3),
				Ok(retained_entry.approval_hash),
			);
		});
	}

	#[test]
	fn prove_gateway_activity_accepts_signed_legacy_council_after_inflation_migration() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			let council_account = account(45);
			let council_pair = council_signing_pair(13);
			let current_signer = council_signer(&council_pair);
			let replacement_pair = council_signing_pair(14);
			let replacement_signer = council_signer(&replacement_pair);

			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));
			register_vault_operator(council_account.clone(), 18, 10_000);
			assert_ok!(CrosschainTransfer::register_council_signer(
				RuntimeOrigin::signed(council_account.clone()),
				SourceChain::Ethereum,
				current_signer,
				council_signer_registration_signature(&council_pair, &council_account),
			));

			LowestMicrogonsPerArgonot::set(Some(4 * argon_primitives::MICROGONS_PER_ARGON));
			assert_ok!(CrosschainTransfer::force_set_global_issuance_council(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				0,
				vec![council_account.clone()]
					.try_into()
					.expect("single council member stays within limit"),
			));
			let oldest_council_hash =
				ActiveGlobalIssuanceCouncilByDestinationChain::<Test>::get(SourceChain::Ethereum)
					.expect("first council should be stored");

			LowestMicrogonsPerArgonot::set(Some(5 * argon_primitives::MICROGONS_PER_ARGON));
			assert_ok!(CrosschainTransfer::force_set_global_issuance_council(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				0,
				vec![council_account.clone()]
					.try_into()
					.expect("single council member stays within limit"),
			));
			let active_council_hash =
				ActiveGlobalIssuanceCouncilByDestinationChain::<Test>::get(SourceChain::Ethereum)
					.expect("second council should be active");
			let mut active_council =
				GlobalIssuanceCouncilByHash::<Test>::take(active_council_hash).unwrap();
			active_council.version = 0;
			let active_council_hash =
				CrosschainTransfer::hash_global_issuance_council(&active_council);
			GlobalIssuanceCouncilByHash::<Test>::insert(active_council_hash, active_council);
			ActiveGlobalIssuanceCouncilByDestinationChain::<Test>::insert(
				SourceChain::Ethereum,
				active_council_hash,
			);
			LatestQueuedCouncilHashByDestinationChain::<Test>::insert(
				SourceChain::Ethereum,
				active_council_hash,
			);
			assert_ok!(CrosschainTransfer::register_council_signer(
				RuntimeOrigin::signed(council_account.clone()),
				SourceChain::Ethereum,
				replacement_signer,
				council_signer_registration_signature(&replacement_pair, &council_account),
			));
			LowestMicrogonsPerArgonot::set(Some(6 * argon_primitives::MICROGONS_PER_ARGON));
			CurrentFrameId::set(11);
			<CrosschainTransfer as argon_primitives::OnNewSlot<TestAccountId>>::on_frame_start(11);
			let queued_rotation = CouncilApprovalQueueByDestinationChainAndNonce::<Test>::get(
				SourceChain::Ethereum,
				1,
			)
			.unwrap();
			let CouncilApprovalTargetId::GlobalIssuanceCouncilRotation(next_council_hash) =
				queued_rotation.target
			else {
				panic!("expected council rotation")
			};

			let mut next_council =
				GlobalIssuanceCouncilByHash::<Test>::take(next_council_hash).unwrap();
			next_council.version = 0;
			let next_council_hash = CrosschainTransfer::hash_global_issuance_council(&next_council);
			GlobalIssuanceCouncilByHash::<Test>::insert(next_council_hash, &next_council);
			let mut queued_rotation = queued_rotation;
			queued_rotation.target =
				CouncilApprovalTargetId::GlobalIssuanceCouncilRotation(next_council_hash);
			queued_rotation.target_payload_hash =
				CrosschainTransfer::hash_rotate_global_issuance_council(
					SourceChain::Ethereum,
					&next_council,
				)
				.unwrap();
			queued_rotation.approval_hash = CrosschainTransfer::hash_council_approval_queue_entry(
				SourceChain::Ethereum,
				1,
				&queued_rotation,
			)
			.unwrap();
			CouncilApprovalQueueByDestinationChainAndNonce::<Test>::insert(
				SourceChain::Ethereum,
				1,
				queued_rotation,
			);
			LatestQueuedCouncilHashByDestinationChain::<Test>::insert(
				SourceChain::Ethereum,
				next_council_hash,
			);
			let signature = minting_authority_approval_signature(&council_pair, 1);
			assert_ok!(CrosschainTransfer::approve_queue_entries(
				RuntimeOrigin::signed(council_account.clone()),
				SourceChain::Ethereum,
				bounded_vec![signature]
			));
			let queued_bytes = CouncilApprovalQueueByDestinationChainAndNonce::<Test>::get(
				SourceChain::Ethereum,
				1,
			)
			.unwrap()
			.encode();
			for (hash, council) in GlobalIssuanceCouncilByHash::<Test>::iter().collect::<Vec<_>>() {
				let old_council =
					(council.epoch_microgons_per_argonot, council.members, council.total_weight);
				frame_support::storage::unhashed::put_raw(
					&GlobalIssuanceCouncilByHash::<Test>::hashed_key_for(hash),
					&old_council.encode(),
				);
			}
			StorageVersion::new(3).put::<CrosschainTransfer>();
			type Migration = crate::migrations::MigrateToV5<Test>;
			#[cfg(feature = "try-runtime")]
			let preflight = <Migration as frame_support::traits::OnRuntimeUpgrade>::pre_upgrade().unwrap();
			<Migration as frame_support::traits::OnRuntimeUpgrade>::on_runtime_upgrade();
			#[cfg(feature = "try-runtime")]
			<Migration as frame_support::traits::OnRuntimeUpgrade>::post_upgrade(preflight)
				.unwrap();
			assert_eq!(StorageVersion::get::<CrosschainTransfer>(), StorageVersion::new(5));
			assert_eq!(
				CouncilApprovalQueueByDestinationChainAndNonce::<Test>::get(
					SourceChain::Ethereum,
					1
				)
				.unwrap()
				.encode(),
				queued_bytes
			);
			assert_eq!(
				ActiveGlobalIssuanceCouncilByDestinationChain::<Test>::get(SourceChain::Ethereum),
				Some(active_council_hash)
			);
			assert_eq!(
				GlobalIssuanceCouncilByHash::<Test>::get(next_council_hash)
					.unwrap()
					.inflation_percent_since_launch,
				0
			);
			assert_eq!(
				<Migration as frame_support::traits::OnRuntimeUpgrade>::on_runtime_upgrade(),
				<Test as frame_system::Config>::DbWeight::get().reads(1)
			);
			CurrentFrameId::set(20);

			assert_eq!(
				CouncilSignerByDestinationChainAndAccountId::<Test>::get(
					SourceChain::Ethereum,
					&council_account,
				),
				Some(current_signer),
			);
			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![global_issuance_council_rotated_log(
					next_council_hash,
					approval_hash_for_queue_nonce(1),
					1,
					1,
				)])]),
			));

			assert_eq!(
				ActiveGlobalIssuanceCouncilByDestinationChain::<Test>::get(SourceChain::Ethereum),
				Some(next_council_hash),
			);
			assert_eq!(
				CurrentTransferOutMicrogonsPerArgonotByDestinationChain::<Test>::get(
					SourceChain::Ethereum,
				),
				Some(6 * argon_primitives::MICROGONS_PER_ARGON),
			);
			assert_eq!(
				PreviousTransferOutMicrogonsPerArgonotByDestinationChain::<Test>::get(
					SourceChain::Ethereum,
				),
				Some(4 * argon_primitives::MICROGONS_PER_ARGON),
			);
			assert_eq!(
				NextCouncilRotationFrameByDestinationChain::<Test>::get(SourceChain::Ethereum),
				Some(30),
			);
			assert_eq!(
				CouncilSignerByDestinationChainAndAccountId::<Test>::get(
					SourceChain::Ethereum,
					&council_account,
				),
				Some(replacement_signer),
			);
			assert!(PendingCouncilSignerByDestinationChainAndAccountId::<Test>::get(
				SourceChain::Ethereum,
				&council_account,
			)
			.is_none());
			assert!(GlobalIssuanceCouncilByHash::<Test>::get(oldest_council_hash).is_none());

			ArgonPriceInUsd::set(FixedU128::from_inner(1_060_000_000_000_000_000));
			CurrentFrameId::set(30);
			<CrosschainTransfer as argon_primitives::OnNewSlot<TestAccountId>>::on_frame_start(30);
			let next_update = CouncilApprovalQueueByDestinationChainAndNonce::<Test>::get(
				SourceChain::Ethereum,
				2,
			)
			.unwrap();
			let CouncilApprovalTargetId::GlobalIssuanceCouncilRotation(inflation_council_hash) =
				next_update.target
			else {
				panic!("expected inflation council rotation")
			};
			assert_eq!(
				GlobalIssuanceCouncilByHash::<Test>::get(inflation_council_hash)
					.unwrap()
					.inflation_percent_since_launch,
				60_000_000_000_000_000
			);
		});
	}

	#[test]
	fn third_party_relayed_activation_pays_relayer_and_activates_immediately() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			let owner_vault_operator = account(34);
			let relayer = account(35);
			let council_pair = council_signing_pair(5);
			let minting_authority_pair = council_signing_pair(6);
			let signing_key = council_signer(&minting_authority_pair);

			configure_single_member_ethereum_council(
				owner_vault_operator.clone(),
				10,
				10_000,
				&council_pair,
			);
			assert_ok!(Balances::mint_into(&owner_vault_operator, 10_000));
			assert_ok!(CrosschainTransfer::register_minting_authority(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				SourceChain::Ethereum,
				signing_key,
				minting_authority_registration_signature(
					&minting_authority_pair,
					&owner_vault_operator,
				),
				10_000,
				0,
				None,
			));
			assert_ok!(CrosschainTransfer::approve_queue_entries(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				SourceChain::Ethereum,
				bounded_vec![minting_authority_approval_signature(&council_pair, 1)],
			));

			assert_noop!(
				CrosschainTransfer::deactivate_minting_authority(
					RuntimeOrigin::signed(owner_vault_operator.clone()),
					signing_key,
				),
				Error::<Test>::UnexpectedMintingAuthorityState,
			);

			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![minting_authority_activated_log(
					10_000,
					0,
					signing_key,
					relayer.clone(),
					1,
					1,
					approval_hash_for_queue_nonce(1),
					1,
					1,
				)])]),
			));

			assert_eq!(
				MintingAuthoritiesBySigner::<Test>::get(signing_key),
				Some(MintingAuthority::<Test> {
					account_id: owner_vault_operator.clone(),
					destination_chain: SourceChain::Ethereum,
					destination_signing_key: signing_key,
					state: MintingAuthorityState::Active,
					gateway_remaining_microgon_collateral: 10_000,
					gateway_remaining_micronot_collateral: 0,
					pending_reserved_microgon_collateral: 0,
					pending_reserved_micronot_collateral: 0,
					active_pending_transfer_ids: bounded_vec![],
					activation_approval_queue_nonce: 1,
					activation_base_repayment_quote: 100,
					activation_signature_repayment_quote: 50,
					deactivation_approval_queue_nonce: None,
				}),
			);
			assert_eq!(Balances::balance(&relayer), 150);

			assert_ok!(CrosschainTransfer::deactivate_minting_authority(
				RuntimeOrigin::signed(owner_vault_operator),
				signing_key,
			));
			assert_eq!(
				MintingAuthoritiesBySigner::<Test>::get(signing_key)
					.expect("authority should stay available until proof-backed deactivation")
					.state,
				MintingAuthorityState::Deactivating,
			);
		});
	}

	#[test]
	fn third_party_relayed_activation_discards_below_ed_repayment_without_pausing() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			ExistentialDeposit::set(10_000);

			let owner_vault_operator = account(36);
			let relayer = account(37);
			let council_pair = council_signing_pair(7);
			let minting_authority_pair = council_signing_pair(8);
			let signing_key = council_signer(&minting_authority_pair);

			configure_single_member_ethereum_council(
				owner_vault_operator.clone(),
				11,
				10_000,
				&council_pair,
			);
			assert_ok!(Balances::mint_into(&owner_vault_operator, 20_000));
			assert_eq!(Balances::balance(&relayer), 0);
			assert_eq!(System::providers(&relayer), 0);

			assert_ok!(CrosschainTransfer::register_minting_authority(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				SourceChain::Ethereum,
				signing_key,
				minting_authority_registration_signature(
					&minting_authority_pair,
					&owner_vault_operator,
				),
				10_000,
				0,
				None,
			));
			assert_ok!(CrosschainTransfer::approve_queue_entries(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				SourceChain::Ethereum,
				bounded_vec![minting_authority_approval_signature(&council_pair, 1)],
			));
			assert_eq!(
				Balances::balance_on_hold(
					&RuntimeHoldReason::CrosschainTransfer(
						HoldReason::MintingAuthorityActivationRepayment,
					),
					&owner_vault_operator,
				),
				150,
			);

			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![minting_authority_activated_log(
					10_000,
					0,
					signing_key,
					relayer.clone(),
					1,
					1,
					approval_hash_for_queue_nonce(1),
					1,
					1,
				)])]),
			));

			assert_eq!(GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum), None);
			assert_eq!(Balances::balance(&relayer), 0);
			assert_eq!(Balances::balance(&owner_vault_operator), 19_850);
			assert_eq!(System::providers(&relayer), 0);
			assert_eq!(
				Balances::balance_on_hold(
					&RuntimeHoldReason::CrosschainTransfer(
						HoldReason::MintingAuthorityActivationRepayment,
					),
					&owner_vault_operator,
				),
				0,
			);
			assert_eq!(
				MintingAuthoritiesBySigner::<Test>::get(signing_key)
					.expect("authority should activate even when the relayer payout is too small")
					.state,
				MintingAuthorityState::Active,
			);
			assert!(System::events().iter().any(|record| match &record.event {
				RuntimeEvent::CrosschainTransfer(Event::MintingAuthorityActivationCompleted {
					destination_chain,
					destination_signing_key,
					relayer_argon_account_id,
					repayment_amount,
				}) => {
					*destination_chain == SourceChain::Ethereum &&
						*destination_signing_key == signing_key &&
						relayer_argon_account_id == &relayer &&
						*repayment_amount == 0
				},
				_ => false,
			}));
		});
	}

	#[test]
	fn prove_gateway_activity_pauses_when_activation_repayment_hold_is_missing() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			let owner_vault_operator = account(40);
			let relayer = account(41);
			let council_pair = council_signing_pair(11);
			let minting_authority_pair = council_signing_pair(12);
			let signing_key = council_signer(&minting_authority_pair);

			configure_single_member_ethereum_council(
				owner_vault_operator.clone(),
				13,
				10_000,
				&council_pair,
			);
			assert_ok!(Balances::mint_into(&owner_vault_operator, 10_000));
			assert_ok!(CrosschainTransfer::register_minting_authority(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				SourceChain::Ethereum,
				signing_key,
				minting_authority_registration_signature(
					&minting_authority_pair,
					&owner_vault_operator,
				),
				10_000,
				0,
				None,
			));
			assert_ok!(CrosschainTransfer::approve_queue_entries(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				SourceChain::Ethereum,
				bounded_vec![minting_authority_approval_signature(&council_pair, 1)],
			));
			assert_ok!(Balances::burn_held(
				&RuntimeHoldReason::CrosschainTransfer(
					HoldReason::MintingAuthorityActivationRepayment,
				),
				&owner_vault_operator,
				150,
				Precision::Exact,
				Fortitude::Force,
			));

			let result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![minting_authority_activated_log(
					10_000,
					0,
					signing_key,
					relayer,
					1,
					1,
					approval_hash_for_queue_nonce(1),
					1,
					1,
				)])]),
			);

			assert!(matches!(result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum), None);
			assert_eq!(
				GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewaySyncPause {
					last_good_gateway_activity_nonce: 0,
					failed_gateway_activity_nonce: 1,
					reason: GatewaySyncPauseReason::MintingAuthorityActivationRepaymentMismatch,
				}),
			);
		});
	}

	#[test]
	fn shared_activation_signature_refunds_excess_hold_back_to_authorities() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			let council_account = account(41);
			let first_authority_account = account(42);
			let second_authority_account = account(43);
			let relayer = account(44);
			let council_pair = council_signing_pair(41);
			let first_authority_pair = council_signing_pair(42);
			let second_authority_pair = council_signing_pair(43);
			let first_signing_key = council_signer(&first_authority_pair);
			let second_signing_key = council_signer(&second_authority_pair);

			configure_single_member_ethereum_council(
				council_account.clone(),
				41,
				10_000,
				&council_pair,
			);
			register_vault_operator(first_authority_account.clone(), 42, 10_000);
			register_vault_operator(second_authority_account.clone(), 43, 10_000);
			assert_ok!(Balances::mint_into(&first_authority_account, 10_000));
			assert_ok!(Balances::mint_into(&second_authority_account, 10_000));
			assert_ok!(CrosschainTransfer::register_minting_authority(
				RuntimeOrigin::signed(first_authority_account.clone()),
				SourceChain::Ethereum,
				first_signing_key,
				minting_authority_registration_signature(
					&first_authority_pair,
					&first_authority_account,
				),
				10_000,
				0,
				None,
			));
			assert_ok!(CrosschainTransfer::register_minting_authority(
				RuntimeOrigin::signed(second_authority_account.clone()),
				SourceChain::Ethereum,
				second_signing_key,
				minting_authority_registration_signature(
					&second_authority_pair,
					&second_authority_account,
				),
				10_000,
				0,
				None,
			));
			assert_ok!(CrosschainTransfer::approve_queue_entries(
				RuntimeOrigin::signed(council_account),
				SourceChain::Ethereum,
				bounded_vec![
					minting_authority_approval_signature(&council_pair, 1),
					minting_authority_approval_signature(&council_pair, 2),
				],
			));

			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![
					minting_authority_activated_log(
						10_000,
						0,
						first_signing_key,
						relayer.clone(),
						2,
						1,
						approval_hash_for_queue_nonce(1),
						1,
						1,
					),
					minting_authority_activated_log(
						10_000,
						0,
						second_signing_key,
						relayer.clone(),
						2,
						1,
						approval_hash_for_queue_nonce(2),
						2,
						2,
					),
				])]),
			));

			assert_eq!(Balances::balance(&relayer), 250);
			assert_eq!(
				Balances::balance_on_hold(
					&RuntimeHoldReason::CrosschainTransfer(
						HoldReason::MintingAuthorityActivationRepayment,
					),
					&first_authority_account,
				),
				0,
			);
			assert_eq!(
				Balances::balance_on_hold(
					&RuntimeHoldReason::CrosschainTransfer(
						HoldReason::MintingAuthorityActivationRepayment,
					),
					&second_authority_account,
				),
				0,
			);
			assert_eq!(
				MintingAuthoritiesBySigner::<Test>::get(first_signing_key)
					.expect("first authority should activate")
					.state,
				MintingAuthorityState::Active,
			);
			assert_eq!(
				MintingAuthoritiesBySigner::<Test>::get(second_signing_key)
					.expect("second authority should activate")
					.state,
				MintingAuthorityState::Active,
			);
		});
	}

	#[test]
	fn activation_settlement_uses_emitted_shared_signature_count() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			let owner_vault_operator = account(45);
			let relayer = account(46);
			let council_pair = council_signing_pair(44);
			let minting_authority_pair = council_signing_pair(45);
			let signing_key = council_signer(&minting_authority_pair);

			configure_single_member_ethereum_council(
				owner_vault_operator.clone(),
				44,
				10_000,
				&council_pair,
			);
			assert_ok!(Balances::mint_into(&owner_vault_operator, 10_000));
			assert_ok!(CrosschainTransfer::register_minting_authority(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				SourceChain::Ethereum,
				signing_key,
				minting_authority_registration_signature(
					&minting_authority_pair,
					&owner_vault_operator,
				),
				10_000,
				0,
				None,
			));
			assert_ok!(CrosschainTransfer::approve_queue_entries(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				SourceChain::Ethereum,
				bounded_vec![minting_authority_approval_signature(&council_pair, 1)],
			));
			assert_ok!(Balances::hold(
				&RuntimeHoldReason::CrosschainTransfer(
					HoldReason::MintingAuthorityActivationRepayment,
				),
				&owner_vault_operator,
				50,
			));
			MintingAuthoritiesBySigner::<Test>::mutate(signing_key, |authority| {
				authority
					.as_mut()
					.expect("pending activation should exist")
					.activation_signature_repayment_quote = 100;
			});

			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![minting_authority_activated_log(
					10_000,
					0,
					signing_key,
					relayer.clone(),
					1,
					1,
					approval_hash_for_queue_nonce(1),
					1,
					1,
				)])]),
			));

			assert_eq!(Balances::balance(&relayer), 150);
			assert_eq!(Balances::balance(&owner_vault_operator), 9_850);
			assert_eq!(
				Balances::balance_on_hold(
					&RuntimeHoldReason::CrosschainTransfer(
						HoldReason::MintingAuthorityActivationRepayment,
					),
					&owner_vault_operator,
				),
				0,
			);
		});
	}

	#[test]
	fn prove_gateway_activity_uses_gateway_deactivation_collateral_without_pausing() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			let owner_vault_operator = account(33);
			let council_pair = council_signing_pair(31);
			let minting_authority_pair = council_signing_pair(32);
			let signing_key = council_signer(&minting_authority_pair);

			configure_single_member_ethereum_council(
				owner_vault_operator.clone(),
				9,
				4_000,
				&council_pair,
			);
			assert_ok!(Balances::mint_into(&owner_vault_operator, 10_000));
			assert_ok!(Ownership::mint_into(&owner_vault_operator, 500));
			assert_ok!(CrosschainTransfer::set_minimum_minting_authority_value(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				3_000,
			));
			assert_ok!(set_argonot_securitization(owner_vault_operator.clone(), 250));
			assert_ok!(CrosschainTransfer::register_minting_authority(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				SourceChain::Ethereum,
				signing_key,
				minting_authority_registration_signature(
					&minting_authority_pair,
					&owner_vault_operator,
				),
				4_000,
				250,
				None,
			));
			MintingAuthoritiesBySigner::<Test>::insert(
				signing_key,
				MintingAuthority::<Test> {
					account_id: owner_vault_operator.clone(),
					destination_chain: SourceChain::Ethereum,
					destination_signing_key: signing_key,
					state: MintingAuthorityState::Active,
					gateway_remaining_microgon_collateral: 4_000,
					gateway_remaining_micronot_collateral: 250,
					pending_reserved_microgon_collateral: 0,
					pending_reserved_micronot_collateral: 0,
					active_pending_transfer_ids: bounded_vec![],
					activation_approval_queue_nonce: 1,
					activation_base_repayment_quote: 0,
					activation_signature_repayment_quote: 0,
					deactivation_approval_queue_nonce: None,
				},
			);

			assert_ok!(CrosschainTransfer::deactivate_minting_authority(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				signing_key,
			));

			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![minting_authority_deactivated_log(
					3_000,
					200,
					signing_key,
					account(35),
					approval_hash_for_queue_nonce(2),
					1,
					2,
				)])]),
			));

			assert_eq!(MintingAuthoritiesBySigner::<Test>::get(signing_key), None);
			assert_eq!(encumbered_bond_microgons(&owner_vault_operator), 0);
			assert_eq!(encumbered_argonot_micronots(&owner_vault_operator), 0);
			assert_eq!(active_bond_microgons(&owner_vault_operator), 3_000);
			assert_eq!(held_argonot_micronots(&owner_vault_operator), 200);
			assert_eq!(GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum), None,);
			assert_ok!(CrosschainTransfer::register_minting_authority(
				RuntimeOrigin::signed(owner_vault_operator.clone()),
				SourceChain::Ethereum,
				signing_key,
				minting_authority_registration_signature(
					&minting_authority_pair,
					&owner_vault_operator,
				),
				3_000,
				200,
				None,
			));
			assert_eq!(
				MintingAuthoritiesBySigner::<Test>::get(signing_key),
				Some(MintingAuthority::<Test> {
					account_id: owner_vault_operator,
					destination_chain: SourceChain::Ethereum,
					destination_signing_key: signing_key,
					state: MintingAuthorityState::PendingActivation,
					gateway_remaining_microgon_collateral: 3_000,
					gateway_remaining_micronot_collateral: 200,
					pending_reserved_microgon_collateral: 0,
					pending_reserved_micronot_collateral: 0,
					active_pending_transfer_ids: bounded_vec![],
					activation_approval_queue_nonce: 3,
					activation_base_repayment_quote: 100,
					activation_signature_repayment_quote: 50,
					deactivation_approval_queue_nonce: None,
				}),
			);
			assert_eq!(
				encumbered_bond_microgons(
					&MintingAuthoritiesBySigner::<Test>::get(signing_key)
						.expect("minting authority should be re-registered")
						.account_id,
				),
				3_000,
			);
			assert_eq!(
				encumbered_argonot_micronots(
					&MintingAuthoritiesBySigner::<Test>::get(signing_key)
						.expect("minting authority should be re-registered")
						.account_id,
				),
				200,
			);
		});
	}

	#[test]
	fn prove_gateway_activity_deactivation_invalidates_all_pending_signer_reservations() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			let authority_account = account(36);
			let authority_pair = council_signing_pair(37);
			let signing_key = activate_test_minting_authority(
				authority_account.clone(),
				48,
				20_000,
				&council_signing_pair(38),
				&authority_pair,
				12_000,
				0,
			);
			let first_user = account(39);
			let second_user = account(40);

			assert_ok!(Balances::mint_into(&first_user, 5_000));
			assert_ok!(Balances::mint_into(&second_user, 4_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(first_user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x61),
				4_000,
			));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(second_user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x62),
				3_000,
			));

			let first_transfer_id = transfer_out_id(&first_user, 1);
			let second_transfer_id = transfer_out_id(&second_user, 1);
			assert_ok!(CrosschainTransfer::collateralize_transfer(
				RuntimeOrigin::signed(authority_account.clone()),
				first_transfer_id,
				transfer_collateral_signature(&authority_pair, first_transfer_id, 4_000, 0),
				4_000,
				0,
			));
			assert_ok!(CrosschainTransfer::collateralize_transfer(
				RuntimeOrigin::signed(authority_account),
				second_transfer_id,
				transfer_collateral_signature(&authority_pair, second_transfer_id, 3_000, 0),
				3_000,
				0,
			));

			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				1,
				proof_batch(vec![activity_logs(vec![minting_authority_deactivated_log(
					12_000,
					0,
					signing_key,
					account(41),
					approval_hash_for_queue_nonce(1),
					2,
					1,
				)])]),
			));

			assert_eq!(MintingAuthoritiesBySigner::<Test>::get(signing_key), None);
			let first_transfer = TransferOutById::<Test>::get(first_transfer_id)
				.expect("first transfer should remain");
			let second_transfer = TransferOutById::<Test>::get(second_transfer_id)
				.expect("second transfer should remain");
			assert_eq!(first_transfer.state, TransferOutState::Started);
			assert_eq!(second_transfer.state, TransferOutState::Started);
			assert_eq!(first_transfer.total_attached_collateral, 0);
			assert_eq!(second_transfer.total_attached_collateral, 0);
			assert!(first_transfer
				.minting_authority_collateral_by_signer
				.get(&signing_key)
				.is_none());
			assert!(second_transfer
				.minting_authority_collateral_by_signer
				.get(&signing_key)
				.is_none());
			let pending_requests =
				PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum);
			assert_eq!(pending_requests.len(), 2);
			assert!(pending_requests.contains(&PendingCollateralizationRequest::<Test> {
				transfer_id: first_transfer_id,
				remaining_collateral: 4_000,
				remaining_minting_authority_tip: 60,
			}));
			assert!(pending_requests.contains(&PendingCollateralizationRequest::<Test> {
				transfer_id: second_transfer_id,
				remaining_collateral: 3_000,
				remaining_minting_authority_tip: 45,
			}));
			assert_eq!(GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum), None);
			assert!(System::events().iter().any(|record| match &record.event {
				RuntimeEvent::CrosschainTransfer(Event::TransferCollateralInvalidated {
					transfer_id,
					destination_signing_key,
				}) => *transfer_id == first_transfer_id && *destination_signing_key == signing_key,
				_ => false,
			}));
			assert!(System::events().iter().any(|record| match &record.event {
				RuntimeEvent::CrosschainTransfer(Event::TransferCollateralInvalidated {
					transfer_id,
					destination_signing_key,
				}) => *transfer_id == second_transfer_id && *destination_signing_key == signing_key,
				_ => false,
			}));
		});
	}

	#[test]
	fn unpause_replays_zero_collateral_unknown_signer_without_repausing() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			let authority_account = account(170);
			let authority_pair = council_signing_pair(171);
			let signing_key = activate_test_minting_authority(
				authority_account.clone(),
				145,
				20_000,
				&council_signing_pair(172),
				&authority_pair,
				20_000,
				0,
			);
			let user = account(173);

			assert_ok!(Balances::mint_into(&user, 25_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x58),
				20_000,
			));
			let transfer_id = transfer_out_id(&user, 1);
			assert_ok!(CrosschainTransfer::collateralize_transfer(
				RuntimeOrigin::signed(authority_account.clone()),
				transfer_id,
				transfer_collateral_signature(&authority_pair, transfer_id, 20_000, 0),
				20_000,
				0,
			));

			let previous_gateway_activity_nonce =
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.expect("activation should seed gateway state")
					.gateway_activity_nonce;
			let unknown_signing_key = h160(0xad);
			let mut finalized_collateral =
				vec![(signing_key, 20_000, 0), (unknown_signing_key, 0, 0)];
			finalized_collateral.sort_by_key(|row| row.0);
			let proof = storage_proof(
				10,
				H256::repeat_byte(0x44),
				vec![transfer_out_of_argon_finalized_log(
					transfer_id,
					finalized_collateral,
					previous_gateway_activity_nonce.saturating_add(1),
					1,
				)],
			);
			let authority_balance_before = Balances::balance(&authority_account);

			GatewaySyncPauseBySourceChain::<Test>::insert(
				SourceChain::Ethereum,
				GatewaySyncPause {
					last_good_gateway_activity_nonce: previous_gateway_activity_nonce,
					failed_gateway_activity_nonce: previous_gateway_activity_nonce
						.saturating_add(1),
					reason: GatewaySyncPauseReason::MintingAuthorityNotFound,
				},
			);
			assert_ok!(CrosschainTransfer::unpause_gateway(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
			));
			assert_ok!(CrosschainTransfer::prove_gateway_activity_storage(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				previous_gateway_activity_nonce,
				proof,
			));

			let authority = MintingAuthoritiesBySigner::<Test>::get(signing_key)
				.expect("known authority should remain while deactivation is queued");
			assert_eq!(authority.gateway_remaining_microgon_collateral, 0);
			assert_eq!(authority.pending_reserved_microgon_collateral, 0);
			assert_eq!(Balances::balance(&authority_account), authority_balance_before + 300);
			assert_eq!(MintingAuthoritiesBySigner::<Test>::get(unknown_signing_key), None);
			assert!(!TransferOutById::<Test>::contains_key(transfer_id));
			assert!(PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum)
				.is_empty());
			assert_eq!(
				NonTerminalTransferOutCountByDestinationChain::<Test>::get(SourceChain::Ethereum),
				0,
			);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.expect("replayed finalization should advance gateway state")
					.gateway_activity_nonce,
				previous_gateway_activity_nonce.saturating_add(1),
			);
			assert_eq!(GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum), None);
		});
	}

	#[test]
	fn prove_gateway_activity_rolls_back_failed_finalized_activity_before_pausing() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			let council_account = account(170);
			let council_pair = council_signing_pair(171);
			let user = account(172);

			configure_single_member_ethereum_council(
				council_account.clone(),
				145,
				20_000,
				&council_pair,
			);
			assert_ok!(Balances::mint_into(&user, 25_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x58),
				20_000,
			));

			let transfer_id = transfer_out_id(&user, 1);
			let result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![transfer_out_of_argon_finalized_log(
					transfer_id,
					vec![(h160(0xad), 20_000, 0)],
					1,
					0,
				)])]),
			);

			assert!(matches!(result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum), None);
			assert_eq!(
				GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewaySyncPause {
					last_good_gateway_activity_nonce: 0,
					failed_gateway_activity_nonce: 1,
					reason: GatewaySyncPauseReason::MintingAuthorityNotFound,
				}),
			);
			assert_eq!(
				TransferOutById::<Test>::get(transfer_id).map(|transfer| transfer.amount),
				Some(20_000),
			);
			assert_eq!(
				PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum),
				vec![PendingCollateralizationRequest::<Test> {
					transfer_id,
					remaining_collateral: 20_000,
					remaining_minting_authority_tip: 300,
				}],
			);
			assert_eq!(
				NonTerminalTransferOutCountByDestinationChain::<Test>::get(SourceChain::Ethereum),
				1,
			);
			assert_eq!(
				PendingTransferOutCirculationByDestinationChain::<Test>::get(SourceChain::Ethereum)
					.argon_circulation,
				20_000,
			);
		});
	}

	#[test]
	fn prove_gateway_activity_rolls_back_finalized_activity_when_collateral_exceeds_remaining() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			let authority_account = account(175);
			let authority_pair = council_signing_pair(92);
			let signing_key = activate_test_minting_authority(
				authority_account.clone(),
				46,
				20_000,
				&council_signing_pair(93),
				&authority_pair,
				10_000,
				0,
			);
			let user = account(176);

			assert_ok!(Balances::mint_into(&user, 6_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x5a),
				5_000,
			));
			let transfer_id = transfer_out_id(&user, 1);
			assert_ok!(CrosschainTransfer::collateralize_transfer(
				RuntimeOrigin::signed(authority_account),
				transfer_id,
				transfer_collateral_signature(&authority_pair, transfer_id, 5_000, 0),
				5_000,
				0,
			));

			let result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				1,
				proof_batch(vec![activity_logs(vec![transfer_out_of_argon_finalized_log(
					transfer_id,
					vec![(signing_key, 11_000, 0)],
					2,
					1,
				)])]),
			);

			assert!(matches!(result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewayState::<Balance> {
					last_synced_source_block_time: None,
					gateway_activity_nonce: 1,
					argon_approvals_nonce: 1,
					argon_circulation: 0,
					argonot_circulation: 0,
				}),
			);
			assert_eq!(
				GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewaySyncPause {
					last_good_gateway_activity_nonce: 1,
					failed_gateway_activity_nonce: 2,
					reason: GatewaySyncPauseReason::MintingAuthorityMismatch,
				}),
			);

			let authority = MintingAuthoritiesBySigner::<Test>::get(signing_key)
				.expect("authority should remain registered");
			let transfer =
				TransferOutById::<Test>::get(transfer_id).expect("transfer should remain stored");
			assert_eq!(authority.gateway_remaining_microgon_collateral, 10_000);
			assert_eq!(authority.pending_reserved_microgon_collateral, 5_000);
			assert_eq!(transfer.state, TransferOutState::Ready);
			assert_eq!(transfer.total_attached_collateral, 5_000);
			assert_eq!(
				transfer
					.minting_authority_collateral_by_signer
					.get(&signing_key)
					.map(|row| row.microgon_collateral),
				Some(5_000),
			);
			assert_eq!(authority.active_pending_transfer_ids, vec![transfer_id],);
			assert!(PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum)
				.is_empty());
			assert_eq!(
				NonTerminalTransferOutCountByDestinationChain::<Test>::get(SourceChain::Ethereum),
				1,
			);
			assert_eq!(
				PendingTransferOutCirculationByDestinationChain::<Test>::get(SourceChain::Ethereum)
					.argon_circulation,
				5_000,
			);
		});
	}

	#[test]
	fn prove_gateway_activity_mints_unknown_finalized_principal_into_burn_account() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			let authority_account = account(179);
			let authority_pair = council_signing_pair(96);
			let signing_key = activate_test_minting_authority(
				authority_account.clone(),
				47,
				20_000,
				&council_signing_pair(97),
				&authority_pair,
				10_000,
				0,
			);
			let user = account(180);

			assert_ok!(Balances::mint_into(&user, 6_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x5c),
				5_000,
			));
			let local_transfer_id = transfer_out_id(&user, 1);
			let external_transfer_id = H256::repeat_byte(0x93);
			assert_ok!(CrosschainTransfer::collateralize_transfer(
				RuntimeOrigin::signed(authority_account.clone()),
				local_transfer_id,
				transfer_collateral_signature(&authority_pair, local_transfer_id, 5_000, 0),
				5_000,
				0,
			));
			let (argon_circulation, argonot_circulation) =
				current_gateway_circulation_after(None, Some((AssetKind::Argon, 5_000)));

			let result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				1,
				proof_batch(vec![activity_logs(vec![
					transfer_out_of_argon_finalized_log_with_circulation(
						external_transfer_id,
						AssetKind::Argon,
						5_000,
						vec![(signing_key, 5_000, 0)],
						2,
						1,
						argon_circulation,
						argonot_circulation,
					),
				])]),
			);

			assert!(matches!(result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum), None);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewayState::<Balance> {
					last_synced_source_block_time: None,
					gateway_activity_nonce: 2,
					argon_approvals_nonce: 1,
					argon_circulation: 5_000,
					argonot_circulation: 0,
				}),
			);
			assert_eq!(
				Balances::balance(&CrosschainTransfer::burn_account(SourceChain::Ethereum)),
				10_000,
			);
			let local_transfer = TransferOutById::<Test>::get(local_transfer_id)
				.expect("local transfer should remain after unrelated unknown finalization");
			assert!(TransferOutById::<Test>::get(external_transfer_id).is_none());
			assert_eq!(local_transfer.state, TransferOutState::Ready);
			assert_eq!(local_transfer.total_attached_collateral, 5_000);
			assert_eq!(local_transfer.minting_authority_collateral_by_signer.len(), 1);
			assert_eq!(encumbered_bond_microgons(&authority_account), 5_000);
		});
	}

	#[test]
	fn prove_gateway_activity_pauses_when_unknown_finalized_burn_cleanup_fails() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			let authority_account = account(179);
			let authority_pair = council_signing_pair(96);
			let signing_key = activate_test_minting_authority(
				authority_account.clone(),
				47,
				20_000,
				&council_signing_pair(97),
				&authority_pair,
				10_000,
				0,
			);
			let user = account(180);

			assert_ok!(Balances::mint_into(&user, 6_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x5c),
				5_000,
			));
			let local_transfer_id = transfer_out_id(&user, 1);
			let external_transfer_id = H256::repeat_byte(0x93);
			assert_ok!(CrosschainTransfer::collateralize_transfer(
				RuntimeOrigin::signed(authority_account.clone()),
				local_transfer_id,
				transfer_collateral_signature(&authority_pair, local_transfer_id, 5_000, 0),
				5_000,
				0,
			));
			crate::mock::EncumberedBondMicrogonsByAccount::mutate(|entries| {
				entries.insert(authority_account.clone(), 1_000);
			});
			let (argon_circulation, argonot_circulation) =
				current_gateway_circulation_after(None, Some((AssetKind::Argon, 5_000)));

			let result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				1,
				proof_batch(vec![activity_logs(vec![
					transfer_out_of_argon_finalized_log_with_circulation(
						external_transfer_id,
						AssetKind::Argon,
						5_000,
						vec![(signing_key, 5_000, 0)],
						2,
						1,
						argon_circulation,
						argonot_circulation,
					),
				])]),
			);

			assert!(matches!(result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewayState::<Balance> {
					last_synced_source_block_time: None,
					gateway_activity_nonce: 1,
					argon_approvals_nonce: 1,
					argon_circulation: 0,
					argonot_circulation: 0,
				}),
			);
			assert_eq!(
				GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewaySyncPause {
					last_good_gateway_activity_nonce: 1,
					failed_gateway_activity_nonce: 2,
					reason: GatewaySyncPauseReason::GatewayStateDrift,
				}),
			);
			assert_eq!(
				Balances::balance(&CrosschainTransfer::burn_account(SourceChain::Ethereum)),
				5_000,
			);
			let local_transfer = TransferOutById::<Test>::get(local_transfer_id)
				.expect("local transfer should remain after unknown finalization");
			assert!(TransferOutById::<Test>::get(external_transfer_id).is_none());
			assert_eq!(local_transfer.state, TransferOutState::Ready);
			assert_eq!(local_transfer.total_attached_collateral, 5_000);
			assert_eq!(local_transfer.minting_authority_collateral_by_signer.len(), 1);
			assert_eq!(encumbered_bond_microgons(&authority_account), 1_000);
		});
	}

	#[test]
	fn prove_gateway_activity_rolls_back_failed_canceled_activity_before_pausing() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			let council_account = account(177);
			let council_pair = council_signing_pair(94);
			let user = account(178);

			configure_single_member_ethereum_council(
				council_account.clone(),
				146,
				20_000,
				&council_pair,
			);
			assert_ok!(Balances::mint_into(&user, 25_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x5b),
				20_000,
			));

			let transfer_id = transfer_out_id(&user, 1);
			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			let _ = Balances::burn_from(
				&burn_account,
				20_000,
				Preservation::Expendable,
				Precision::Exact,
				Fortitude::Force,
			)
			.expect("draining the burn account should succeed in the mock");

			let result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![transfer_out_of_argon_canceled_log(
					transfer_id,
					1,
					0,
				)])]),
			);

			assert!(matches!(result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum), None);
			assert_eq!(
				GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewaySyncPause {
					last_good_gateway_activity_nonce: 0,
					failed_gateway_activity_nonce: 1,
					reason: GatewaySyncPauseReason::GatewayStateDrift,
				}),
			);
			assert_eq!(
				TransferOutById::<Test>::get(transfer_id).map(|transfer| transfer.amount),
				Some(20_000),
			);
			assert_eq!(
				PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum),
				vec![PendingCollateralizationRequest::<Test> {
					transfer_id,
					remaining_collateral: 20_000,
					remaining_minting_authority_tip: 300,
				}],
			);
			assert_eq!(
				NonTerminalTransferOutCountByDestinationChain::<Test>::get(SourceChain::Ethereum),
				1,
			);
			assert_eq!(
				PendingTransferOutCirculationByDestinationChain::<Test>::get(SourceChain::Ethereum)
					.argon_circulation,
				20_000,
			);
			assert_eq!(Balances::balance(&burn_account), 0);
			assert_eq!(
				Balances::balance_on_hold(
					&RuntimeHoldReason::CrosschainTransfer(
						HoldReason::TransferOutMintingAuthorityTip,
					),
					&user,
				),
				300,
			);
		});
	}

	#[test]
	fn prove_gateway_activity_pauses_without_advancing_and_refunds_submitter() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));

			let signing_key = council_signer(&council_signing_pair(55));
			let result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![minting_authority_activated_log(
					9_000,
					0,
					signing_key,
					account(56),
					1,
					1,
					H256::zero(),
					1,
					4,
				)])]),
			);

			assert!(matches!(result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum), None);
			assert_eq!(
				GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewaySyncPause {
					last_good_gateway_activity_nonce: 0,
					failed_gateway_activity_nonce: 1,
					reason: GatewaySyncPauseReason::GatewayStateDrift,
				}),
			);
			assert!(System::events().iter().any(|record| match &record.event {
				RuntimeEvent::CrosschainTransfer(Event::GatewaySyncPaused {
					source_chain: SourceChain::Ethereum,
					pause,
				}) => {
					*pause ==
						GatewaySyncPause {
							last_good_gateway_activity_nonce: 0,
							failed_gateway_activity_nonce: 1,
							reason: GatewaySyncPauseReason::GatewayStateDrift,
						}
				},
				_ => false,
			}));
		});

		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));
			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn_account, 10_000));

			GatewayStateBySourceChain::<Test>::insert(
				SourceChain::Ethereum,
				GatewayState::<Balance> {
					last_synced_source_block_time: None,
					gateway_activity_nonce: 0,
					argon_approvals_nonce: 0,
					argon_circulation: 10_000,
					argonot_circulation: 0,
				},
			);

			let recipient = account(57);
			let result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![transfer_to_argon_started_log(
					h160(0x21),
					h160(0x11),
					h160(0x31),
					1_250,
					destination_bytes(&recipient),
					1,
					0,
					0,
					0,
				)])]),
			);

			assert!(matches!(result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(Balances::balance(&recipient), 0);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewayState::<Balance> {
					last_synced_source_block_time: None,
					gateway_activity_nonce: 0,
					argon_approvals_nonce: 0,
					argon_circulation: 10_000,
					argonot_circulation: 0,
				}),
			);
			assert_eq!(
				GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewaySyncPause {
					last_good_gateway_activity_nonce: 0,
					failed_gateway_activity_nonce: 1,
					reason: GatewaySyncPauseReason::GatewayStateDrift,
				}),
			);
		});
	}

	#[test]
	fn prove_gateway_activity_rejects_empty_proof_inputs() {
		new_test_ext().execute_with(|| {
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					0,
					GatewayActivityReceiptProofBatch::<Test> {
						execution_block_proof: dummy_execution_block_proof(),
						blocks: Vec::new()
							.try_into()
							.expect("empty proof batch stays within pallet block bound"),
					},
				),
				Error::<Test>::NoGatewayProofBlocksProvided,
			);
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					0,
					proof_batch(vec![activity_logs(vec![])]),
				),
				Error::<Test>::NoGatewayActivitiesProvided,
			);
		});
	}

	#[test]
	fn prove_gateway_activity_accepts_anchor_target_block_number_for_anchor_path() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));
			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn_account, 10_000));
			let recipient = account(2);

			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				GatewayActivityReceiptProofBatch::<Test> {
					execution_block_proof: dummy_execution_block_proof(),
					blocks: vec![GatewayActivityReceiptProofBlock::<Test> {
						target_block_number: 0,
						receipt_proof: dummy_receipt_proof(),
						receipt_logs: activity_logs(vec![argon_activity_log(
							recipient.clone(),
							1,
							10
						)]),
					}]
					.try_into()
					.expect("single proof block stays within pallet block bound"),
				},
			),);
			assert_eq!(Balances::balance(&recipient), 10);
		});
	}

	#[test]
	fn gateway_pool_keys_bind_the_previous_nonce_for_both_proof_kinds() {
		new_test_ext().execute_with(|| {
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config()
			));
			let log = argon_activity_log(account(2), 1, 0);
			let calls = [
				RuntimeCall::CrosschainTransfer(Call::<Test>::prove_gateway_activity {
					source_chain: SourceChain::Ethereum,
					previous_gateway_activity_nonce: 0,
					proof_batch: proof_batch(vec![activity_logs(vec![log.clone()])]),
				}),
				RuntimeCall::CrosschainTransfer(Call::<Test>::prove_gateway_activity_storage {
					source_chain: SourceChain::Ethereum,
					previous_gateway_activity_nonce: 0,
					proof: storage_proof(10, H256::zero(), vec![log]),
				}),
			];

			for honest_call in calls {
				let mut future_cursor_copy = honest_call.clone();
				match &mut future_cursor_copy {
					RuntimeCall::CrosschainTransfer(
						Call::prove_gateway_activity { previous_gateway_activity_nonce, .. } |
						Call::prove_gateway_activity_storage {
							previous_gateway_activity_nonce,
							..
						},
					) => *previous_gateway_activity_nonce = 1,
					_ => unreachable!(),
				}

				// Future cursors remain admissible for ordered batches, but must not reserve
				// the pool slot of an identical proof that can execute at the current cursor.
				for call in [&honest_call, &future_cursor_copy] {
					assert_ok!(<CrosschainTransfer as CallTxValidityProvider<
						RuntimeCall,
						TestAccountId,
					>>::validate(call, Some(&account(1))));
				}
				let honest_key = <CrosschainTransfer as CallTxPoolKeyProvider<
					RuntimeCall,
					TestAccountId,
				>>::key_for(&honest_call, Some(&account(1)))
				.unwrap();
				assert_eq!(
					Some(honest_key.clone()),
					<CrosschainTransfer as CallTxPoolKeyProvider<RuntimeCall, TestAccountId>>::key_for(
						&honest_call,
						Some(&account(9)),
					)
				);
				assert_ne!(
					Some(honest_key),
					<CrosschainTransfer as CallTxPoolKeyProvider<RuntimeCall, TestAccountId>>::key_for(
						&future_cursor_copy,
						Some(&account(9)),
					)
				);
			}
		});
	}

	#[test]
	fn prove_gateway_activity_pool_key_uses_payload_not_signer() {
		new_test_ext().execute_with(|| {
			let first_call =
				RuntimeCall::CrosschainTransfer(Call::<Test>::prove_gateway_activity {
					source_chain: SourceChain::Ethereum,
					previous_gateway_activity_nonce: 0,
					proof_batch: proof_batch(vec![activity_logs(vec![argon_activity_log(
						account(2),
						1,
						1_250,
					)])]),
				});
			let retry_call =
				RuntimeCall::CrosschainTransfer(Call::<Test>::prove_gateway_activity {
					source_chain: SourceChain::Ethereum,
					previous_gateway_activity_nonce: 0,
					proof_batch: proof_batch(vec![activity_logs(vec![argon_activity_log(
						account(2),
						1,
						1_250,
					)])]),
				});
			let different_sender_same_nonce_call =
				RuntimeCall::CrosschainTransfer(Call::<Test>::prove_gateway_activity {
					source_chain: SourceChain::Ethereum,
					previous_gateway_activity_nonce: 0,
					proof_batch: proof_batch(vec![activity_logs(vec![
						transfer_to_argon_started_log(
							h160(0x21),
							h160(0x99),
							h160(0x31),
							1_250,
							destination_bytes(&account(2)),
							1,
							0,
							8_750,
							0,
						),
					])]),
				});
			let different_nonce_call =
				RuntimeCall::CrosschainTransfer(Call::<Test>::prove_gateway_activity {
					source_chain: SourceChain::Ethereum,
					previous_gateway_activity_nonce: 1,
					proof_batch: proof_batch(vec![activity_logs(vec![argon_activity_log(
						account(2),
						2,
						1_250,
					)])]),
				});

			let first_key = <CrosschainTransfer as CallTxPoolKeyProvider<
				RuntimeCall,
				TestAccountId,
			>>::key_for(&first_call, Some(&account(1)))
			.expect("prove_gateway_activity should publish a pool key");
			let retry_key = <CrosschainTransfer as CallTxPoolKeyProvider<
				RuntimeCall,
				TestAccountId,
			>>::key_for(&retry_call, Some(&account(9)))
			.expect("prove_gateway_activity retry should publish a pool key");
			let different_sender_same_nonce_key =
				<CrosschainTransfer as CallTxPoolKeyProvider<RuntimeCall, TestAccountId>>::key_for(
					&different_sender_same_nonce_call,
					Some(&account(9)),
				)
				.expect("prove_gateway_activity with same first nonce should publish a pool key");
			let different_nonce_key = <CrosschainTransfer as CallTxPoolKeyProvider<
				RuntimeCall,
				TestAccountId,
			>>::key_for(&different_nonce_call, Some(&account(1)))
			.expect("prove_gateway_activity with different nonce should publish a pool key");

			assert_eq!(first_key, retry_key);
			assert_ne!(first_key, different_sender_same_nonce_key);
			assert_ne!(first_key, different_nonce_key);
		});
	}

	#[test]
	fn prove_gateway_activity_validate_marks_stale_cases() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));

			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn_account, 10_000));

			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![argon_activity_log(account(2), 1, 500)])]),
			));

			let stale_call =
				RuntimeCall::CrosschainTransfer(Call::<Test>::prove_gateway_activity {
					source_chain: SourceChain::Ethereum,
					previous_gateway_activity_nonce: 0,
					proof_batch: proof_batch(vec![activity_logs(vec![argon_activity_log(
						account(3),
						2,
						750,
					)])]),
				});

			assert!(matches!(
			<CrosschainTransfer as CallTxValidityProvider<RuntimeCall, TestAccountId>>::validate(
				&stale_call,
				Some(&account(1)),
			),
			Err(TransactionValidityError::Invalid(InvalidTransaction::Stale))
		));
		});

		new_test_ext().execute_with(|| {
			GatewaySyncPauseBySourceChain::<Test>::insert(
				SourceChain::Ethereum,
				GatewaySyncPause {
					last_good_gateway_activity_nonce: 4,
					failed_gateway_activity_nonce: 5,
					reason: GatewaySyncPauseReason::GatewayStateDrift,
				},
			);

			let paused_call =
				RuntimeCall::CrosschainTransfer(Call::<Test>::prove_gateway_activity {
					source_chain: SourceChain::Ethereum,
					previous_gateway_activity_nonce: 4,
					proof_batch: proof_batch(vec![activity_logs(vec![argon_activity_log(
						account(3),
						5,
						750,
					)])]),
				});

			assert!(matches!(
			<CrosschainTransfer as CallTxValidityProvider<RuntimeCall, TestAccountId>>::validate(
				&paused_call,
				Some(&account(1)),
			),
			Err(TransactionValidityError::Invalid(InvalidTransaction::Stale))
		));
		});
	}

	#[test]
	fn prove_gateway_activity_expires_transfer_outs_once_synced_past_validity_block() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			let authority_account = account(201);
			let authority_pair = council_signing_pair(111);
			let signing_key = activate_test_minting_authority(
				authority_account.clone(),
				51,
				20_000,
				&council_signing_pair(112),
				&authority_pair,
				20_000,
				0,
			);
			let user = account(202);
			let hold_reason =
				RuntimeHoldReason::CrosschainTransfer(HoldReason::TransferOutMintingAuthorityTip);

			LatestExecutionBlockNumber::set(Some(1_000));
			assert_ok!(Balances::mint_into(&user, 6_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x71),
				5_000,
			));
			let transfer_id = transfer_out_id(&user, 1);
			assert_ok!(CrosschainTransfer::collateralize_transfer(
				RuntimeOrigin::signed(authority_account),
				transfer_id,
				transfer_collateral_signature(&authority_pair, transfer_id, 5_000, 0),
				5_000,
				0,
			));
			let valid_until_ethereum_block = TransferOutById::<Test>::get(transfer_id)
				.expect("transfer should remain stored")
				.valid_until_ethereum_block;
			let previous_gateway_activity_nonce =
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.expect("activation should seed gateway state")
					.gateway_activity_nonce;

			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				previous_gateway_activity_nonce,
				proof_batch_at_block(
					valid_until_ethereum_block.saturating_add(1),
					vec![activity_logs(vec![argon_activity_log(
						account(203),
						previous_gateway_activity_nonce.saturating_add(1),
						0,
					)])],
				),
			));

			let authority = MintingAuthoritiesBySigner::<Test>::get(signing_key)
				.expect("authority should stay registered");
			assert!(TransferOutById::<Test>::get(transfer_id).is_none());
			assert_eq!(Balances::balance(&user), 6_000);
			assert_eq!(Balances::balance_on_hold(&hold_reason, &user), 0);
			assert_eq!(
				PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum),
				vec![],
			);
			assert_eq!(
				NonTerminalTransferOutCountByDestinationChain::<Test>::get(SourceChain::Ethereum),
				0,
			);
			assert_eq!(
				PendingTransferOutCirculationByDestinationChain::<Test>::get(SourceChain::Ethereum)
					.argon_circulation,
				0,
			);
			assert_eq!(authority.pending_reserved_microgon_collateral, 0);
			assert!(authority.active_pending_transfer_ids.is_empty());
		});
	}

	#[test]
	fn prove_gateway_activity_auto_queues_deactivation_for_fully_depleted_authority() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			let authority_account = account(204);
			let authority_pair = council_signing_pair(113);
			let signing_key = activate_test_minting_authority(
				authority_account.clone(),
				52,
				20_000,
				&council_signing_pair(114),
				&authority_pair,
				12_000,
				0,
			);
			let user = account(205);

			assert_ok!(Balances::mint_into(&user, 13_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x72),
				12_000,
			));
			let transfer_id = transfer_out_id(&user, 1);
			assert_ok!(CrosschainTransfer::collateralize_transfer(
				RuntimeOrigin::signed(authority_account),
				transfer_id,
				transfer_collateral_signature(&authority_pair, transfer_id, 12_000, 0),
				12_000,
				0,
			));
			let previous_gateway_activity_nonce =
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.expect("activation should seed gateway state")
					.gateway_activity_nonce;

			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				previous_gateway_activity_nonce,
				proof_batch_at_block(
					10,
					vec![activity_logs(vec![transfer_out_of_argon_finalized_log(
						transfer_id,
						vec![(signing_key, 12_000, 0)],
						previous_gateway_activity_nonce.saturating_add(1),
						1,
					)])],
				),
			));

			let authority = MintingAuthoritiesBySigner::<Test>::get(signing_key)
				.expect("authority should remain registered while deactivation is queued");
			assert_eq!(authority.gateway_remaining_microgon_collateral, 0);
			assert_eq!(authority.state, MintingAuthorityState::Deactivating);
			assert_eq!(authority.deactivation_approval_queue_nonce, Some(2));
		});
	}

	#[test]
	fn prove_gateway_activity_ignores_auto_deactivation_failures_during_finalization() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			let authority_account = account(206);
			let authority_pair = council_signing_pair(115);
			let signing_key = activate_test_minting_authority(
				authority_account.clone(),
				53,
				20_000,
				&council_signing_pair(116),
				&authority_pair,
				12_000,
				0,
			);
			let user = account(207);

			assert_ok!(Balances::mint_into(&user, 13_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x73),
				12_000,
			));
			let transfer_id = transfer_out_id(&user, 1);
			assert_ok!(CrosschainTransfer::collateralize_transfer(
				RuntimeOrigin::signed(authority_account.clone()),
				transfer_id,
				transfer_collateral_signature(&authority_pair, transfer_id, 12_000, 0),
				12_000,
				0,
			));
			let previous_gateway_activity_nonce =
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.expect("activation should seed gateway state")
					.gateway_activity_nonce;

			ActiveGlobalIssuanceCouncilByDestinationChain::<Test>::remove(SourceChain::Ethereum);
			LatestQueuedCouncilHashByDestinationChain::<Test>::remove(SourceChain::Ethereum);

			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				previous_gateway_activity_nonce,
				proof_batch_at_block(
					10,
					vec![activity_logs(vec![transfer_out_of_argon_finalized_log(
						transfer_id,
						vec![(signing_key, 12_000, 0)],
						previous_gateway_activity_nonce.saturating_add(1),
						1,
					)])],
				),
			));

			assert_eq!(GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum), None);
			let authority = MintingAuthoritiesBySigner::<Test>::get(signing_key)
				.expect("authority should remain registered if best-effort deactivation fails");
			assert_eq!(authority.gateway_remaining_microgon_collateral, 0);
			assert_eq!(authority.state, MintingAuthorityState::Active);
			assert_eq!(authority.deactivation_approval_queue_nonce, None);
		});
	}

	#[test]
	fn prove_gateway_activity_keeps_log_results_when_expiration_cleanup_pauses_midway() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);

			let authority_account = account(208);
			let authority_pair = council_signing_pair(117);
			let signing_key = activate_test_minting_authority(
				authority_account.clone(),
				54,
				20_000,
				&council_signing_pair(118),
				&authority_pair,
				20_000,
				0,
			);
			let expired_user = account(209);
			let finalized_user = account(210);

			LatestExecutionBlockNumber::set(Some(1_000));
			assert_ok!(Balances::mint_into(&expired_user, 6_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(expired_user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x73),
				5_000,
			));
			let expired_transfer_id = transfer_out_id(&expired_user, 1);
			assert_ok!(CrosschainTransfer::collateralize_transfer(
				RuntimeOrigin::signed(authority_account.clone()),
				expired_transfer_id,
				transfer_collateral_signature(&authority_pair, expired_transfer_id, 5_000, 0),
				5_000,
				0,
			));

			assert_ok!(Balances::mint_into(&finalized_user, 6_000));
			assert_ok!(CrosschainTransfer::transfer_out(
				RuntimeOrigin::signed(finalized_user.clone()),
				SourceChain::Ethereum,
				AssetKind::Argon,
				h160(0x74),
				5_000,
			));
			let finalized_transfer_id = transfer_out_id(&finalized_user, 1);
			assert_ok!(CrosschainTransfer::collateralize_transfer(
				RuntimeOrigin::signed(authority_account.clone()),
				finalized_transfer_id,
				transfer_collateral_signature(&authority_pair, finalized_transfer_id, 5_000, 0),
				5_000,
				0,
			));

			let valid_until_ethereum_block = TransferOutById::<Test>::get(expired_transfer_id)
				.expect("expired transfer should remain stored")
				.valid_until_ethereum_block;
			let previous_gateway_activity_nonce =
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.expect("activation should seed gateway state")
					.gateway_activity_nonce;
			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			let _ = Balances::burn_from(
				&burn_account,
				6_000,
				Preservation::Expendable,
				Precision::Exact,
				Fortitude::Force,
			)
			.expect("draining the burn account should succeed in the mock");

			assert_ok!(CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				previous_gateway_activity_nonce,
				proof_batch_at_block(
					valid_until_ethereum_block.saturating_add(1),
					vec![activity_logs(vec![transfer_out_of_argon_finalized_log(
						finalized_transfer_id,
						vec![(signing_key, 5_000, 0)],
						previous_gateway_activity_nonce.saturating_add(1),
						1,
					)])],
				),
			));

			let gateway_state = GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
				.expect("finalized activity should still advance gateway state");
			assert_eq!(
				gateway_state.gateway_activity_nonce,
				previous_gateway_activity_nonce.saturating_add(1),
			);
			assert_eq!(gateway_state.argon_circulation, 5_000);

			let pause = GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum)
				.expect("expiration cleanup failure should pause sync");
			assert_eq!(
				pause.last_good_gateway_activity_nonce,
				previous_gateway_activity_nonce.saturating_add(1),
			);
			assert_eq!(
				pause.failed_gateway_activity_nonce,
				previous_gateway_activity_nonce.saturating_add(1),
			);
			assert_eq!(pause.reason, GatewaySyncPauseReason::GatewayStateDrift);
			assert!(TransferOutById::<Test>::get(finalized_transfer_id).is_none());
			assert_eq!(
				TransferOutById::<Test>::get(expired_transfer_id).map(|transfer| transfer.amount),
				Some(5_000),
			);
			assert_eq!(
				PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum),
				vec![],
			);
			assert_eq!(
				NonTerminalTransferOutCountByDestinationChain::<Test>::get(SourceChain::Ethereum),
				1,
			);
			let authority = MintingAuthoritiesBySigner::<Test>::get(signing_key)
				.expect("cleanup pause should keep the expired transfer reserved");
			assert_eq!(authority.pending_reserved_microgon_collateral, 5_000);
			assert_eq!(authority.active_pending_transfer_ids, vec![expired_transfer_id]);
		});
	}

	#[test]
	fn prove_gateway_activity_refunds_batch_that_advances_before_pausing() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));

			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn_account, 10_000));
			let recipient = account(2);
			let signing_key = council_signer(&council_signing_pair(55));

			let result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![
					argon_activity_log(recipient.clone(), 1, 500),
					minting_authority_activated_log(
						9_000,
						0,
						signing_key,
						account(56),
						1,
						1,
						H256::zero(),
						2,
						4,
					),
				])]),
			);

			assert!(matches!(result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(Balances::balance(&recipient), 500);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewayState::<Balance> {
					last_synced_source_block_time: None,
					gateway_activity_nonce: 1,
					argon_approvals_nonce: 0,
					argon_circulation: 9_500,
					argonot_circulation: 0,
				}),
			);
			assert_eq!(
				GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum),
				Some(GatewaySyncPause {
					last_good_gateway_activity_nonce: 1,
					failed_gateway_activity_nonce: 2,
					reason: GatewaySyncPauseReason::GatewayStateDrift,
				}),
			);
		});
	}

	#[test]
	fn prove_gateway_activity_accepts_contiguous_batch_across_proof_blocks() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));

			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn_account, 10_000));

			let first_recipient = account(2);
			let second_recipient = account(3);

			let result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![
					activity_logs(vec![argon_activity_log(first_recipient.clone(), 1, 500)]),
					activity_logs(vec![argon_activity_log_with_circulation(
						second_recipient.clone(),
						2,
						750,
						8_750,
						0,
					)]),
				]),
			);

			assert!(matches!(result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(Balances::balance(&first_recipient), 500);
			assert_eq!(Balances::balance(&second_recipient), 750);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.expect("gateway state should be written")
					.gateway_activity_nonce,
				2,
			);
			assert_eq!(
				ArgonFlowUpdates::get(),
				vec![(first_recipient.clone(), 500), (second_recipient.clone(), 750)],
			);
		});
	}

	#[test]
	fn prove_gateway_activity_accepts_multiple_logs_from_one_receipt_in_order() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));

			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn_account, 10_000));

			let first_recipient = account(10);
			let second_recipient = account(11);

			let result = CrosschainTransfer::prove_gateway_activity(
				RuntimeOrigin::signed(account(1)),
				SourceChain::Ethereum,
				0,
				proof_batch(vec![activity_logs(vec![
					argon_activity_log(first_recipient.clone(), 1, 400),
					argon_activity_log_with_circulation(second_recipient.clone(), 2, 600, 9_000, 0),
				])]),
			);

			assert!(matches!(result, Ok(post_info) if post_info.pays_fee == Pays::No));
			assert_eq!(Balances::balance(&first_recipient), 400);
			assert_eq!(Balances::balance(&second_recipient), 600);
			assert_eq!(
				GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
					.expect("gateway state should be written")
					.gateway_activity_nonce,
				2,
			);
			assert_eq!(
				ArgonFlowUpdates::get(),
				vec![(first_recipient.clone(), 400), (second_recipient.clone(), 600)],
			);
		});
	}

	#[test]
	fn prove_gateway_activity_rejects_invalid_batches_without_partial_settlement() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));

			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn_account, 10_000));

			let first_recipient = account(12);
			let second_recipient = account(13);

			assert_noop!(
				CrosschainTransfer::prove_gateway_activity(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					0,
					proof_batch(vec![activity_logs(vec![
						argon_activity_log(first_recipient.clone(), 2, 400),
						argon_activity_log(second_recipient.clone(), 1, 600),
					])]),
				),
				Error::<Test>::UnexpectedGatewayActivityNonce,
			);

			assert_eq!(Balances::balance(&first_recipient), 0);
			assert_eq!(Balances::balance(&second_recipient), 0);
			assert_eq!(GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum), None);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(&first_recipient),
				AccountTransferTotals::default(),
			);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(&second_recipient),
				AccountTransferTotals::default(),
			);
			assert!(
				!System::events()
					.iter()
					.any(|record| { matches!(record.event, RuntimeEvent::CrosschainTransfer(_)) }),
				"transactional batch failure should roll back crosschain events",
			);
			ProofVerificationRejectedTransactionIndexes::set(vec![1]);

			let first_recipient = account(14);
			let second_recipient = account(15);

			assert_noop!(
				CrosschainTransfer::prove_gateway_activity(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					0,
					proof_batch(vec![
						activity_logs_for_transaction_index(
							vec![argon_activity_log(first_recipient.clone(), 1, 500)],
							0,
						),
						activity_logs_for_transaction_index(
							vec![argon_activity_log_with_circulation(
								second_recipient.clone(),
								2,
								750,
								8_750,
								0,
							)],
							1,
						),
					]),
				),
				Error::<Test>::InvalidProof,
			);

			assert_eq!(Balances::balance(&first_recipient), 0);
			assert_eq!(Balances::balance(&second_recipient), 0);
			assert_eq!(GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum), None);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(&first_recipient),
				AccountTransferTotals::default(),
			);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(&second_recipient),
				AccountTransferTotals::default(),
			);
			assert!(
				!System::events()
					.iter()
					.any(|record| { matches!(record.event, RuntimeEvent::CrosschainTransfer(_)) }),
				"invalid later proof block should not leave partial crosschain events behind",
			);
			ProofVerificationRejectedTransactionIndexes::set(vec![]);

			let first_recipient = account(16);
			let second_recipient = account(17);

			assert_noop!(
				CrosschainTransfer::prove_gateway_activity(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					0,
					proof_batch(vec![activity_logs(vec![
						argon_activity_log(first_recipient.clone(), 1, 500),
						argon_activity_log_with_circulation(
							second_recipient.clone(),
							3,
							750,
							8_750,
							0
						),
					])]),
				),
				Error::<Test>::UnexpectedGatewayActivityNonce,
			);

			assert_eq!(Balances::balance(&first_recipient), 0);
			assert_eq!(Balances::balance(&second_recipient), 0);
			assert_eq!(GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum), None);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(&first_recipient),
				AccountTransferTotals::default(),
			);
			assert_eq!(
				TransferTotalsByAccount::<Test>::get(&second_recipient),
				AccountTransferTotals::default(),
			);
			assert!(
				!System::events()
					.iter()
					.any(|record| { matches!(record.event, RuntimeEvent::CrosschainTransfer(_)) }),
				"invalid later activity should not leave partial crosschain events behind",
			);
		});
	}

	#[test]
	fn prove_gateway_activity_rejects_unsupported_gateway() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));

			let recipient = account(4);
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					0,
					proof_batch(vec![activity_logs(vec![transfer_to_argon_started_log(
						h160(0x44),
						h160(0x11),
						h160(0x31),
						5,
						destination_bytes(&recipient),
						1,
						0,
						0,
						0,
					)])]),
				),
				Error::<Test>::UnsupportedGateway,
			);
		});
	}

	#[test]
	fn prove_gateway_activity_rejects_non_activity_and_malformed_logs_without_pausing() {
		let rejected_logs = [
			(
				EthereumLog {
					address: h160(0x21),
					topics: vec![
						H256::from(keccak_256(b"GuardianUpdated(address,address)")),
						H256::from_low_u64_be(1),
						H256::from_low_u64_be(2),
					]
					.try_into()
					.unwrap(),
					data: Vec::new().try_into().unwrap(),
				},
				Error::<Test>::InvalidGatewayActivity,
			),
			(
				EthereumLog {
					address: h160(0x21),
					topics: vec![H256::zero()].try_into().unwrap(),
					data: Vec::new().try_into().unwrap(),
				},
				Error::<Test>::InvalidGatewayActivity,
			),
			(
				EthereumLog {
					address: h160(0x21),
					topics: vec![H256::from(TransferToArgonStarted::SIGNATURE_HASH.0)]
						.try_into()
						.unwrap(),
					data: Vec::new().try_into().unwrap(),
				},
				Error::<Test>::InvalidTransferToArgonActivity,
			),
		];

		for (rejected_log, expected_error) in rejected_logs {
			let expected_error: DispatchError = expected_error.into();
			for valid_prefix_length in [0u64, 1] {
				new_test_ext().execute_with(|| {
					System::set_block_number(1);
					assert_ok!(CrosschainTransfer::set_chain_config(
						RuntimeOrigin::root(),
						SourceChain::Ethereum,
						chain_config(),
					));
					let burn = CrosschainTransfer::burn_account(SourceChain::Ethereum);
					assert_ok!(Balances::mint_into(&burn, 10_000));
					let mut logs = Vec::new();
					if valid_prefix_length > 0 {
						logs.push(argon_activity_log(account(2), 1, 100));
					}
					logs.push(rejected_log.clone());
					logs.push(argon_activity_log(account(3), valid_prefix_length + 2, 200));
					let proof = proof_batch(vec![activity_logs(logs)]);
					assert_noop!(
						CrosschainTransfer::prove_gateway_activity(
							RuntimeOrigin::signed(account(1)),
							SourceChain::Ethereum,
							0,
							proof.clone(),
						),
						expected_error,
					);
					assert!(GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum).is_none());
					assert_eq!(Balances::balance(&account(2)), 0);
					assert_eq!(Balances::balance(&account(3)), 0);
					assert_eq!(Balances::balance(&burn), 10_000);
					assert!(
						GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum).is_none()
					);

					assert_ok!(CrosschainTransfer::unpause_gateway(
						RuntimeOrigin::root(),
						SourceChain::Ethereum
					));
					assert_noop!(
						CrosschainTransfer::prove_gateway_activity(
							RuntimeOrigin::signed(account(1)),
							SourceChain::Ethereum,
							0,
							proof,
						),
						expected_error
					);
					assert_ok!(CrosschainTransfer::prove_gateway_activity(
						RuntimeOrigin::signed(account(1)),
						SourceChain::Ethereum,
						0,
						proof_batch(vec![activity_logs(vec![argon_activity_log(
							account(2),
							1,
							100
						)])]),
					));
					assert_eq!(Balances::balance(&account(2)), 100);
					assert_eq!(
						GatewayStateBySourceChain::<Test>::get(SourceChain::Ethereum)
							.unwrap()
							.gateway_activity_nonce,
						1
					);
					assert!(
						GatewaySyncPauseBySourceChain::<Test>::get(SourceChain::Ethereum).is_none()
					);
				});
			}
		}
	}

	#[test]
	fn prove_gateway_activity_rejects_invalid_gateway_activity_progression() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));

			let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			assert_ok!(Balances::mint_into(&burn_account, 10_000));

			let recipient = account(5);
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					1,
					proof_batch(vec![activity_logs(vec![argon_activity_log(
						recipient.clone(),
						1,
						10,
					)])]),
				),
				Error::<Test>::UnexpectedPreviousGatewayActivityNonce,
			);
			assert_noop!(
				CrosschainTransfer::prove_gateway_activity(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					0,
					proof_batch(vec![activity_logs(vec![argon_activity_log(
						recipient.clone(),
						2,
						10,
					)])]),
				),
				Error::<Test>::UnexpectedGatewayActivityNonce,
			);
		});
	}

	#[test]
	fn invalid_proof_from_provider_is_rejected() {
		new_test_ext().execute_with(|| {
			System::set_block_number(1);
			assert_ok!(CrosschainTransfer::set_chain_config(
				RuntimeOrigin::root(),
				SourceChain::Ethereum,
				chain_config(),
			));

			ProofVerificationAllowed::set(false);

			assert_noop!(
				CrosschainTransfer::prove_gateway_activity(
					RuntimeOrigin::signed(account(1)),
					SourceChain::Ethereum,
					0,
					proof_batch(vec![activity_logs(vec![argon_activity_log(account(8), 1, 100)])]),
				),
				Error::<Test>::InvalidProof,
			);
		});
	}

	fn advance_argon_block() {
		let block_number = System::block_number();
		AllPalletsWithSystem::on_finalize(block_number);
		let parent_hash = System::finalize().hash();
		let next_block_number = block_number + 1;
		System::reset_events();
		System::initialize(&next_block_number, &parent_hash, &Default::default());
		AllPalletsWithSystem::on_initialize(next_block_number);
		System::note_finished_initialize();
	}

	fn argon_activity_log(
		recipient: TestAccountId,
		gateway_activity_nonce: GatewayActivityNonce,
		amount: Balance,
	) -> EthereumLog {
		let (argon_circulation, argonot_circulation) =
			current_gateway_circulation_after(Some((AssetKind::Argon, amount)), None);
		argon_activity_log_with_circulation(
			recipient,
			gateway_activity_nonce,
			amount,
			argon_circulation,
			argonot_circulation,
		)
	}

	fn argon_activity_log_with_circulation(
		recipient: TestAccountId,
		gateway_activity_nonce: GatewayActivityNonce,
		amount: Balance,
		argon_circulation: Balance,
		argonot_circulation: Balance,
	) -> EthereumLog {
		transfer_to_argon_started_log(
			h160(0x21),
			h160(0x11),
			h160(0x31),
			amount,
			destination_bytes(&recipient),
			gateway_activity_nonce,
			0,
			argon_circulation,
			argonot_circulation,
		)
	}

	fn argonot_activity_log(
		recipient: TestAccountId,
		gateway_activity_nonce: GatewayActivityNonce,
		amount: Balance,
	) -> EthereumLog {
		let (argon_circulation, argonot_circulation) =
			current_gateway_circulation_after(Some((AssetKind::Argonot, amount)), None);
		transfer_to_argon_started_log(
			h160(0x21),
			h160(0x11),
			h160(0x32),
			amount,
			destination_bytes(&recipient),
			gateway_activity_nonce,
			0,
			argon_circulation,
			argonot_circulation,
		)
	}

	fn approval_hash_for_queue_nonce(queue_nonce: ArgonApprovalsNonce) -> H256 {
		CouncilApprovalQueueByDestinationChainAndNonce::<Test>::get(
			SourceChain::Ethereum,
			queue_nonce,
		)
		.expect("queued council approval should exist for the proven gateway activity")
		.approval_hash
	}

	fn global_issuance_council_rotated_log(
		council_hash: H256,
		approval_hash: H256,
		gateway_activity_nonce: GatewayActivityNonce,
		argon_approvals_nonce: ArgonApprovalsNonce,
	) -> EthereumLog {
		let (argon_circulation, argonot_circulation) =
			current_gateway_circulation_after(None, None);
		let event = GlobalIssuanceCouncilRotated {
			councilHash: alloy_primitives::B256::from(council_hash.0),
			approvalHash: alloy_primitives::B256::from(approval_hash.0),
			relayerArgonAccountId: destination_bytes(&account(46)).into(),
			gatewayState: contract_gateway_activity_state(
				gateway_activity_nonce,
				argon_approvals_nonce,
				argon_circulation,
				argonot_circulation,
			),
		};

		EthereumLog {
			address: h160(0x21),
			topics: vec![H256::from_slice(GlobalIssuanceCouncilRotated::SIGNATURE_HASH.as_slice())]
				.try_into()
				.expect("topics stay within Ethereum log topic bounds"),
			data: event
				.encode_data()
				.try_into()
				.expect("council rotation data stays within bounded log payload"),
		}
	}

	#[allow(clippy::too_many_arguments)]
	fn minting_authority_activated_log(
		microgon_collateral: Balance,
		micronot_collateral: Balance,
		destination_signing_key: H160,
		relayer_argon_account_id: TestAccountId,
		coactivation_count: u32,
		shared_signature_count: u32,
		approval_hash: H256,
		gateway_activity_nonce: GatewayActivityNonce,
		argon_approvals_nonce: ArgonApprovalsNonce,
	) -> EthereumLog {
		let (argon_circulation, argonot_circulation) =
			current_gateway_circulation_after(None, None);
		let mut data = Vec::with_capacity(320);
		data.extend_from_slice(&u128_word(microgon_collateral));
		data.extend_from_slice(&u128_word(micronot_collateral));
		data.extend_from_slice(&u64_word(coactivation_count as u64));
		data.extend_from_slice(&u64_word(shared_signature_count as u64));
		data.extend_from_slice(approval_hash.as_bytes());
		data.extend_from_slice(&destination_bytes(&relayer_argon_account_id));
		data.extend_from_slice(&u64_word(gateway_activity_nonce));
		data.extend_from_slice(&u64_word(argon_approvals_nonce));
		data.extend_from_slice(&u128_word(argon_circulation));
		data.extend_from_slice(&u128_word(argonot_circulation));

		EthereumLog {
			address: h160(0x21),
			topics: vec![
				H256::from_slice(MintingAuthorityActivated::SIGNATURE_HASH.as_slice()),
				indexed_address_word(destination_signing_key),
			]
			.try_into()
			.expect("topics stay within Ethereum log topic bounds"),
			data: data
				.try_into()
				.expect("minting-authority activation data stays within bounded log payload"),
		}
	}

	fn minting_authority_deactivated_log(
		microgon_collateral: Balance,
		micronot_collateral: Balance,
		destination_signing_key: H160,
		relayer_argon_account_id: TestAccountId,
		approval_hash: H256,
		gateway_activity_nonce: GatewayActivityNonce,
		argon_approvals_nonce: ArgonApprovalsNonce,
	) -> EthereumLog {
		let (argon_circulation, argonot_circulation) =
			current_gateway_circulation_after(None, None);
		let mut data = Vec::with_capacity(224);
		data.extend_from_slice(&u128_word(microgon_collateral));
		data.extend_from_slice(&u128_word(micronot_collateral));
		data.extend_from_slice(approval_hash.as_bytes());
		data.extend_from_slice(&destination_bytes(&relayer_argon_account_id));
		data.extend_from_slice(&u64_word(gateway_activity_nonce));
		data.extend_from_slice(&u64_word(argon_approvals_nonce));
		data.extend_from_slice(&u128_word(argon_circulation));
		data.extend_from_slice(&u128_word(argonot_circulation));

		EthereumLog {
			address: h160(0x21),
			topics: vec![
				H256::from_slice(MintingAuthorityDeactivated::SIGNATURE_HASH.as_slice()),
				indexed_address_word(destination_signing_key),
			]
			.try_into()
			.expect("topics stay within Ethereum log topic bounds"),
			data: data
				.try_into()
				.expect("minting-authority deactivation data stays within bounded log payload"),
		}
	}

	fn transfer_out_of_argon_finalized_log(
		transfer_id: H256,
		minting_collateral: Vec<(H160, Balance, Balance)>,
		gateway_activity_nonce: GatewayActivityNonce,
		argon_approvals_nonce: ArgonApprovalsNonce,
	) -> EthereumLog {
		let finalized_transfer = TransferOutById::<Test>::get(transfer_id)
			.expect("finalized transfer should still be present when building event");
		let (argon_circulation, argonot_circulation) = current_gateway_circulation_after(
			None,
			Some((finalized_transfer.asset, finalized_transfer.amount)),
		);
		transfer_out_of_argon_finalized_log_with_circulation(
			transfer_id,
			finalized_transfer.asset,
			finalized_transfer.amount,
			minting_collateral,
			gateway_activity_nonce,
			argon_approvals_nonce,
			argon_circulation,
			argonot_circulation,
		)
	}

	#[allow(clippy::too_many_arguments)]
	fn transfer_out_of_argon_finalized_log_with_circulation(
		transfer_id: H256,
		asset: AssetKind,
		amount: Balance,
		minting_collateral: Vec<(H160, Balance, Balance)>,
		gateway_activity_nonce: GatewayActivityNonce,
		argon_approvals_nonce: ArgonApprovalsNonce,
		argon_circulation: Balance,
		argonot_circulation: Balance,
	) -> EthereumLog {
		let event = ContractTransferOutOfArgonFinalized {
			transferId: alloy_primitives::B256::from(transfer_id.0),
			token: AlloyAddress::from_slice(
				match asset {
					AssetKind::Argon => h160(0x31),
					AssetKind::Argonot => h160(0x32),
				}
				.as_bytes(),
			),
			amount,
			mintingCollateral: minting_collateral
				.into_iter()
				.map(|(signing_key, microgon_collateral, micronot_collateral)| {
					ContractMintingAuthorityCollateral {
						signingKey: AlloyAddress::from_slice(signing_key.as_bytes()),
						microgonCollateral: microgon_collateral,
						micronotCollateral: micronot_collateral,
					}
				})
				.collect(),
			gatewayState: contract_gateway_activity_state(
				gateway_activity_nonce,
				argon_approvals_nonce,
				argon_circulation,
				argonot_circulation,
			),
		};

		EthereumLog {
			address: h160(0x21),
			topics: vec![H256::from_slice(
				ContractTransferOutOfArgonFinalized::SIGNATURE_HASH.as_slice(),
			)]
			.try_into()
			.expect("topics stay within Ethereum log topic bounds"),
			data: event
				.encode_data()
				.try_into()
				.expect("transfer-out finalized data stays within bounded log payload"),
		}
	}

	fn transfer_out_of_argon_canceled_log(
		transfer_id: H256,
		gateway_activity_nonce: GatewayActivityNonce,
		argon_approvals_nonce: ArgonApprovalsNonce,
	) -> EthereumLog {
		let (argon_circulation, argonot_circulation) =
			current_gateway_circulation_after(None, None);
		let event = ContractTransferOutOfArgonCanceled {
			transferId: alloy_primitives::B256::from(transfer_id.0),
			gatewayState: contract_gateway_activity_state(
				gateway_activity_nonce,
				argon_approvals_nonce,
				argon_circulation,
				argonot_circulation,
			),
		};

		EthereumLog {
			address: h160(0x21),
			topics: vec![H256::from_slice(
				ContractTransferOutOfArgonCanceled::SIGNATURE_HASH.as_slice(),
			)]
			.try_into()
			.expect("topics stay within Ethereum log topic bounds"),
			data: event
				.encode_data()
				.try_into()
				.expect("transfer-out canceled data stays within bounded log payload"),
		}
	}

	#[allow(clippy::too_many_arguments)]
	fn transfer_to_argon_started_log(
		gateway: H160,
		from: H160,
		token: H160,
		amount: Balance,
		destination: [u8; 32],
		gateway_activity_nonce: GatewayActivityNonce,
		argon_approvals_nonce: ArgonApprovalsNonce,
		argon_circulation: Balance,
		argonot_circulation: Balance,
	) -> EthereumLog {
		let mut data = Vec::with_capacity(192);
		data.extend_from_slice(&u128_word(amount));
		data.extend_from_slice(&destination);
		data.extend_from_slice(&u64_word(gateway_activity_nonce));
		data.extend_from_slice(&u64_word(argon_approvals_nonce));
		data.extend_from_slice(&u128_word(argon_circulation));
		data.extend_from_slice(&u128_word(argonot_circulation));

		EthereumLog {
			address: gateway,
			topics: vec![
				H256::from_slice(TransferToArgonStarted::SIGNATURE_HASH.as_slice()),
				indexed_address_word(from),
				indexed_address_word(token),
			]
			.try_into()
			.expect("topics stay within Ethereum log topic bounds"),
			data: data
				.try_into()
				.expect("transfer-to-argon event data stays within bounded log payload"),
		}
	}

	fn current_gateway_circulation_after(
		decrease: Option<(AssetKind, Balance)>,
		increase: Option<(AssetKind, Balance)>,
	) -> (Balance, Balance) {
		let burn_account = CrosschainTransfer::burn_account(SourceChain::Ethereum);
		let pending =
			PendingTransferOutCirculationByDestinationChain::<Test>::get(SourceChain::Ethereum);
		let mut argon_circulation =
			Balances::balance(&burn_account).saturating_sub(pending.argon_circulation);
		let mut argonot_circulation =
			Ownership::balance(&burn_account).saturating_sub(pending.argonot_circulation);

		if let Some((asset, amount)) = decrease {
			match asset {
				AssetKind::Argon => argon_circulation = argon_circulation.saturating_sub(amount),
				AssetKind::Argonot =>
					argonot_circulation = argonot_circulation.saturating_sub(amount),
			}
		}

		if let Some((asset, amount)) = increase {
			match asset {
				AssetKind::Argon => argon_circulation = argon_circulation.saturating_add(amount),
				AssetKind::Argonot =>
					argonot_circulation = argonot_circulation.saturating_add(amount),
			}
		}

		(argon_circulation, argonot_circulation)
	}

	fn contract_gateway_activity_state(
		gateway_activity_nonce: GatewayActivityNonce,
		argon_approvals_nonce: ArgonApprovalsNonce,
		argon_circulation: Balance,
		argonot_circulation: Balance,
	) -> ContractGatewayActivityState {
		ContractGatewayActivityState {
			gatewayActivityNonce: gateway_activity_nonce,
			argonApprovalsNonce: argon_approvals_nonce,
			argonCirculation: argon_circulation,
			argonotCirculation: argonot_circulation,
		}
	}

	fn activity_logs(
		logs: Vec<EthereumLog>,
	) -> BoundedVec<EthereumReceiptLog, MaxActivitiesPerReceiptProof> {
		activity_logs_for_transaction_index(logs, 0)
	}

	fn activity_logs_for_transaction_index(
		logs: Vec<EthereumLog>,
		transaction_index: u64,
	) -> BoundedVec<EthereumReceiptLog, MaxActivitiesPerReceiptProof> {
		logs.into_iter()
			.map(|event_log| EthereumReceiptLog { transaction_index, event_log })
			.collect::<Vec<_>>()
			.try_into()
			.expect("test gateway activity logs stay within pallet bound")
	}

	fn proof_batch(
		log_blocks: Vec<BoundedVec<EthereumReceiptLog, MaxActivitiesPerReceiptProof>>,
	) -> GatewayActivityReceiptProofBatch<Test> {
		proof_batch_at_block(0, log_blocks)
	}

	fn proof_batch_at_block(
		target_block_number: u64,
		log_blocks: Vec<BoundedVec<EthereumReceiptLog, MaxActivitiesPerReceiptProof>>,
	) -> GatewayActivityReceiptProofBatch<Test> {
		GatewayActivityReceiptProofBatch::<Test> {
			execution_block_proof: dummy_execution_block_proof(),
			blocks: log_blocks
				.into_iter()
				.map(|receipt_logs| GatewayActivityReceiptProofBlock::<Test> {
					target_block_number,
					receipt_proof: dummy_receipt_proof(),
					receipt_logs,
				})
				.collect::<Vec<_>>()
				.try_into()
				.expect("test gateway proof blocks stay within pallet bound"),
		}
	}

	fn dummy_execution_block_proof() -> EthereumExecutionBlockProof {
		EthereumExecutionBlockProof {
			anchor_block_hash: H256::repeat_byte(1),
			target_to_anchor_header_chain: Vec::new()
				.try_into()
				.expect("empty header chain stays within bounds"),
		}
	}

	fn dummy_receipt_proof() -> EthereumCombinedReceiptProof {
		EthereumCombinedReceiptProof {
			nodes: vec![vec![1u8].try_into().expect("tiny receipt proof node stays within bounds")]
				.try_into()
				.expect("single-node receipt proof stays within bounds"),
			receipts: vec![EthereumReceiptProofReceipt {
				transaction_index: 0,
				node_indexes: vec![0]
					.try_into()
					.expect("single node index stays within bounded receipt proof refs"),
			}]
			.try_into()
			.expect("single receipt reference stays within bounded receipt proof count"),
		}
	}
}

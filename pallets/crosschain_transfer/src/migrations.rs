use crate::*;
use alloc::collections::BTreeSet;
use argon_primitives::{AccountSecurityProvider, GatewayTransferObserverWeightInfo};
use frame_support::{
	migrations::VersionedMigration, storage::with_storage_layer, traits::UncheckedOnRuntimeUpgrade,
};

/// Refund operator-group requests with no authority signatures stored on chain.
pub type MigrateToV6<T, OperatorVaults, Wallets> = VersionedMigration<
	5,
	6,
	Upgrade<T, OperatorVaults, Wallets>,
	Pallet<T>,
	<T as frame_system::Config>::DbWeight,
>;

pub struct Upgrade<T, OperatorVaults, Wallets>(PhantomData<(T, OperatorVaults, Wallets)>);

impl<T, OperatorVaults, Wallets> UncheckedOnRuntimeUpgrade for Upgrade<T, OperatorVaults, Wallets>
where
	T: Config,
	OperatorVaults: Get<Vec<T::AccountId>>,
	Wallets: AccountSecurityProvider<T::AccountId>,
{
	fn on_runtime_upgrade() -> Weight {
		let vaults = OperatorVaults::get();
		let mut weight = T::DbWeight::get().reads(vaults.len() as u64 + 2);
		let mut operator_wallets = BTreeSet::new();
		for vault in vaults {
			let (wallets, lookup_weight) = Wallets::linked_accounts_with_weight(&vault);
			operator_wallets.extend(wallets);
			weight.saturating_accrue(lookup_weight);
		}

		let requests = TransferOutById::<T>::iter().collect::<Vec<_>>();
		weight.saturating_accrue(T::DbWeight::get().reads(requests.len() as u64));
		for (id, transfer) in requests {
			if !transfer.minting_authority_collateral_by_signer.is_empty() {
				continue
			}
			if !operator_wallets.contains(&transfer.argon_account_id) {
				continue
			}

			// Cancellation removes the request before refunding. Roll back a failed refund
			// so normal gateway settlement or expiry can still resolve the intact request.
			if let Err(error) = with_storage_layer(|| {
				Pallet::<T>::cancel_transfer_out_from_gateway(transfer.destination_chain, id)
			}) {
				log::error!(target: "runtime::crosschain-transfer", "Operator transfer cancellation failed for {id:?}: {error:?}");
			}
			weight.saturating_accrue(weights::pending_transfer_cleanup::<T>(1));
			weight
				.saturating_accrue(weights::GatewayObserverWeights::<T>::on_transfer_out_refunded());
		}
		weight
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, sp_runtime::TryRuntimeError> {
		let snapshot: Snapshot<T> = (
			TransferOutById::<T>::iter().collect(),
			PendingCollateralizationRequestsByChain::<T>::iter().collect(),
			MintingAuthoritiesBySigner::<T>::iter()
				.collect::<Vec<_>>()
				.using_encoded(sp_core::hashing::blake2_256),
		);
		Ok(snapshot.encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), sp_runtime::TryRuntimeError> {
		let (requests, mut queues, authorities) = Snapshot::<T>::decode(&mut state.as_slice())
			.map_err(|_| "invalid operator cancellation snapshot")?;
		let operator_wallets = OperatorVaults::get()
			.iter()
			.flat_map(Wallets::linked_accounts)
			.collect::<BTreeSet<_>>();
		let previous_count = requests.len();
		let mut cancelled = BTreeSet::new();
		for (id, transfer) in requests {
			if transfer.minting_authority_collateral_by_signer.is_empty() &&
				operator_wallets.contains(&transfer.argon_account_id)
			{
				ensure!(
					!TransferOutById::<T>::contains_key(id),
					"unsigned operator request was not refunded"
				);
				cancelled.insert(id);
			} else {
				let current = TransferOutById::<T>::get(id);
				ensure!(
					current.as_ref().map(Encode::encode) == Some(transfer.encode()),
					"signed or nonoperator request changed"
				);
			}
		}
		ensure!(
			TransferOutById::<T>::iter().count() == previous_count - cancelled.len(),
			"unexpected request count"
		);
		for (_, requests) in &mut queues {
			requests.retain(|request| !cancelled.contains(&request.transfer_id));
		}
		ensure!(
			PendingCollateralizationRequestsByChain::<T>::iter().collect::<Vec<_>>() == queues,
			"approval queue differs"
		);
		ensure!(
			MintingAuthoritiesBySigner::<T>::iter()
				.collect::<Vec<_>>()
				.using_encoded(sp_core::hashing::blake2_256) ==
				authorities,
			"authority reservations changed"
		);
		Ok(())
	}
}

#[cfg(feature = "try-runtime")]
type Snapshot<T> = (
	Vec<(H256, TransferOutOfArgon<T>)>,
	Vec<(
		SourceChain,
		BoundedVec<
			PendingCollateralizationRequest<T>,
			<T as Config>::MaxPendingTransferOutsPerDestinationChain,
		>,
	)>,
	[u8; 32],
);

#[cfg(test)]
mod tests {
	use super::*;
	use crate::tests::*;
	use frame_support::traits::OnRuntimeUpgrade;
	use pallet_account_commitments::{
		CommitmentsByDefaultAccount, PendingWithdrawalsByTransferId, WithdrawalTransferId,
	};

	type Migration = MigrateToV6<Test, MigrationOperatorVaults, MigrationAccountSecurity>;

	#[test]
	fn migration_refunds_unsigned_operator_wallets_and_preserves_every_signed_request() {
		for asset in [AssetKind::Argon, AssetKind::Argonot] {
			new_test_ext().execute_with(|| {
				let vault = account(70);
				let fee = account(71);
				let outsider = account(72);
				let authority = account(69);
				let pair = council_signing_pair(87);
				let signer = activate_test_minting_authority(
					authority.clone(),
					44,
					100_000,
					&council_signing_pair(88),
					&pair,
					100_000,
					100_000,
				);
				MigrationOperatorVaults::set(vec![vault.clone()]);
				OperatorFinancialWallets::set(
					[(vault.clone(), vec![vault.clone(), fee.clone()])].into(),
				);
				assert_ok!(AccountCommitments::activate(RuntimeOrigin::root()));
				for (wallet, balance) in [(&vault, 100_000), (&fee, 120_000), (&outsider, 140_000)]
				{
					assert_ok!(Balances::mint_into(wallet, balance));
					assert_ok!(Ownership::mint_into(wallet, balance));
					assert_ok!(AccountCommitments::on_transfer_in(wallet, asset, 100_000));
				}
				for wallet in [&vault, &fee, &fee, &vault, &outsider] {
					assert_ok!(AccountCommitments::dispatch(
						RuntimeCall::CrosschainTransfer(Call::transfer_out {
							destination_chain: SourceChain::Ethereum,
							asset,
							destination_account: h160(0x49),
							amount: 20_000,
						}),
						RuntimeOrigin::signed(wallet.clone()),
						false
					));
				}
				let unsigned = [transfer_out_id(&vault, 1), transfer_out_id(&fee, 1)];
				let partial = transfer_out_id(&fee, 2);
				let ready = transfer_out_id(&vault, 2);
				let other = transfer_out_id(&outsider, 1);
				for (id, amount) in [(partial, 10_000), (ready, 20_000)] {
					let (argons, argonots) = match asset {
						AssetKind::Argon => (amount, 0),
						AssetKind::Argonot => (0, amount),
					};
					assert_ok!(CrosschainTransfer::collateralize_transfer(
						RuntimeOrigin::signed(authority.clone()),
						id,
						transfer_collateral_signature(&pair, id, argons, argonots),
						argons,
						argonots
					));
				}
				let signed = [partial, ready, other]
					.map(|id| TransferOutById::<Test>::get(id).unwrap().encode());
				let reservations = MintingAuthoritiesBySigner::<Test>::get(signer);
				StorageVersion::new(5).put::<CrosschainTransfer>();
				#[cfg(feature = "try-runtime")]
				let snapshot = Migration::pre_upgrade().unwrap();
				Migration::on_runtime_upgrade();
				#[cfg(feature = "try-runtime")]
				assert_ok!(Migration::post_upgrade(snapshot));

				for id in unsigned {
					assert!(!TransferOutById::<Test>::contains_key(id));
					assert!(!PendingWithdrawalsByTransferId::<Test>::contains_key(
						WithdrawalTransferId::Gateway(id)
					));
				}
				assert_eq!(
					[partial, ready, other]
						.map(|id| TransferOutById::<Test>::get(id).unwrap().encode()),
					signed
				);
				assert_eq!(MintingAuthoritiesBySigner::<Test>::get(signer), reservations);
				for (wallet, initial) in [(&vault, 100_000), (&fee, 120_000), (&outsider, 140_000)]
				{
					let (argons, argonots) = match asset {
						AssetKind::Argon => (initial - 20_300, initial),
						AssetKind::Argonot => (initial, initial - 20_300),
					};
					assert_eq!(Balances::balance(wallet), argons);
					assert_eq!(Ownership::balance(wallet), argonots);
					let record = CommitmentsByDefaultAccount::<Test>::get(wallet);
					assert_eq!(record.reserved_withdrawable_value_in_microgons, 20_300);
					assert_eq!(record.transfer_out_value_in_microgons, 0);
				}
				assert_eq!(
					NonTerminalTransferOutCountByDestinationChain::<Test>::get(
						SourceChain::Ethereum
					),
					3
				);
				let queue =
					PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum);
				assert!(queue.iter().all(|request| !unsigned.contains(&request.transfer_id)));
				assert_eq!(RefundedTransfers::get().len(), 2);
				Migration::on_runtime_upgrade();
				assert_eq!(RefundedTransfers::get().len(), 2);
			});
		}
	}

	#[test]
	fn failed_cancellation_keeps_the_request_and_accounting_for_normal_expiry() {
		new_test_ext().execute_with(|| {
			configure_single_member_ethereum_council(
				account(10),
				1,
				20_000,
				&council_signing_pair(20),
			);
			let operator = account(70);
			MigrationOperatorVaults::set(vec![operator.clone()]);
			assert_ok!(Balances::mint_into(&operator, 100_000));
			assert_ok!(AccountCommitments::activate(RuntimeOrigin::root()));
			assert_ok!(AccountCommitments::on_transfer_in(&operator, AssetKind::Argon, 100_000));
			assert_ok!(AccountCommitments::dispatch(
				RuntimeCall::CrosschainTransfer(Call::transfer_out {
					destination_chain: SourceChain::Ethereum,
					asset: AssetKind::Argon,
					destination_account: h160(0x49),
					amount: 20_000,
				}),
				RuntimeOrigin::signed(operator.clone()),
				false
			));
			let id = transfer_out_id(&operator, 1);
			let request = TransferOutById::<Test>::get(id).unwrap();
			let pending =
				PendingWithdrawalsByTransferId::<Test>::get(WithdrawalTransferId::Gateway(id));
			let accounting = CommitmentsByDefaultAccount::<Test>::get(&operator);
			let queue = PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum);
			let balance = Balances::balance(&operator);
			let burn = CrosschainTransfer::burn_account(SourceChain::Ethereum);
			let liquidity = Balances::balance(&burn);
			assert_ok!(Balances::burn_from(
				&burn,
				liquidity,
				Preservation::Expendable,
				Precision::Exact,
				Fortitude::Force
			));
			StorageVersion::new(5).put::<CrosschainTransfer>();
			#[cfg(feature = "try-runtime")]
			let snapshot = Migration::pre_upgrade().unwrap();
			Migration::on_runtime_upgrade();
			#[cfg(feature = "try-runtime")]
			assert!(Migration::post_upgrade(snapshot).is_err());
			assert_eq!(
				TransferOutById::<Test>::get(id).as_ref().map(Encode::encode),
				Some(request.encode())
			);
			assert_eq!(
				PendingWithdrawalsByTransferId::<Test>::get(WithdrawalTransferId::Gateway(id)),
				pending
			);
			assert_eq!(CommitmentsByDefaultAccount::<Test>::get(&operator), accounting);
			assert_eq!(
				PendingCollateralizationRequestsByChain::<Test>::get(SourceChain::Ethereum),
				queue
			);
			assert_eq!(Balances::balance(&operator), balance);
			assert!(RefundedTransfers::get().is_empty());

			assert_ok!(Balances::mint_into(&burn, liquidity));
			assert_ok!(CrosschainTransfer::expire_transfer_outs_through_block(
				SourceChain::Ethereum,
				request.valid_until_ethereum_block + 1
			));
			assert!(!TransferOutById::<Test>::contains_key(id));
			assert_eq!(Balances::balance(&operator), 100_000);
			assert_eq!(
				CommitmentsByDefaultAccount::<Test>::get(&operator)
					.reserved_withdrawable_value_in_microgons,
				0
			);
		});
	}
}

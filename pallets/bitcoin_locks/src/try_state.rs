use crate::{pallet::STORAGE_VERSION, *};

pub(crate) fn check<T: Config>() -> Result<(), sp_runtime::TryRuntimeError> {
	ensure!(
		StorageVersion::get::<Pallet<T>>() == STORAGE_VERSION,
		"Bitcoin Locks storage must be migrated before checking its state"
	);

	for (lock_id, lock) in LocksById::<T>::iter() {
		ensure!(
			LockIdsByOwnerAccount::<T>::contains_key(&lock.owner_account, lock_id),
			"Bitcoin Lock is missing its owner index"
		);
		ensure!(
			LockIdsByVaultId::<T>::contains_key(lock.vault_id, lock_id),
			"Bitcoin Lock is missing its vault index"
		);

		let funded_satoshis = lock
			.funding_utxos
			.values()
			.try_fold(0u64, |sum, amount| sum.checked_add(*amount))
			.ok_or("Bitcoin Lock funding UTXO sum overflows")?;
		ensure!(
			funded_satoshis == lock.funded_satoshis,
			"Bitcoin Lock funding UTXOs disagree with its funded satoshis"
		);
		ensure!(
			lock.fissioned_satoshis <= lock.funded_satoshis,
			"Bitcoin Lock Fissions exceed its funded satoshis"
		);
	}

	for (owner, lock_id, ()) in LockIdsByOwnerAccount::<T>::iter() {
		let lock = LocksById::<T>::get(lock_id)
			.ok_or("Bitcoin Lock owner index references a missing Lock")?;
		ensure!(lock.owner_account == owner, "Bitcoin Lock owner index references the wrong owner");
	}
	for (vault_id, lock_id, ()) in LockIdsByVaultId::<T>::iter() {
		let lock = LocksById::<T>::get(lock_id)
			.ok_or("Bitcoin Lock vault index references a missing Lock")?;
		ensure!(lock.vault_id == vault_id, "Bitcoin Lock vault index references the wrong vault");
	}

	for (lock_id, request) in LockRolloverRequestsById::<T>::iter() {
		check_rollover_request::<T>(lock_id, &request)?;
		ensure!(
			LockRolloverExpirationsByBitcoinHeight::<T>::get(request.expires_at_bitcoin_height)
				.contains(&lock_id),
			"Rollover request is missing its expiry index"
		);
		if let Some(previous) = LockRolloverAcceptancesById::<T>::get(lock_id) {
			ensure!(
				previous.repaid_bitcoin_network_fee >= request.bitcoin_network_fee,
				"Pending rollover fee exceeds its completed repayment"
			);
			ensure!(
				request.successor_lock_id == previous.request.successor_lock_id,
				"Fee update changes the successor"
			);
			ensure!(
				request.bitcoin_network_fee > previous.request.bitcoin_network_fee,
				"Fee update does not increase the accepted fee"
			);
		}
	}
	for (lock_id, accepted) in LockRolloverAcceptancesById::<T>::iter() {
		let request = &accepted.request;
		check_rollover_request::<T>(lock_id, request)?;
		ensure!(
			accepted.repaid_bitcoin_network_fee >= request.bitcoin_network_fee,
			"Accepted rollover fee exceeds its completed repayment"
		);
		let predecessor = LocksById::<T>::get(lock_id).ok_or("Accepted predecessor is missing")?;
		let satoshis = predecessor
			.funded_satoshis
			.checked_sub(request.bitcoin_network_fee)
			.ok_or("Accepted fee exceeds its inputs")?;
		ensure!(
			predecessor.fissioned_satoshis <= satoshis,
			"Accepted rollover has not repaid enough Bitcoin for its fee"
		);
	}

	for (successor_lock_id, predecessor_lock_id) in
		LockRolloverPredecessorBySuccessorId::<T>::iter()
	{
		let pending = LockRolloverRequestsById::<T>::get(predecessor_lock_id)
			.is_some_and(|request| request.successor_lock_id == successor_lock_id);
		let accepted = LockRolloverAcceptancesById::<T>::get(predecessor_lock_id)
			.is_some_and(|entry| entry.request.successor_lock_id == successor_lock_id);
		ensure!(pending || accepted, "Rollover successor index references no proposal");
	}
	for (lock_id, settlement) in PendingLockRolloverSettlements::<T>::iter() {
		ensure!(
			LockRolloverAcceptancesById::<T>::contains_key(lock_id),
			"Rollover settlement is missing its accepted request"
		);
		ensure!(
			Pallet::<T>::is_rollover_funding(
				lock_id,
				&settlement.utxo_ref,
				settlement.satoshis,
				settlement.bitcoin_height
			)?,
			"Rollover settlement does not match its frozen inputs and fee ceiling"
		);
		ensure!(
			PendingLockExpirations::<T>::contains_key(lock_id),
			"Failed rollover settlement is missing its retry"
		);
	}
	for (height, lock_ids) in LockRolloverExpirationsByBitcoinHeight::<T>::iter() {
		for lock_id in lock_ids {
			ensure!(
				LockRolloverRequestsById::<T>::get(lock_id)
					.is_some_and(|request| request.expires_at_bitcoin_height == height),
				"Rollover expiry index references a missing request"
			);
		}
	}
	Ok(())
}

fn check_rollover_request<T: Config>(
	lock_id: BitcoinLockId,
	request: &LockRolloverRequest<T>,
) -> Result<(), sp_runtime::TryRuntimeError> {
	let predecessor = LocksById::<T>::get(lock_id).ok_or("Rollover predecessor Lock is missing")?;
	ensure!(
		predecessor.fissioned_satoshis <=
			predecessor.funded_satoshis.saturating_sub(request.bitcoin_network_fee),
		"Rollover has not repaid enough Bitcoin for its fee"
	);
	let successor = LocksById::<T>::get(request.successor_lock_id)
		.ok_or("Rollover successor Lock is missing")?;
	ensure!(
		predecessor.owner_account == successor.owner_account,
		"Rollover changes the Lock owner"
	);
	ensure!(predecessor.vault_id == successor.vault_id, "Rollover changes the Vault");
	ensure!(
		predecessor.owner_pubkey == successor.owner_pubkey,
		"Rollover changes the owner Bitcoin key"
	);
	ensure!(
		predecessor.vault_pubkey == successor.vault_pubkey,
		"Rollover changes the Vault Bitcoin key"
	);
	ensure!(
		predecessor.vault_claim_pubkey == successor.vault_claim_pubkey,
		"Rollover changes the Vault claim key"
	);
	ensure!(
		successor.vault_claim_height > predecessor.vault_claim_height,
		"Rollover does not extend the claim height"
	);
	ensure!(successor.fissioned_satoshis == 0, "Pending successor has active Fissions");
	ensure!(successor.funded_satoshis == 0, "Pending successor has active funding");
	ensure!(
		successor.cosigner_guarantee.guaranteed_microgons.is_zero(),
		"Pending successor owns collateral"
	);
	ensure!(
		successor.cosigner_guarantee.basis.satoshis == 0,
		"Pending successor owns guarantee capacity"
	);
	ensure!(
		LockRolloverPredecessorBySuccessorId::<T>::get(request.successor_lock_id) == Some(lock_id),
		"Rollover successor index disagrees with its request"
	);
	let releaser = Pallet::<T>::create_rollover_releaser(
		&predecessor,
		successor.utxo_script_pubkey.into(),
		request.bitcoin_network_fee,
	)?;
	ensure!(
		releaser.psbt.unsigned_tx.compute_txid() == request.expected_transaction_id.clone().into(),
		"Rollover transaction no longer matches its frozen inputs and successor"
	);
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::mock::*;
	use argon_primitives::bitcoin::{CompressedBitcoinPubkey, SATOSHIS_PER_BITCOIN};
	use frame_support::traits::Hooks;

	#[test]
	fn try_state_detects_missing_and_stale_lock_indexes() {
		set_bitcoin_height(12);
		new_test_ext().execute_with(|| {
			<BitcoinLocks as frame_support::traits::OnGenesis>::on_genesis();
			set_argons(2, 2_000_000);
			assert_ok!(BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN,
				CompressedBitcoinPubkey([1; 33]),
				None,
			));
			assert_ok!(BitcoinLocks::try_state(1));

			LockIdsByOwnerAccount::<Test>::remove(2, 1);
			assert_eq!(
				BitcoinLocks::try_state(1),
				Err(DispatchError::Other("Bitcoin Lock is missing its owner index")),
			);
			LockIdsByOwnerAccount::<Test>::insert(2, 1, ());
			LockIdsByVaultId::<Test>::insert(2, 1, ());
			assert_eq!(
				BitcoinLocks::try_state(1),
				Err(DispatchError::Other("Bitcoin Lock vault index references the wrong vault")),
			);
		});
	}

	#[test]
	fn try_state_reconciles_funded_and_fissioned_satoshis() {
		set_bitcoin_height(12);
		new_test_ext().execute_with(|| {
			<BitcoinLocks as frame_support::traits::OnGenesis>::on_genesis();
			set_argons(2, 2_000_000);
			assert_ok!(BitcoinLocks::create_receive_address(
				RuntimeOrigin::signed(2),
				1,
				SATOSHIS_PER_BITCOIN,
				CompressedBitcoinPubkey([1; 33]),
				None,
			));
			assert_ok!(funding_received(1, SATOSHIS_PER_BITCOIN));
			assert_ok!(BitcoinLocks::try_state(1));

			LocksById::<Test>::mutate(1, |lock| {
				lock.as_mut().unwrap().funded_satoshis += 1;
			});
			assert_eq!(
				BitcoinLocks::try_state(1),
				Err(DispatchError::Other(
					"Bitcoin Lock funding UTXOs disagree with its funded satoshis"
				)),
			);
			LocksById::<Test>::mutate(1, |lock| {
				let lock = lock.as_mut().unwrap();
				lock.funded_satoshis = SATOSHIS_PER_BITCOIN;
				lock.fissioned_satoshis = SATOSHIS_PER_BITCOIN + 1;
			});
			assert_eq!(
				BitcoinLocks::try_state(1),
				Err(DispatchError::Other("Bitcoin Lock Fissions exceed its funded satoshis")),
			);
		});
	}
}

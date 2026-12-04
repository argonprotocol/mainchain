//! Preserve individual-signature policies while recording their accepted proof type.

use crate::{
	Config, Pallet, PendingPolicyUpdate, PendingPolicyUpdates, Policy, Registration, Registrations,
};
use argon_primitives::account_security::ApprovalSigner;
use frame_support::{migrations::VersionedMigration, traits::UncheckedOnRuntimeUpgrade};
use pallet_prelude::*;
use sp_core::TryCollect;

/// The original fields, in SCALE order, before signer proof types were persisted.
pub(crate) type PolicyV0<T> = (
	BoundedVec<<T as frame_system::Config>::AccountId, <T as Config>::MaxSigners>,
	u16,
	<T as frame_system::Config>::AccountId,
	Tick,
);
pub(crate) type RegistrationV0<T> = (PolicyV0<T>, u128);
pub(crate) type PendingPolicyV0<T> = (PolicyV0<T>, u64, [u8; 32], Tick, u128);

mod v0 {
	use super::*;

	#[frame_support::storage_alias]
	pub type Registrations<T: Config> = StorageMap<
		Pallet<T>,
		Blake2_128Concat,
		<T as frame_system::Config>::AccountId,
		RegistrationV0<T>,
	>;
}

/// Change the policy representation without changing approvals, delays, reserves or account refs.
pub struct RecordSignerKinds<T>(PhantomData<T>);

impl<T: Config> UncheckedOnRuntimeUpgrade for RecordSignerKinds<T> {
	fn on_runtime_upgrade() -> Weight {
		let mut pending_count = 0u64;
		// Read the old active layout before translating it: accepted proposals commit its hash.
		PendingPolicyUpdates::<T>::translate::<PendingPolicyV0<T>, _>(|account, previous| {
			pending_count.saturating_accrue(1);
			Some(convert_pending::<T>(&account, previous))
		});

		let mut active_count = 0u64;
		Registrations::<T>::translate::<RegistrationV0<T>, _>(|_, (policy, deposit)| {
			active_count.saturating_accrue(1);
			Some(Registration { policy: convert_policy::<T>(policy), deposit })
		});
		T::DbWeight::get()
			.reads_writes(active_count + pending_count * 2, active_count + pending_count)
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, sp_runtime::TryRuntimeError> {
		use codec::DecodeAll;
		use frame_support::storage::unhashed;
		let mut active = vec![];
		for account in Registrations::<T>::iter_keys() {
			let bytes = unhashed::get_raw(&Registrations::<T>::hashed_key_for(&account))
				.ok_or("Missing AccountSecurity registration")?;
			let (policy, deposit) = RegistrationV0::<T>::decode_all(&mut bytes.as_slice())
				.map_err(|_| "Invalid AccountSecurity v0 registration")?;
			active.push((
				account,
				Registration::<T> { policy: convert_policy::<T>(policy), deposit },
			));
		}
		let mut pending = vec![];
		for account in PendingPolicyUpdates::<T>::iter_keys() {
			let bytes = unhashed::get_raw(&PendingPolicyUpdates::<T>::hashed_key_for(&account))
				.ok_or("Missing AccountSecurity proposal")?;
			let previous = PendingPolicyV0::<T>::decode_all(&mut bytes.as_slice())
				.map_err(|_| "Invalid AccountSecurity v0 proposal")?;
			pending.push((account.clone(), convert_pending::<T>(&account, previous)));
		}
		Ok((active, pending).encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), sp_runtime::TryRuntimeError> {
		use codec::DecodeAll;
		let (active, pending) = <(
			Vec<(T::AccountId, Registration<T>)>,
			Vec<(T::AccountId, PendingPolicyUpdate<T>)>,
		)>::decode_all(&mut state.as_slice())
		.map_err(|_| "Invalid AccountSecurity migration snapshot")?;
		ensure!(
			Registrations::<T>::iter_keys().count() == active.len(),
			"Registration count changed"
		);
		for (account, expected) in active {
			ensure!(
				Registrations::<T>::get(account) == Some(expected),
				"Registration changed during migration"
			);
		}
		ensure!(
			PendingPolicyUpdates::<T>::iter_keys().count() == pending.len(),
			"Proposal count changed"
		);
		for (account, expected) in pending {
			ensure!(
				PendingPolicyUpdates::<T>::get(account) == Some(expected),
				"Proposal changed during migration"
			);
		}
		Ok(())
	}
}

fn convert_policy<T: Config>(
	(signers, quorum, recovery_account, recovery_delay): PolicyV0<T>,
) -> Policy<T> {
	let signers = signers
		.into_iter()
		.map(ApprovalSigner::from)
		.try_collect()
		.expect("unchanged decoded signer bound");
	Policy { signers, quorum, recovery_account: recovery_account.into(), recovery_delay }
}

fn convert_pending<T: Config>(
	account: &T::AccountId,
	(policy, nonce, mut previous_policy_hash, execute_after_tick, deposit): PendingPolicyV0<T>,
) -> PendingPolicyUpdate<T> {
	if let Some((active, _)) = v0::Registrations::<T>::get(account) &&
		Some(&active).using_encoded(blake2_256) == previous_policy_hash
	{
		previous_policy_hash = Some(convert_policy::<T>(active)).using_encoded(blake2_256);
	}
	PendingPolicyUpdate {
		policy: convert_policy::<T>(policy),
		nonce,
		previous_policy_hash,
		execute_after_tick,
		deposit,
	}
}

/// Upgrade the sole pre-composite layout; the wrapper owns version checks and writes.
pub type MigrateToV1<T> = VersionedMigration<
	0,
	1,
	RecordSignerKinds<T>,
	Pallet<T>,
	<T as frame_system::Config>::DbWeight,
>;

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{mock::*, Error, NextNonce};
	use frame_support::{
		assert_ok,
		storage::unhashed,
		traits::{OnRuntimeUpgrade, StorageVersion},
	};

	type SecurityError = Error<Test>;

	#[test]
	fn v0_policies_migrate_without_reviving_stale_recovery_or_changing_reserves() {
		for stale in [false, true] {
			externalities().execute_with(|| {
				let mut initial = enrollment(2, 3);
				initial.recovery_delay = 10;
				let registration = sign_call(registration_call(1, initial.clone()), &[2, 3]);
				assert_ok!(Executive::apply_extrinsic(signed(1, registration)).unwrap());
				let mut replacement = enrollment(4, 3);
				replacement.recovery_delay = 10;
				let update = sign_call(update_call(1, replacement.clone()), &[3, 4]);
				assert_ok!(Executive::apply_extrinsic(signed(1, update)).unwrap());
				let pending = PendingPolicyUpdates::<Test>::get(account(1)).unwrap();
				let reserved = Balances::reserved_balance(account(1));
				let system_accounts: Vec<_> =
					(1..=4).map(|seed| System::account(account(seed))).collect();
				let nonce = NextNonce::<Test>::get(account(1));
				let active_v0: PolicyV0<Test> =
					(vec![account(2)].try_into().unwrap(), 1, account(3), 10);
				let replacement_v0: PolicyV0<Test> =
					(vec![account(4)].try_into().unwrap(), 1, account(3), 10);
				let previous_hash =
					if stale { [99; 32] } else { Some(&active_v0).using_encoded(blake2_256) };
				let registration_v0: RegistrationV0<Test> =
					(active_v0, Registrations::<Test>::get(account(1)).unwrap().deposit);
				let pending_v0: PendingPolicyV0<Test> = (
					replacement_v0,
					pending.nonce,
					previous_hash,
					pending.execute_after_tick,
					pending.deposit,
				);
				unhashed::put_raw(
					&Registrations::<Test>::hashed_key_for(account(1)),
					&registration_v0.encode(),
				);
				unhashed::put_raw(
					&PendingPolicyUpdates::<Test>::hashed_key_for(account(1)),
					&pending_v0.encode(),
				);
				StorageVersion::new(0).put::<AccountSecurity>();

				#[cfg(feature = "try-runtime")]
				let snapshot = MigrateToV1::<Test>::pre_upgrade().unwrap();
				MigrateToV1::<Test>::on_runtime_upgrade();
				#[cfg(feature = "try-runtime")]
				MigrateToV1::<Test>::post_upgrade(snapshot).unwrap();
				assert_eq!(StorageVersion::get::<AccountSecurity>(), StorageVersion::new(1));
				assert_eq!(Registrations::<Test>::get(account(1)).unwrap().policy, initial);
				let migrated = PendingPolicyUpdates::<Test>::get(account(1)).unwrap();
				assert_eq!(migrated.policy, replacement);
				assert_eq!(migrated.nonce, pending.nonce);
				assert_eq!(migrated.execute_after_tick, pending.execute_after_tick);
				assert_eq!(migrated.deposit, pending.deposit);
				assert_eq!(Balances::reserved_balance(account(1)), reserved);
				assert_eq!(NextNonce::<Test>::get(account(1)), nonce);
				assert_eq!(
					(1..=4).map(|seed| System::account(account(seed))).collect::<Vec<_>>(),
					system_accounts
				);
				MigrateToV1::<Test>::on_runtime_upgrade();
				assert_eq!(PendingPolicyUpdates::<Test>::get(account(1)).unwrap(), migrated);

				CurrentTick::set(10);
				let result = AccountSecurity::complete_policy_update(
					RuntimeOrigin::signed(account(5)),
					account(1),
					pending.nonce,
				);
				if stale {
					assert_eq!(migrated.previous_policy_hash, previous_hash);
					assert_eq!(result, Err(SecurityError::StalePolicy.into()));
					assert_eq!(NextNonce::<Test>::get(account(1)), nonce);
				} else {
					assert_eq!(
						migrated.previous_policy_hash,
						Some(initial).using_encoded(blake2_256)
					);
					assert_ok!(result);
					let execute = sign_call(execution_call(1, transfer()), &[4]);
					assert_ok!(Executive::apply_extrinsic(signed(1, execute)).unwrap());
				}
			});
		}
	}
}

use crate::*;
use alloc::collections::{BTreeMap, BTreeSet};
use frame_support::{migrations::VersionedMigration, traits::UncheckedOnRuntimeUpgrade};

type FinancialGroups<AccountId> = BTreeMap<AccountId, BTreeSet<AccountId>>;

/// Preserve accepted financial wallets independently of their current proxy/delegate roles.
pub type MigrateToV2<T> =
	VersionedMigration<1, 2, Upgrade<T>, Pallet<T>, <T as SystemConfig>::DbWeight>;

pub struct Upgrade<T>(PhantomData<T>);

impl<T: Config> UncheckedOnRuntimeUpgrade for Upgrade<T> {
	fn on_runtime_upgrade() -> Weight {
		let (groups, records) = existing_groups::<T>();
		let mut members_written = 0u64;
		for (default, members) in &groups {
			let members =
				BoundedBTreeSet::<T::AccountId, T::MaxLinkedAccounts>::try_from(members.clone())
					.expect("the financial group bound must preserve all supported v1 members");
			for wallet in &members {
				ManagedWalletOwnerByAccount::<T>::insert(wallet, default);
				members_written += 1;
			}
			AccountsByDefaultAccount::<T>::insert(default, members);
		}
		T::DbWeight::get()
			.reads_writes(records, members_written + groups.len() as u64)
			.saturating_add(T::CallFilter::primary_account_weight().saturating_mul(records))
			.saturating_add(
				T::CallFilter::primary_accounts_weight().saturating_mul(groups.len() as u64),
			)
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, sp_runtime::TryRuntimeError> {
		let (groups, _) = existing_groups::<T>();
		let mut all_members = BTreeSet::new();
		for members in groups.values() {
			ensure!(
				members.len() <= T::MaxLinkedAccounts::get() as usize,
				"v1 financial group exceeds the configured bound"
			);
			for wallet in members {
				ensure!(
					all_members.insert(wallet),
					"v1 wallet occurs in multiple financial groups"
				);
			}
		}
		Ok((groups, preserved_state::<T>()).encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), sp_runtime::TryRuntimeError> {
		let (expected, fingerprint): (FinancialGroups<T::AccountId>, [u8; 32]) =
			Decode::decode(&mut state.as_slice())
				.map_err(|_| "invalid account-security migration snapshot")?;
		let actual: BTreeMap<_, BTreeSet<_>> = AccountsByDefaultAccount::<T>::iter()
			.map(|(default, members)| (default, members.into_iter().collect()))
			.collect();
		for (default, wallets) in &expected {
			ensure!(
				actual.get(default) == Some(wallets),
				"existing financial group membership changed during migration"
			);
		}
		// The following commitment migration may initialize previously unregistered operator
		// groups. They contain only the primary wallets already recorded by OperationalAccounts.
		for (default, wallets) in &actual {
			if expected.contains_key(default) {
				continue
			}
			let primary = T::CallFilter::primary_accounts(default)
				.into_iter()
				.chain(core::iter::once(default.clone()))
				.collect::<BTreeSet<_>>();
			ensure!(*wallets == primary, "unexpected newly initialized financial group");
		}
		let mut members = 0u64;
		for (default, wallets) in actual {
			for wallet in wallets {
				ensure!(
					ManagedWalletOwnerByAccount::<T>::get(wallet) == Some(default.clone()),
					"financial reverse membership differs"
				);
				members += 1;
			}
		}
		ensure!(
			ManagedWalletOwnerByAccount::<T>::iter().count() as u64 == members,
			"unexpected financial reverse membership"
		);
		ensure!(
			preserved_state::<T>() == fingerprint,
			"security policy or authorization state changed"
		);
		Ok(())
	}
}

fn existing_groups<T: Config>() -> (FinancialGroups<T::AccountId>, u64) {
	let mut groups = FinancialGroups::<T::AccountId>::new();
	let mut records = 0u64;
	for (wallet, owner) in ManagedWalletOwnerByAccount::<T>::iter() {
		records += 1;
		let default = T::CallFilter::primary_account(&owner);
		let members = groups.entry(default.clone()).or_insert_with(|| {
			let mut members =
				T::CallFilter::primary_accounts(&default).into_iter().collect::<BTreeSet<_>>();
			members.insert(default);
			members
		});
		members.insert(wallet);
	}
	(groups, records)
}

#[cfg(feature = "try-runtime")]
fn preserved_state<T: Config>() -> [u8; 32] {
	(
		Registrations::<T>::iter().collect::<Vec<_>>(),
		NextNonce::<T>::iter().collect::<Vec<_>>(),
		PendingPolicyUpdates::<T>::iter().collect::<Vec<_>>(),
	)
		.using_encoded(sp_core::hashing::blake2_256)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::mock::*;
	use frame_support::{
		assert_ok,
		traits::{OnRuntimeUpgrade, StorageVersion},
	};

	#[test]
	fn migration_preserves_accepted_wallets_without_roles_and_initializes_primary_members() {
		externalities().execute_with(|| {
			enroll(1, 2, 3);
			let original = Registrations::<Test>::get(account(1));
			let nonce = NextNonce::<Test>::get(account(1));
			PrimaryGroups::set(vec![
				(account(1), vec![account(1), account(5), account(6)]),
				(account(9), vec![account(9), account(10), account(11)]),
			]);
			AccountsByDefaultAccount::<Test>::remove(account(1));
			ManagedWalletOwnerByAccount::<Test>::insert(account(7), account(5));
			StorageVersion::new(1).put::<Pallet<Test>>();
			#[cfg(feature = "try-runtime")]
			let snapshot = MigrateToV2::<Test>::pre_upgrade().unwrap();
			MigrateToV2::<Test>::on_runtime_upgrade();
			assert_ok!(AccountSecurity::register_account_group(&account(9)));
			#[cfg(feature = "try-runtime")]
			assert_ok!(MigrateToV2::<Test>::post_upgrade(snapshot));
			assert_eq!(AccountsByDefaultAccount::<Test>::get(account(1)).len(), 4);
			for seed in [1, 5, 6, 7] {
				assert_eq!(AccountSecurity::default_account(&account(seed)), account(1));
				assert!(AccountSecurity::linked_accounts(&account(1)).contains(&account(seed)));
			}
			assert_eq!(Registrations::<Test>::get(account(1)), original);
			assert_eq!(NextNonce::<Test>::get(account(1)), nonce);
			MigrateToV2::<Test>::on_runtime_upgrade();
			assert_eq!(AccountsByDefaultAccount::<Test>::get(account(1)).len(), 4);
		});
	}
}

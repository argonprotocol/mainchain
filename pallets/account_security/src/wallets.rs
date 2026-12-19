use super::*;
use argon_primitives::{AccountCommitmentsProviderWeightInfo, AccountSecurityProviderWeightInfo};

type CommitmentWeights<T> = <<T as Config>::AccountCommitments as AccountCommitmentsProvider<
	<T as SystemConfig>::AccountId,
	RuntimeCallOf<T>,
>>::Weights;

impl<T: Config> Pallet<T> {
	/// Resolve a primary or indexed fee wallet to the current group default.
	pub fn default_account(account: &T::AccountId) -> T::AccountId {
		let owner = ManagedWalletOwnerByAccount::<T>::get(account);
		T::CallFilter::primary_account(owner.as_ref().unwrap_or(account))
	}

	/// Primary wallets first, followed by distinct currently registered fee wallets.
	pub fn linked_accounts(account: &T::AccountId) -> Vec<T::AccountId> {
		Self::linked_accounts_with_weight(account).0
	}

	/// Resolve current membership and charge only the relationship lookups performed.
	pub fn linked_accounts_with_weight(account: &T::AccountId) -> (Vec<T::AccountId>, Weight) {
		let default = Self::default_account(account);
		let primary = T::CallFilter::primary_accounts(&default);
		let primary_count = primary.len() as u64;
		let mut ownership_lookups = 1u64;
		let mut wallets = primary.clone();
		for owner in primary {
			for wallet in T::CallFilter::fee_accounts(&owner) {
				if wallets.contains(&wallet) {
					continue
				}
				ownership_lookups += 1;
				if Self::default_account(&wallet) == default {
					wallets.push(wallet);
				}
			}
		}
		let weight = ProviderWeights::<T>::default_account()
			.saturating_mul(ownership_lookups)
			.saturating_add(T::CallFilter::primary_accounts_weight())
			.saturating_add(T::CallFilter::fee_accounts_weight().saturating_mul(primary_count));
		(wallets, weight)
	}

	/// Read current source records, validate the join/leave, then update only the reverse index.
	/// Callers own the dispatch storage layer, including source-role changes.
	pub(super) fn sync_wallets(
		owner: &T::AccountId,
		default: &T::AccountId,
		previous: &[T::AccountId],
		consented: &[T::AccountId],
	) -> DispatchResult {
		let primary = T::CallFilter::primary_accounts(default);
		let mut sources = Vec::new();
		for account in &primary {
			sources.extend(
				T::CallFilter::fee_accounts(account)
					.into_iter()
					.map(|wallet| (wallet, account.clone())),
			);
		}
		for wallet in consented {
			ensure!(!primary.contains(wallet), Error::<T>::NotFeeWallet);
			ensure!(
				sources.iter().any(|(candidate, _)| candidate == wallet),
				Error::<T>::NotFeeWallet
			);
		}
		sources.retain(|(wallet, _)| {
			consented.contains(wallet) || Self::default_account(wallet) == *default
		});

		Self::apply_wallets(owner, default, &primary, sources, previous)
	}

	pub(crate) fn apply_wallets(
		owner: &T::AccountId,
		default: &T::AccountId,
		primary: &[T::AccountId],
		sources: Vec<(T::AccountId, T::AccountId)>,
		previous: &[T::AccountId],
	) -> DispatchResult {
		let mut current = Vec::new();
		for (wallet, source_owner) in sources {
			if primary.contains(&wallet) {
				continue
			}
			if current.iter().any(|(existing, _)| existing == &wallet) {
				continue
			}
			current.push((wallet, source_owner));
		}

		let mut added = Vec::new();
		for (wallet, _) in &current {
			if let Some(existing) =
				ManagedWalletOwnerByAccount::<T>::get(wallet).filter(|existing| existing != wallet)
			{
				ensure!(
					Self::default_account(&existing) == *default || primary.contains(&existing),
					Error::<T>::ManagedWalletAlreadyLinked
				);
				continue
			}
			ensure!(
				ManagedWalletOwnerByAccount::<T>::get(owner)
					.is_none_or(|registered_owner| registered_owner == *owner),
				Error::<T>::ManagedWalletAlreadyLinked
			);
			ensure!(
				!Registrations::<T>::contains_key(wallet),
				Error::<T>::ManagedWalletAlreadyLinked
			);
			ensure!(
				T::CallFilter::primary_accounts(wallet) == vec![wallet.clone()],
				Error::<T>::ManagedWalletAlreadyLinked
			);
			ensure!(
				Self::accepted_fee_wallets(wallet).is_empty(),
				Error::<T>::ManagedWalletAlreadyLinked
			);
			added.push(wallet.clone());
		}
		let mut removed = Vec::new();
		for wallet in previous {
			if primary.contains(wallet) {
				continue
			}
			if current.iter().any(|(active, _)| active == wallet) {
				continue
			}
			let Some(existing) = ManagedWalletOwnerByAccount::<T>::get(wallet) else { continue };
			if Self::default_account(&existing) != *default {
				continue
			}
			if !removed.contains(wallet) {
				removed.push(wallet.clone());
			}
		}

		if added.is_empty() && removed.is_empty() {
			return Ok(())
		}

		T::AccountCommitments::ensure_wallets_can_leave(default, &removed)?;
		if !added.is_empty() {
			T::AccountCommitments::merge_account_records(default, &added)?;
		}
		for (wallet, primary_owner) in current {
			if added.contains(&wallet) {
				ManagedWalletOwnerByAccount::<T>::insert(wallet, primary_owner);
			}
		}
		for wallet in removed {
			ManagedWalletOwnerByAccount::<T>::remove(wallet);
		}

		if let Some(registration) = Registrations::<T>::get(default) {
			Self::validate_policy(default, &registration.policy)?;
		}
		if let Some(pending) = PendingPolicyUpdates::<T>::get(default) {
			Self::validate_policy(default, &pending.policy)?;
		}
		Ok(())
	}

	/// Permission alone does not establish financial membership.
	pub(super) fn accepted_fee_wallets(owner: &T::AccountId) -> Vec<T::AccountId> {
		let default = Self::default_account(owner);
		T::CallFilter::fee_accounts(owner)
			.into_iter()
			.filter(|wallet| Self::default_account(wallet) == default)
			.collect()
	}

	pub fn wallet_update_weight(removed: u32) -> Weight {
		let primary = T::CallFilter::max_primary_accounts();
		let additional = primary.saturating_mul(T::CallFilter::max_fee_accounts());
		// apply_wallets already measures source reads used to reject nested ownership.
		// Add only the source reads that discover the current relationships before that operation.
		<T as Config>::WeightInfo::update_wallets(additional)
			.saturating_add(
				<ProviderWeights<T> as AccountSecurityProviderWeightInfo>::default_account()
					.saturating_mul((additional + 1).into()),
			)
			.saturating_add(T::CallFilter::primary_accounts_weight())
			.saturating_add(
				T::CallFilter::fee_accounts_weight().saturating_mul((primary + 1).into()),
			)
			.saturating_add(CommitmentWeights::<T>::merge_account_records(additional))
			.saturating_add(CommitmentWeights::<T>::ensure_wallets_can_leave(removed))
			.saturating_add(T::DbWeight::get().reads_writes(3, 1))
	}
}

impl<T: Config> AccountSecurityProvider<T::AccountId> for Pallet<T> {
	type Weights = ProviderWeights<T>;

	fn default_account(account: &T::AccountId) -> T::AccountId {
		Self::default_account(account)
	}

	fn linked_accounts(account: &T::AccountId) -> Vec<T::AccountId> {
		Self::linked_accounts(account)
	}

	fn linked_accounts_with_weight(account: &T::AccountId) -> (Vec<T::AccountId>, Weight) {
		Self::linked_accounts_with_weight(account)
	}

	fn max_linked_accounts() -> u32 {
		T::CallFilter::max_primary_accounts().saturating_mul(1 + T::CallFilter::max_fee_accounts())
	}

	fn register_account_group(account: &T::AccountId) -> DispatchResult {
		let default = Self::default_account(account);
		// Signup does not grant fee-wallet consent or change existing membership.
		ManagedWalletOwnerByAccount::<T>::insert(&default, &default);
		Ok(())
	}

	fn update_account_group(owner: &T::AccountId, previous: &[T::AccountId]) -> DispatchResult {
		let default = Self::default_account(owner);
		if ManagedWalletOwnerByAccount::<T>::get(&default).as_ref() != Some(&default) {
			return Ok(())
		}
		Self::sync_wallets(owner, &default, previous, &[])
	}
}

impl<T: Config> AccountSecurityProviderWeightInfo for ProviderWeights<T> {
	fn default_account() -> Weight {
		// Protection inspection measures this full lookup, including the reverse-index proof.
		<T as Config>::WeightInfo::authorization_protection()
	}

	fn linked_accounts() -> Weight {
		let primary = T::CallFilter::max_primary_accounts();
		let additional = primary.saturating_mul(T::CallFilter::max_fee_accounts());
		Self::default_account()
			.saturating_mul((1 + additional).into())
			.saturating_add(T::CallFilter::primary_accounts_weight())
			.saturating_add(T::CallFilter::fee_accounts_weight().saturating_mul(primary.into()))
	}

	fn register_account_group() -> Weight {
		<T as Config>::WeightInfo::register_account_group()
	}

	fn update_account_group(removed: u32) -> Weight {
		Pallet::<T>::wallet_update_weight(removed)
	}
}

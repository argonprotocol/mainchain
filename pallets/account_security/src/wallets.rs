use super::*;
use argon_primitives::AccountCommitmentsProviderWeightInfo;

pub(super) type CommitmentWeights<T> =
	<<T as Config>::AccountCommitments as AccountCommitmentsProvider<
		<T as SystemConfig>::AccountId,
		RuntimeCallOf<T>,
	>>::Weights;

impl<T: Config> Pallet<T> {
	/// Resolve explicit financial membership, falling back to existing primary operational roles.
	pub fn default_account(account: &T::AccountId) -> T::AccountId {
		let owner = ManagedWalletOwnerByAccount::<T>::get(account);
		T::CallFilter::primary_account(owner.as_ref().unwrap_or(account))
	}

	/// Every financial member, including unused wallets with no proxy or vault role.
	pub fn linked_accounts(account: &T::AccountId) -> Vec<T::AccountId> {
		Self::linked_accounts_with_weight(account).0
	}

	pub fn linked_accounts_with_weight(account: &T::AccountId) -> (Vec<T::AccountId>, Weight) {
		let default = Self::default_account(account);
		let members = AccountsByDefaultAccount::<T>::get(&default);
		let wallets = if members.is_empty() {
			T::CallFilter::primary_accounts(&default)
		} else {
			let mut wallets = vec![default.clone()];
			wallets.extend(members.into_iter().filter(|wallet| wallet != &default));
			wallets
		};
		(wallets, <ProviderWeights<T> as AccountSecurityProviderWeightInfo>::linked_accounts())
	}

	/// Validate incoming wallets and preserve their accounting before publishing membership.
	pub(crate) fn extend_group(
		default: &T::AccountId,
		accounts: &[T::AccountId],
		operator_registration: bool,
	) -> DispatchResult {
		let mut members = BoundedBTreeSet::<T::AccountId, T::MaxLinkedAccounts>::new();
		for wallet in Self::linked_accounts(default) {
			members.try_insert(wallet).map_err(|_| Error::<T>::TooManyLinkedAccounts)?;
		}
		members
			.try_insert(default.clone())
			.map_err(|_| Error::<T>::TooManyLinkedAccounts)?;

		let mut added = Vec::new();
		let mut next_nonces = Vec::new();
		for wallet in accounts {
			if members.contains(wallet) {
				continue
			}
			ensure!(
				Self::default_account(wallet) == *wallet,
				Error::<T>::ManagedWalletAlreadyLinked
			);
			ensure!(
				!Registrations::<T>::contains_key(wallet),
				Error::<T>::ManagedWalletAlreadyLinked
			);
			ensure!(
				Self::linked_accounts(wallet) == vec![wallet.clone()],
				Error::<T>::ManagedWalletAlreadyLinked
			);
			members
				.try_insert(wallet.clone())
				.map_err(|_| Error::<T>::TooManyLinkedAccounts)?;
			let nonce =
				NextNonce::<T>::get(wallet).checked_add(1).ok_or(Error::<T>::CounterExhausted)?;
			next_nonces.push((wallet.clone(), nonce));
			added.push(wallet.clone());
		}

		if !added.is_empty() {
			if operator_registration {
				T::AccountCommitments::merge_operational_account_records(default, &added)?;
			} else {
				T::AccountCommitments::merge_account_records(default, &added)?;
			}
		}
		for wallet in &members {
			ManagedWalletOwnerByAccount::<T>::insert(wallet, default);
		}
		for wallet in &added {
			AccountsByDefaultAccount::<T>::remove(wallet);
		}
		for (wallet, nonce) in next_nonces {
			NextNonce::<T>::insert(wallet, nonce);
		}
		AccountsByDefaultAccount::<T>::insert(default, members);

		if let Some(registration) = Registrations::<T>::get(default) {
			Self::validate_policy(default, &registration.policy)?;
		}
		if let Some(pending) = PendingPolicyUpdates::<T>::get(default) {
			Self::validate_policy(default, &pending.policy)?;
		}
		Ok(())
	}

	/// Financial removal is explicit and never follows a proxy/delegate permission change.
	pub(crate) fn remove_group_accounts(
		default: &T::AccountId,
		accounts: &[T::AccountId],
	) -> DispatchResult {
		let mut members = AccountsByDefaultAccount::<T>::get(default);
		let primary = T::CallFilter::primary_accounts(default);
		let mut next_nonces = Vec::new();
		for wallet in accounts {
			ensure!(!primary.contains(wallet), Error::<T>::PrimaryAccountRequired);
			ensure!(members.contains(wallet), Error::<T>::AccountNotLinked);
			T::AccountCommitments::ensure_wallet_is_empty(wallet)?;
			if !next_nonces.iter().any(|(member, _)| member == wallet) {
				let nonce = NextNonce::<T>::get(wallet)
					.checked_add(1)
					.ok_or(Error::<T>::CounterExhausted)?;
				next_nonces.push((wallet.clone(), nonce));
			}
		}
		T::AccountCommitments::ensure_wallets_can_leave(default, accounts)?;
		T::AccountCommitments::on_accounts_unlinked(default, accounts)?;

		for wallet in accounts {
			members.remove(wallet);
			ManagedWalletOwnerByAccount::<T>::remove(wallet);
		}
		for (wallet, nonce) in next_nonces {
			NextNonce::<T>::insert(wallet, nonce);
		}
		AccountsByDefaultAccount::<T>::insert(default, members);
		Ok(())
	}

	pub fn wallet_update_weight(added: u32) -> Weight {
		<T as Config>::WeightInfo::update_wallets(T::MaxLinkedAccounts::get().saturating_sub(1))
			.saturating_add(CommitmentWeights::<T>::merge_account_records(added))
			.saturating_add(T::DbWeight::get().reads_writes(
				u64::from(T::MaxLinkedAccounts::get()) + 3,
				u64::from(T::MaxLinkedAccounts::get()) + 2,
			))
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
		T::MaxLinkedAccounts::get()
	}

	fn register_account_group(account: &T::AccountId) -> DispatchResult {
		let default = Self::default_account(account);
		let mut members = AccountsByDefaultAccount::<T>::get(&default);
		let mut added = Vec::new();
		for wallet in T::CallFilter::primary_accounts(&default) {
			ensure!(
				Self::default_account(&wallet) == default,
				Error::<T>::ManagedWalletAlreadyLinked
			);
			if members
				.try_insert(wallet.clone())
				.map_err(|_| Error::<T>::TooManyLinkedAccounts)?
			{
				added.push(wallet);
			}
		}
		members
			.try_insert(default.clone())
			.map_err(|_| Error::<T>::TooManyLinkedAccounts)?;
		if added.is_empty() && AccountsByDefaultAccount::<T>::contains_key(&default) {
			return Ok(())
		}
		for wallet in added {
			ManagedWalletOwnerByAccount::<T>::insert(wallet, &default);
		}
		ManagedWalletOwnerByAccount::<T>::insert(&default, &default);
		AccountsByDefaultAccount::<T>::insert(default, members);
		Ok(())
	}
}

impl<T: Config> AccountSecurityProviderWeightInfo for ProviderWeights<T> {
	fn default_account() -> Weight {
		<T as Config>::WeightInfo::authorization_protection()
			.saturating_add(T::CallFilter::primary_account_weight())
	}

	fn linked_accounts() -> Weight {
		Self::default_account()
			.saturating_add(T::CallFilter::primary_accounts_weight())
			.saturating_add(T::DbWeight::get().reads(2))
			.saturating_add(Weight::from_parts(
				0,
				4_000 +
					u64::from(T::MaxLinkedAccounts::get()) *
						T::AccountId::max_encoded_len() as u64,
			))
	}

	fn register_account_group() -> Weight {
		<T as Config>::WeightInfo::register_account_group()
			.saturating_add(T::CallFilter::primary_accounts_weight())
			.saturating_add(Self::default_account().saturating_mul(4))
			.saturating_add(T::DbWeight::get().reads_writes(2, 5))
			.saturating_add(Weight::from_parts(
				0,
				4_000 +
					u64::from(T::MaxLinkedAccounts::get()) *
						T::AccountId::max_encoded_len() as u64,
			))
	}
}

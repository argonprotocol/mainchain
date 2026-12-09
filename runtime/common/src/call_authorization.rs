//! Shared account-exit rules, expanded against each runtime's concrete call enum.

use polkadot_sdk::frame_support::weights::Weight;

#[cfg(feature = "runtime-benchmarks")]
pub mod benchmarking;
#[cfg(feature = "runtime-benchmarks")]
pub use benchmarking::PolicyBenchmarks;

/// Measured runtime business-policy costs; native wrappers are charged by AccountSecurity.
pub trait WeightInfo {
	fn authorization_approval() -> Weight;
	fn authorization_transfer() -> Weight;
	fn authorization_link() -> Weight;
	fn authorization_bitcoin_vault() -> Weight;
	fn authorization_bitcoin_lock() -> Weight;
	fn authorization_bitcoin_fission() -> Weight;
}

impl WeightInfo for () {
	fn authorization_approval() -> Weight {
		Weight::zero()
	}
	fn authorization_transfer() -> Weight {
		Weight::zero()
	}
	fn authorization_link() -> Weight {
		Weight::zero()
	}
	fn authorization_bitcoin_vault() -> Weight {
		Weight::zero()
	}
	fn authorization_bitcoin_lock() -> Weight {
		Weight::zero()
	}
	fn authorization_bitcoin_fission() -> Weight {
		Weight::zero()
	}
}

#[macro_export]
macro_rules! account_security_policy {
	() => {
		mod call_authorization {
			use alloc::{vec, vec::Vec};
			use argon_primitives::{
				bitcoin::{BitcoinLockId, FissionId},
				AccountSecurityProvider, CallDispatcher, OperationalAccountProvider,
				OperationalAccountProviderWeightInfo, VaultId,
			};
			use frame_support::{
				dispatch::DispatchResultWithPostInfo,
				storage::with_storage_layer,
				traits::{Get, OriginTrait},
				weights::Weight,
			};
			use frame_system::Config as SystemConfig;
			use pallet_account_commitments::Call as CommitmentCall;
			use pallet_account_security::{
				AuthorizationContext, CallRequirement,
				CallRequirement::{
					ChangesAuthorization, CheckProtectionForBatch, RequireAccountLinkApproval,
					RequireApproval,
				},
				Error,
			};
			use pallet_balances::Call as BalancesCall;
			use pallet_bitcoin_fissions::{Call as BitcoinFissionsCall, FissionByOwnerAndId};
			use pallet_bitcoin_locks::{Call as BitcoinLocksCall, LocksById};
			use pallet_crosschain_transfer::Call as CrosschainCall;
			use pallet_localchain_transfer::Call as LocalchainCall;
			use pallet_operational_accounts::{
				Call as OperationalCall, Pallet as OperationalAccountsPallet, Registration,
				RegistrationV1,
			};
			use pallet_proxy::{
				Call as ProxyCall, Config as ProxyConfig, Proxies, WeightInfo as ProxyWeightInfo,
			};
			use pallet_vaults::{
				Call as VaultsCall, VaultIdByOperator, VaultsById, WeightInfo as VaultWeightInfo,
			};
			use polkadot_sdk::*;
			use sp_runtime::traits::StaticLookup;
			use $crate::call_authorization::WeightInfo;

			use super::{
				weights::argon_runtime_common_call_authorization::WeightInfo as PolicyWeightInfo,
				AccountCommitments, AccountId, AccountSecurity, ProxyType::MiningBidRealPaysFee,
				Runtime, RuntimeCall, RuntimeOrigin,
			};

			type AccountLookup = <Runtime as SystemConfig>::Lookup;
			type PolicyWeights = PolicyWeightInfo<Runtime>;
			type PrimaryWeights =
						<OperationalAccountsPallet<Runtime> as OperationalAccountProvider<AccountId>>::Weights;

			pub struct CallAuthorizationPolicy;

			/// Borrowed sensitive-call rules shared by requirements and storage-free cost
			/// selection.
			enum CallRule<'a> {
				Approval,
				ChangesAuthorization,
				BitcoinVault(VaultId),
				BitcoinLock(BitcoinLockId),
				BitcoinFission(FissionId),
				Transfer(&'a <AccountLookup as StaticLookup>::Source),
				Link(&'a RegistrationV1<Runtime>),
			}

			impl CallAuthorizationPolicy {
				pub fn primary_account(account: &AccountId) -> AccountId {
					OperationalAccountsPallet::<Runtime>::default_account(account)
				}

				pub fn primary_accounts(account: &AccountId) -> Vec<AccountId> {
					OperationalAccountsPallet::<Runtime>::linked_accounts(account)
				}

				pub fn fee_accounts(owner: &AccountId) -> Vec<AccountId> {
					let mut accounts = Vec::new();
					if let Some(vault_id) = VaultIdByOperator::<Runtime>::get(owner) {
						if let Some(delegate) = VaultsById::<Runtime>::get(vault_id)
							.and_then(|vault| vault.delegate_account_id)
						{
							accounts.push(delegate);
						}
					}

					accounts.extend(
						Proxies::<Runtime>::get(owner)
							.0
							.into_iter()
							.filter(|proxy| proxy.proxy_type == MiningBidRealPaysFee)
							.map(|proxy| proxy.delegate),
					);
					accounts
				}

				pub fn max_primary_accounts() -> u32 {
					3
				}
				pub fn max_fee_accounts() -> u32 {
					1 + u32::from(<Runtime as ProxyConfig>::MaxProxies::get())
				}
				pub fn primary_account_weight() -> Weight {
					PrimaryWeights::default_account()
				}
				pub fn primary_accounts_weight() -> Weight {
					PrimaryWeights::linked_accounts()
				}
				pub fn fee_accounts_weight() -> Weight {
					<Runtime as pallet_vaults::Config>::WeightInfo::provider_get_registration_vault_data()
								.saturating_add(<Runtime as ProxyConfig>::WeightInfo::proxy(
									<Runtime as ProxyConfig>::MaxProxies::get().into(),
								))
				}

				pub fn inspection_weight(call: &RuntimeCall) -> Weight {
					match CallRule::for_call(call) {
						Some(CallRule::Approval | CallRule::ChangesAuthorization) =>
							PolicyWeights::authorization_approval(),
						Some(CallRule::Transfer(_)) => PolicyWeights::authorization_transfer(),
						Some(CallRule::Link(_)) => PolicyWeights::authorization_link(),
						Some(CallRule::BitcoinVault(_)) =>
							PolicyWeights::authorization_bitcoin_vault(),
						Some(CallRule::BitcoinLock(_)) =>
							PolicyWeights::authorization_bitcoin_lock(),
						Some(CallRule::BitcoinFission(_)) =>
							PolicyWeights::authorization_bitcoin_fission(),
						None => Weight::zero(),
					}
				}

				pub fn requirements(
					call: &RuntimeCall,
					context: &AuthorizationContext<Runtime>,
				) -> Result<Vec<CallRequirement<AccountId>>, Error<Runtime>> {
					let account = &context.account;
					let requirements = match CallRule::for_call(call) {
						Some(CallRule::Approval) => vec![RequireApproval(account.clone())],
						Some(CallRule::ChangesAuthorization) =>
							vec![RequireApproval(account.clone()), ChangesAuthorization],
						Some(CallRule::BitcoinVault(vault_id)) =>
							Self::bitcoin_vault_requirements(account, vault_id),
						Some(CallRule::BitcoinLock(lock_id)) =>
							Self::bitcoin_lock_requirements(account, lock_id),
						Some(CallRule::BitcoinFission(fission_id)) =>
							match FissionByOwnerAndId::<Runtime>::get(account, fission_id) {
								Some(fission) =>
									Self::bitcoin_lock_requirements(account, fission.lock_id),
								None => vec![],
							},

						Some(CallRule::Transfer(dest)) => {
							let destination = AccountLookup::lookup(dest.clone())
								.map_err(|_| Error::<Runtime>::InvalidProxy)?;
							let is_internal = if account == &destination {
								true
							} else {
								AccountSecurity::default_account(account) ==
									AccountSecurity::default_account(&destination)
							};

							// Internal transfers still touch protected state for the batch guard.
							let mut requirements = vec![
								CheckProtectionForBatch(account.clone()),
								CheckProtectionForBatch(destination),
							];
							if !is_internal {
								requirements.push(RequireApproval(account.clone()));
							}
							requirements
						},

						// Operational-account linking.
						Some(CallRule::Link(registration)) => {
							// Linking can change the authority a later transfer requires.
							vec![
								RequireAccountLinkApproval([
									registration.operational_account.clone(),
									registration.vault_account.clone(),
									registration.mining_account.clone(),
								]),
								ChangesAuthorization,
							]
						},

						None => vec![],
					};

					Ok(requirements)
				}

				#[cfg(feature = "runtime-benchmarks")]
				pub fn prepare_benchmark_fee_account(account: &AccountId, index: u32) {
					$crate::call_authorization::benchmarking::prepare_fee_account::<Runtime>(
						account, index, MiningBidRealPaysFee,
					);
				}

				#[cfg(feature = "runtime-benchmarks")]
				pub fn prepare_benchmark_fee_roles(owner: &AccountId, wallets: &[AccountId]) {
					use $crate::call_authorization::benchmarking::full_vault;
					use pallet_proxy::ProxyDefinition;

					let (delegate, proxies) = wallets.split_first().unwrap();
					VaultIdByOperator::<Runtime>::insert(owner, u32::MAX);
					VaultsById::<Runtime>::insert(
						u32::MAX,
						full_vault(owner.clone(), Some(delegate.clone())),
					);

					let mut definitions = proxies
						.iter()
						.map(|wallet| ProxyDefinition {
							delegate: wallet.clone(),
							proxy_type: MiningBidRealPaysFee,
							delay: 0,
						})
						.collect::<Vec<_>>();
					definitions.sort_unstable();
					Proxies::<Runtime>::mutate(owner, |(proxies, _)| {
						*proxies = definitions.try_into().unwrap();
					});
				}

				#[cfg(feature = "runtime-benchmarks")]
				pub fn prepare_benchmark_account(member: &AccountId, default_account: &AccountId) {
					$crate::call_authorization::benchmarking::prepare_account::<Runtime>(
						member,
						default_account,
					);
				}
			}

			impl<'a> CallRule<'a> {
				pub fn for_call(call: &'a RuntimeCall) -> Option<Self> {
					use RuntimeCall::{
						Balances, BitcoinFissions, BitcoinLocks, CrosschainTransfer,
						LocalchainTransfer, OperationalAccounts, Ownership, Proxy, Vaults,
					};

					match call {
						RuntimeCall::AccountCommitments(
							CommitmentCall::approve_principal_exit { .. },
						) => Some(Self::Approval),
						Balances(BalancesCall::burn { .. }) |
						Ownership(BalancesCall::burn { .. }) |
						LocalchainTransfer(LocalchainCall::send_to_localchain { .. }) |
						CrosschainTransfer(CrosschainCall::transfer_out { .. }) |
						BitcoinLocks(
							BitcoinLocksCall::request_release { .. } |
							BitcoinLocksCall::request_orphaned_utxo_release { .. },
						) |
						CrosschainTransfer(CrosschainCall::collateralize_transfer { .. }) |
						Vaults(VaultsCall::replace_bitcoin_xpub { .. }) |
						CrosschainTransfer(
							CrosschainCall::register_council_signer { .. } |
							CrosschainCall::register_minting_authority { .. },
						) => Some(Self::Approval),
						// These changes may alter a later call's authority or own-vault lookup.
						Proxy(
							ProxyCall::add_proxy { .. } |
							ProxyCall::remove_proxy { .. } |
							ProxyCall::remove_proxies { .. } |
							ProxyCall::create_pure { .. } |
							ProxyCall::kill_pure { .. },
						) |
						Vaults(
							VaultsCall::create { .. } | VaultsCall::set_delegate_account { .. },
						) => Some(Self::ChangesAuthorization),
						BitcoinLocks(BitcoinLocksCall::create_receive_address {
							vault_id, ..
						}) => Some(Self::BitcoinVault(*vault_id)),
						BitcoinLocks(BitcoinLocksCall::set_guarantee { lock_id, .. }) |
						BitcoinFissions(BitcoinFissionsCall::create { lock_id, .. }) =>
							Some(Self::BitcoinLock(*lock_id)),
						BitcoinFissions(BitcoinFissionsCall::ratchet { fission_id, .. }) =>
							Some(Self::BitcoinFission(*fission_id)),
						Balances(
							BalancesCall::transfer_allow_death { dest, .. } |
							BalancesCall::transfer_keep_alive { dest, .. } |
							BalancesCall::transfer_all { dest, .. },
						) |
						Ownership(
							BalancesCall::transfer_allow_death { dest, .. } |
							BalancesCall::transfer_keep_alive { dest, .. } |
							BalancesCall::transfer_all { dest, .. },
						) => Some(Self::Transfer(dest)),
						OperationalAccounts(OperationalCall::register {
							registration: Registration::V1(registration),
						}) => Some(Self::Link(registration)),
						_ => None,
					}
				}
			}

			impl CallAuthorizationPolicy {
				fn bitcoin_vault_requirements(
					account: &AccountId,
					vault_id: VaultId,
				) -> Vec<CallRequirement<AccountId>> {
					let own_account = AccountSecurity::default_account(account);
					let is_trusted =
						if VaultIdByOperator::<Runtime>::get(&own_account) == Some(vault_id) {
							true
						} else {
							OperationalAccountsPallet::<Runtime>::upstream_vault(account)
								.is_some_and(|(_, upstream_vault)| upstream_vault == vault_id)
						};

					let protection = CheckProtectionForBatch(account.clone());
					if is_trusted {
						vec![protection]
					} else {
						vec![protection, RequireApproval(account.clone())]
					}
				}

				fn bitcoin_lock_requirements(
					account: &AccountId,
					lock_id: BitcoinLockId,
				) -> Vec<CallRequirement<AccountId>> {
					match LocksById::<Runtime>::get(lock_id) {
						Some(lock) => Self::bitcoin_vault_requirements(account, lock.vault_id),
						None => vec![CheckProtectionForBatch(account.clone())],
					}
				}
			}

			/// Native role changes and the shared reverse index commit or roll back together.
			pub struct AccountCallDispatcher;

			impl CallDispatcher<RuntimeCall> for AccountCallDispatcher {
				fn dispatch(
					call: RuntimeCall,
					origin: RuntimeOrigin,
					bypass_filter: bool,
				) -> DispatchResultWithPostInfo {
					let Some(removed) = Self::proxy_change_bound(&call) else {
						return AccountCommitments::dispatch(call, origin, bypass_filter)
					};
					let Some(owner) = origin.as_signer().cloned() else {
						return AccountCommitments::dispatch(call, origin, bypass_filter)
					};
					let previous = CallAuthorizationPolicy::fee_accounts(&owner);
					let weight = AccountSecurity::wallet_update_weight(removed)
						.saturating_add(CallAuthorizationPolicy::fee_accounts_weight());

					// utility.batch and native proxy dispatch can catch a child's error.
					with_storage_layer(|| {
						let mut result = AccountCommitments::dispatch(call, origin, bypass_filter)?;
						AccountSecurity::update_account_group(&owner, &previous)?;
						if let Some(actual_weight) = &mut result.actual_weight {
							actual_weight.saturating_accrue(weight);
						}
						Ok(result)
					})
				}

				fn weight(call: &RuntimeCall) -> Weight {
					let mut weight = AccountCommitments::weight(call);
					if let Some(removed) = Self::proxy_change_bound(call) {
						weight.saturating_accrue(AccountSecurity::wallet_update_weight(removed));
						weight.saturating_accrue(CallAuthorizationPolicy::fee_accounts_weight());
					}
					weight
				}
			}

			impl AccountCallDispatcher {
				fn proxy_change_bound(call: &RuntimeCall) -> Option<u32> {
					match call {
						RuntimeCall::Proxy(ProxyCall::remove_proxy {
							proxy_type: MiningBidRealPaysFee,
							..
						}) => Some(1),
						RuntimeCall::Proxy(
							ProxyCall::remove_proxies { .. } | ProxyCall::kill_pure { .. },
						) => Some(<Runtime as ProxyConfig>::MaxProxies::get().into()),
						_ => None,
					}
				}
			}
		}
	};
}

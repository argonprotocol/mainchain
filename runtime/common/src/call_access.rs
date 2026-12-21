//! Connect each concrete runtime's account and fee rules to shared native dispatch machinery.

#[macro_export]
macro_rules! runtime_call_access {
	() => {
		mod call_access {
			use super::{call_authorization::CallAuthorizationPolicy, *};
			use argon_primitives::AccountSecurityProviderWeightInfo;

			type Weights = super::weights::pallet_account_security::WeightInfo<Runtime>;

			pub struct RuntimeCallAccess;

			impl AccountCallFilter<Runtime> for RuntimeCallAccess {
				fn operational_registration(
					call: &RuntimeCall,
				) -> Option<(
					[AccountId; 3],
					&pallet_account_security::OperationalRegistrationConsent<Runtime>,
				)> {
					let RuntimeCall::OperationalAccounts(
						pallet_operational_accounts::Call::register {
							registration:
								pallet_operational_accounts::Registration::V2(registration),
						},
					) = call
					else {
						return None
					};
					Some((
						[
							registration.operational_account.clone(),
							registration.vault_account.clone(),
							registration.mining_account.clone(),
						],
						&registration.consent,
					))
				}
				fn canonical_operational_registration(call: &RuntimeCall) -> Option<RuntimeCall> {
					let mut canonical = call.clone();
					let RuntimeCall::OperationalAccounts(
						pallet_operational_accounts::Call::register {
							registration:
								pallet_operational_accounts::Registration::V2(registration),
						},
					) = &mut canonical
					else {
						return None
					};
					registration.consent.approvals.clear();
					Some(canonical)
				}

				fn ensure_allowed(
					account: &AccountId,
					call: &RuntimeCall,
					authorization_group: Option<&AccountId>,
				) -> Result<(), AccountSecurityError<Runtime>> {
					let mut inspection = AuthorizationInspection::default();
					CallTraversal::new(
						MaxAccountSecurityCallDepth::get(),
						MaxAccountSecurityCalls::get(),
					)
					.inspect::<Runtime, _>(
						call,
						account,
						true,
						0,
						&mut |call, account, executes, depth, structure| {
							let context = AuthorizationContext {
								account: account.clone(),
								authorized_group: authorization_group.cloned(),
								executes,
							};
							let mut requirements =
								CallAuthorizationPolicy::requirements(call, &context)?;
							if let Some(voter) = structure.voting_account(account) {
								requirements
									.insert(0, CallRequirement::ChangesMultisigApprovals(voter));
							}
							AccountSecurity::check_call_requirements(
								call,
								&context,
								depth,
								structure.is_leaf(),
								requirements,
								&mut inspection,
							)
						},
					)
					.map_err(|error| match error {
						InspectionError::CallLimitExceeded =>
							AccountSecurityError::<Runtime>::CallLimitExceeded,
						InspectionError::InvalidLookup =>
							AccountSecurityError::<Runtime>::InvalidProxy,
						InspectionError::Policy(error) => error,
					})?;
					AccountSecurity::ensure_inspection_authorized(&inspection)
				}

				fn weight(call: &RuntimeCall) -> Weight {
					let leaf = Weights::authorization_leaf();
					CallTraversal::new(
						MaxAccountSecurityCallDepth::get(),
						MaxAccountSecurityCalls::get(),
					)
					.weight::<Runtime>(call, 0, leaf, &mut |call, depth, structure| {
						if let RuntimeCall::AccountSecurity(security) = call {
							if let pallet_account_security::Call::link_accounts {
								linked_accounts,
								..
							} |
							pallet_account_security::Call::unlink_accounts {
								linked_accounts,
								..
							} = security
							{
								let membership = pallet_account_security::ProviderWeights::<Runtime>::default_account()
									.saturating_mul(linked_accounts.len() as u64 + 1);
								return (
									leaf.saturating_add(membership)
										.saturating_add(Weights::authorization_protection()),
									false,
								)
							}
							if depth != 0 &&
								matches!(
									security,
									pallet_account_security::Call::update_policy { .. } |
										pallet_account_security::Call::cancel_policy_update { .. }
								) {
								return (
									leaf.saturating_add(Weights::authorization_protection()),
									false,
								)
							}
							return (leaf, false)
						}
						if !structure.signatories_within_bound() {
							return (leaf, false)
						}
						let policy = CallAuthorizationPolicy::inspection_weight(call);
						let native = match structure {
							CallStructure::Batch { .. } | CallStructure::Either { .. } =>
								Weights::authorization_batch(),
							CallStructure::Proxy { .. } | CallStructure::Derivative { .. } =>
								Weights::authorization_derivative(),
							CallStructure::RootOnly { .. } =>
								return (policy.saturating_add(leaf), false),
							CallStructure::Multisig {
								other_signatories, call: Some(call), ..
							} => Weights::authorization_multisig(
								other_signatories.len() as u32,
								call.encoded_size().min(u32::MAX as usize) as u32,
							),
							CallStructure::MultisigOne { other_signatories, .. } =>
								Weights::authorization_multisig_derivation(
									other_signatories.len() as u32
								),
							CallStructure::Multisig { other_signatories, call: None, .. } =>
								Weights::authorization_multisig_derivation(
									other_signatories.len() as u32
								)
								.saturating_add(Weights::authorization_protection()),
							CallStructure::Leaf => return (policy.max(leaf), true),
						};
						(policy.saturating_add(native), true)
					})
				}

				fn primary_account(account: &AccountId) -> AccountId {
					CallAuthorizationPolicy::primary_account(account)
				}

				fn primary_accounts(account: &AccountId) -> Vec<AccountId> {
					CallAuthorizationPolicy::primary_accounts(account)
				}

				fn primary_account_weight() -> Weight {
					CallAuthorizationPolicy::primary_account_weight()
				}

				fn primary_accounts_weight() -> Weight {
					CallAuthorizationPolicy::primary_accounts_weight()
				}

				#[cfg(feature = "runtime-benchmarks")]
				fn prepare_benchmark_fee_account(account: &AccountId, index: u32) {
					CallAuthorizationPolicy::prepare_benchmark_fee_account(account, index);
				}

				#[cfg(feature = "runtime-benchmarks")]
				fn prepare_benchmark_fee_roles(owner: &AccountId, wallets: &[AccountId]) {
					CallAuthorizationPolicy::prepare_benchmark_fee_roles(owner, wallets);
				}

				#[cfg(feature = "runtime-benchmarks")]
				fn prepare_benchmark_account(member: &AccountId, default_account: &AccountId) {
					CallAuthorizationPolicy::prepare_benchmark_account(member, default_account);
				}
			}
		}
	};
}

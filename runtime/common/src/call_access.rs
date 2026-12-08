//! Connect each concrete runtime's account and fee rules to shared native dispatch machinery.

#[macro_export]
macro_rules! runtime_call_access {
	() => {
		mod call_access {
			use super::{call_authorization::CallAuthorizationPolicy, *};

			type Weights = super::weights::pallet_account_security::WeightInfo<Runtime>;

			pub struct RuntimeCallAccess;

			impl AccountCallFilter<Runtime> for RuntimeCallAccess {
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

				fn fee_accounts(owner: &AccountId) -> Vec<AccountId> {
					CallAuthorizationPolicy::fee_accounts(owner)
				}

				fn max_primary_accounts() -> u32 {
					CallAuthorizationPolicy::max_primary_accounts()
				}

				fn max_fee_accounts() -> u32 {
					CallAuthorizationPolicy::max_fee_accounts()
				}

				fn primary_account_weight() -> Weight {
					CallAuthorizationPolicy::primary_account_weight()
				}

				fn primary_accounts_weight() -> Weight {
					CallAuthorizationPolicy::primary_accounts_weight()
				}

				fn fee_accounts_weight() -> Weight {
					CallAuthorizationPolicy::fee_accounts_weight()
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

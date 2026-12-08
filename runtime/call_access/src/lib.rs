#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

use codec::{Decode, Encode};
use polkadot_sdk::{
	frame_support::{
		traits::{Get, InstanceFilter, IsSubType, IsType},
		weights::Weight,
	},
	frame_system,
	pallet_multisig::{self, Call as Multisig},
	pallet_proxy::{self, Call as Proxy},
	pallet_utility::{self, Call as Utility},
	sp_core::hashing::blake2_256,
	sp_runtime::{
		traits::{BlockNumberProvider, Hash, Saturating, StaticLookup, Zero},
		transaction_validity::{InvalidTransaction, TransactionValidityError},
	},
};

pub type RuntimeCallOf<T> = <T as frame_system::Config>::RuntimeCall;
type LookupSourceOf<T> = <<T as frame_system::Config>::Lookup as StaticLookup>::Source;
type ProxyBlockNumberOf<T> =
	<<T as pallet_proxy::Config>::BlockNumberProvider as BlockNumberProvider>::BlockNumber;

/// Native dispatch capabilities used by runtime filters, without imposing them on consumer pallets.
pub trait NativeCallConfig:
	frame_system::Config<
		RuntimeCall: IsSubType<Utility<Self>> + IsSubType<Proxy<Self>> + IsSubType<Multisig<Self>>,
	> + pallet_proxy::Config<RuntimeCall: IsType<RuntimeCallOf<Self>>>
	+ pallet_multisig::Config<RuntimeCall: IsType<RuntimeCallOf<Self>>>
	+ pallet_utility::Config<RuntimeCall: IsType<RuntimeCallOf<Self>>>
{
}

impl<T> NativeCallConfig for T
where
	T: frame_system::Config
		+ pallet_proxy::Config<RuntimeCall: IsType<RuntimeCallOf<T>>>
		+ pallet_multisig::Config<RuntimeCall: IsType<RuntimeCallOf<T>>>
		+ pallet_utility::Config<RuntimeCall: IsType<RuntimeCallOf<T>>>,
	RuntimeCallOf<T>: IsSubType<Utility<T>> + IsSubType<Proxy<T>> + IsSubType<Multisig<T>>,
{
}

/// One level of borrowed dispatch structure. Leaf policies retain the original RuntimeCall.
/// This describes potential execution; it never grants native proxy or multisig authority.
pub enum CallStructure<'a, T: NativeCallConfig> {
	/// No embedded native dispatch. The consumer inspects the original call.
	Leaf,
	/// Immediate batch children; atomic batches roll back their children together.
	Batch {
		/// Calls in native dispatch order.
		calls: &'a [<T as pallet_utility::Config>::RuntimeCall],
		/// True only for utility::batch_all.
		atomic: bool,
	},
	/// Both conditional branches are visible even though only one may succeed.
	Either {
		/// First attempted operation.
		main: &'a RuntimeCallOf<T>,
		/// Operation attempted when the main call fails.
		fallback: &'a RuntimeCallOf<T>,
	},
	/// Signed dispatch from a utility derivative account.
	Derivative {
		/// Native derivative index, scoped to the current signed account.
		index: u16,
		/// Operation dispatched under the derived account.
		call: &'a RuntimeCallOf<T>,
	},
	/// A wrapper requiring Root; its child need not receive a Root origin.
	RootOnly {
		/// Embedded operation. Signed-account inspection stops at this wrapper.
		call: &'a RuntimeCallOf<T>,
	},
	/// Native proxy delivery; structural fields alone do not establish permission.
	Proxy {
		/// Account whose native proxy delegation is used.
		real: &'a LookupSourceOf<T>,
		/// Explicit delegate for proxy_announced; otherwise the current signer.
		delegate: Option<&'a LookupSourceOf<T>>,
		/// Optional exact native proxy type requested by the submitter.
		force_proxy_type: &'a Option<T::ProxyType>,
		/// Operation filtered and dispatched by the native proxy pallet.
		call: &'a RuntimeCallOf<T>,
	},
	/// Native threshold-one dispatch, which does not store pending approvals.
	MultisigOne {
		/// Other native signers; the current signer is included when deriving the account.
		other_signatories: &'a [T::AccountId],
		/// Operation dispatched immediately by the native multisig pallet.
		call: &'a RuntimeCallOf<T>,
	},
	/// Native full-call or hash-only approval; execution depends on pending native state.
	Multisig {
		/// Native number of signers required to dispatch.
		threshold: u16,
		/// Other native signers, excluding the current signer.
		other_signatories: &'a [T::AccountId],
		/// Full operation for as_multi; absent for a hash-only approve_as_multi vote.
		call: Option<&'a RuntimeCallOf<T>>,
	},
}

/// Native traversal failure or a rejection from the consuming filter.
pub enum InspectionError<E> {
	/// Nesting, total visits, or the native signatory list exceeds its inspection bound.
	CallLimitExceeded,
	/// A proxy principal cannot be resolved by the runtime lookup.
	InvalidLookup,
	/// The consumer rejected this operation or its current dispatch context.
	Policy(E),
}

/// One visit budget shared across all branches of a call tree.
pub struct CallTraversal {
	max_depth: u32,
	max_calls: u32,
	visited_calls: u32,
}

impl CallTraversal {
	pub fn new(max_depth: u32, max_calls: u32) -> Self {
		Self { max_depth, max_calls, visited_calls: 0 }
	}

	/// Inspect potential signed dispatches. Pending multisig children remain visible for
	/// composition checks, with executes=false. Return false to stop at a consumer-owned call.
	pub fn inspect<T: NativeCallConfig, E>(
		&mut self,
		call: &RuntimeCallOf<T>,
		account: &T::AccountId,
		executes: bool,
		depth: u32,
		check: &mut impl FnMut(
			&RuntimeCallOf<T>,
			&T::AccountId,
			bool,
			u32,
			&CallStructure<'_, T>,
		) -> Result<bool, E>,
	) -> Result<(), InspectionError<E>> {
		self.walk::<T, _, E>(
			call,
			&(account.clone(), executes),
			depth,
			&mut |call, (account, executes), depth, structure| {
				if !structure.signatories_within_bound() {
					return Err(InspectionError::CallLimitExceeded)
				}
				if !check(call, account, *executes, depth, structure)
					.map_err(InspectionError::Policy)?
				{
					return Ok(None)
				}
				if structure.children().next().is_none() {
					return Ok(None)
				}
				structure
					.child_account(account, *executes)
					.map_err(|()| InspectionError::InvalidLookup)
			},
		)
	}

	/// Validate leaves through permitted proxy delivery and ordinary batches. Other wrappers
	/// remain whole inputs, preserving their native execution and pool-key boundaries.
	pub fn validate_proxy_batches<T: NativeCallConfig>(
		call: &RuntimeCallOf<T>,
		signer: Option<&T::AccountId>,
		validate: &mut impl FnMut(
			&RuntimeCallOf<T>,
			Option<&T::AccountId>,
		) -> Result<(), TransactionValidityError>,
	) -> Result<(), TransactionValidityError> {
		Self::new(u32::MAX, u32::MAX)
			.walk::<T, _, _>(call, &signer.cloned(), 0, &mut |call, signer, _, structure| {
				if let Some(signer) = signer &&
					let Some((real, _)) = structure.proxy_authority(signer)
				{
					return Ok(Some(Some(real)))
				}
				if matches!(structure, CallStructure::Batch { .. }) {
					return Ok(Some(signer.clone()))
				}
				validate(call, signer.as_ref()).map_err(InspectionError::Policy)?;
				Ok(None)
			})
			.map_err(|error| match error {
				InspectionError::Policy(error) => error,
				_ => InvalidTransaction::ExhaustsResources.into(),
			})
	}

	/// Storage-free cost selection over the same walker. Charge rejected_cost for the first
	/// over-budget visit, where actual inspection stops before invoking its consumer.
	pub fn weight<T: NativeCallConfig>(
		&mut self,
		call: &RuntimeCallOf<T>,
		depth: u32,
		rejected_cost: Weight,
		cost: &mut impl FnMut(&RuntimeCallOf<T>, u32, &CallStructure<'_, T>) -> (Weight, bool),
	) -> Weight {
		let mut weight = Weight::zero();
		let result = self.walk::<T, _, ()>(call, &(), depth, &mut |call, _, depth, structure| {
			let (node_cost, descend) = cost(call, depth, structure);
			weight = weight.saturating_add(node_cost);
			Ok(descend.then_some(()))
		});
		if result.is_err() {
			weight = weight.saturating_add(rejected_cost);
		}
		weight
	}

	/// All inspection and weight paths share this recursion and its visit budget.
	fn walk<T: NativeCallConfig, C, E>(
		&mut self,
		call: &RuntimeCallOf<T>,
		context: &C,
		depth: u32,
		visit: &mut impl FnMut(
			&RuntimeCallOf<T>,
			&C,
			u32,
			&CallStructure<'_, T>,
		) -> Result<Option<C>, InspectionError<E>>,
	) -> Result<(), InspectionError<E>> {
		self.visited_calls = self.visited_calls.saturating_add(1);
		if depth > self.max_depth {
			return Err(InspectionError::CallLimitExceeded)
		}
		if self.visited_calls > self.max_calls {
			return Err(InspectionError::CallLimitExceeded)
		}
		let structure = CallStructure::<T>::of(call);
		let Some(child_context) = visit(call, context, depth, &structure)? else { return Ok(()) };
		for child in structure.children() {
			self.walk::<T, C, E>(child, &child_context, depth + 1, visit)?;
		}
		Ok(())
	}
}

impl<'a, T: NativeCallConfig> CallStructure<'a, T> {
	/// This is the sole native-wrapper extraction match.
	pub fn of(call: &'a RuntimeCallOf<T>) -> Self {
		if let Some(call) = call.is_sub_type() {
			return match call {
				Utility::batch { calls } | Utility::force_batch { calls } =>
					Self::Batch { calls, atomic: false },
				Utility::batch_all { calls } => Self::Batch { calls, atomic: true },
				Utility::if_else { main, fallback } => Self::Either {
					main: main.as_ref().into_ref(),
					fallback: fallback.as_ref().into_ref(),
				},
				Utility::as_derivative { index, call } =>
					Self::Derivative { index: *index, call: call.as_ref().into_ref() },
				Utility::dispatch_as { call, .. } |
				Utility::dispatch_as_fallible { call, .. } |
				Utility::with_weight { call, .. } => Self::RootOnly { call: call.as_ref().into_ref() },
				Utility::__Ignore(..) => Self::Leaf,
			}
		}
		if let Some(call) = call.is_sub_type() {
			return match call {
				Proxy::proxy { real, force_proxy_type, call } => Self::Proxy {
					real,
					delegate: None,
					force_proxy_type,
					call: call.as_ref().into_ref(),
				},
				Proxy::proxy_announced { real, delegate, force_proxy_type, call } => Self::Proxy {
					real,
					delegate: Some(delegate),
					force_proxy_type,
					call: call.as_ref().into_ref(),
				},
				Proxy::add_proxy { .. } |
				Proxy::remove_proxy { .. } |
				Proxy::remove_proxies { .. } |
				Proxy::create_pure { .. } |
				Proxy::kill_pure { .. } |
				Proxy::announce { .. } |
				Proxy::remove_announcement { .. } |
				Proxy::reject_announcement { .. } |
				Proxy::poke_deposit { .. } |
				Proxy::__Ignore(..) => Self::Leaf,
			}
		}
		if let Some(call) = call.is_sub_type() {
			return match call {
				Multisig::as_multi_threshold_1 { other_signatories, call } =>
					Self::MultisigOne { other_signatories, call: call.as_ref().into_ref() },
				Multisig::as_multi { threshold, other_signatories, call, .. } => Self::Multisig {
					threshold: *threshold,
					other_signatories,
					call: Some(call.as_ref().into_ref()),
				},
				Multisig::approve_as_multi { threshold, other_signatories, .. } =>
					Self::Multisig { threshold: *threshold, other_signatories, call: None },
				Multisig::cancel_as_multi { .. } |
				Multisig::poke_deposit { .. } |
				Multisig::__Ignore(..) => Self::Leaf,
			}
		}
		Self::Leaf
	}

	pub fn children(&self) -> impl Iterator<Item = &'a RuntimeCallOf<T>> {
		let (calls, first, second) = match self {
			Self::Batch { calls, .. } => (*calls, None, None),
			Self::Either { main, fallback } => (&[][..], Some(*main), Some(*fallback)),
			Self::Derivative { call, .. } |
			Self::RootOnly { call } |
			Self::Proxy { call, .. } |
			Self::MultisigOne { call, .. } => (&[][..], Some(*call), None),
			Self::Multisig { call, .. } => (&[][..], *call, None),
			_ => (&[][..], None, None),
		};
		calls.iter().map(IsType::into_ref).chain(first).chain(second)
	}

	pub fn is_leaf(&self) -> bool {
		matches!(self, Self::Leaf | Self::Multisig { call: None, .. })
	}

	pub fn batch_calls(&self) -> Option<&'a [<T as pallet_utility::Config>::RuntimeCall]> {
		match self {
			Self::Batch { calls, .. } => Some(calls),
			_ => None,
		}
	}

	pub fn atomic_batch_calls(&self) -> Option<&'a [<T as pallet_utility::Config>::RuntimeCall]> {
		match self {
			Self::Batch { calls, atomic: true } => Some(calls),
			_ => None,
		}
	}

	pub fn unwrapped_proxy_call(mut call: &'a RuntimeCallOf<T>) -> Option<&'a RuntimeCallOf<T>> {
		let mut inner = None;
		while let Self::Proxy { call: child, .. } = Self::of(call) {
			inner = Some(child);
			call = child;
		}
		inner
	}

	pub fn validated_proxy_context(
		mut call: &'a RuntimeCallOf<T>,
		mut signer: Option<T::AccountId>,
	) -> (&'a RuntimeCallOf<T>, Option<T::AccountId>) {
		loop {
			let Some(delegate) = signer.as_ref() else { return (call, signer) };
			let structure = Self::of(call);
			let Self::Proxy { call: child, .. } = structure else { return (call, signer) };
			let Some((real, _)) = structure.proxy_authority(delegate) else {
				return (call, signer)
			};
			call = child;
			signer = Some(real);
		}
	}

	pub fn voting_account(&self, account: &T::AccountId) -> Option<T::AccountId> {
		match self {
			Self::Multisig { threshold, other_signatories, .. } =>
				Some(multisig_account::<T>(account, *threshold, other_signatories)),
			_ => None,
		}
	}

	pub fn signatories_within_bound(&self) -> bool {
		match self {
			Self::Multisig { other_signatories, .. } |
			Self::MultisigOne { other_signatories, .. } =>
				other_signatories.len() < T::MaxSignatories::get() as usize,
			_ => true,
		}
	}

	fn child_account(
		&self,
		account: &T::AccountId,
		executes: bool,
	) -> Result<Option<(T::AccountId, bool)>, ()> {
		let account = match self {
			Self::Derivative { index, .. } =>
				pallet_utility::derivative_account_id(account.clone(), *index),
			Self::RootOnly { .. } => return Ok(None),
			Self::Proxy { real, .. } => T::Lookup::lookup((*real).clone()).map_err(|_| ())?,
			Self::MultisigOne { other_signatories, .. } =>
				multisig_account::<T>(account, 1, other_signatories),
			Self::Multisig { threshold, other_signatories, call: Some(call) } => {
				let multisig = multisig_account::<T>(account, *threshold, other_signatories);
				let completes =
					pallet_multisig::Multisigs::<T>::get(&multisig, call.using_encoded(blake2_256))
						.is_some_and(|pending| {
							pending.approvals.len() +
								usize::from(!pending.approvals.contains(account)) >=
								usize::from(*threshold)
						});
				return Ok(Some((multisig, executes && completes)))
			},
			_ => account.clone(),
		};
		Ok(Some((account, executes)))
	}

	/// Read-only native proxy permission, delay and announcement checks. Returns the principal
	/// and selected proxy type; native dispatch remains authoritative for actual execution.
	pub fn proxy_authority(&self, signer: &T::AccountId) -> Option<(T::AccountId, T::ProxyType)> {
		let Self::Proxy { real, delegate, force_proxy_type, call } = self else { return None };
		let real = T::Lookup::lookup((*real).clone()).ok()?;
		let signer = match delegate {
			Some(delegate) => T::Lookup::lookup((*delegate).clone()).ok()?,
			None => signer.clone(),
		};
		let definition =
			pallet_proxy::Pallet::<T>::find_proxy(&real, &signer, (*force_proxy_type).clone())
				.ok()?;
		if delegate.is_some() {
			if !Self::has_mature_announcement(&signer, &real, call, definition.delay) {
				return None
			}
		} else if !definition.delay.is_zero() {
			return None
		}

		// Preserve the existing SDK-v46 compatibility guard; do_proxy keeps these checks private.
		let allowed = match call.is_sub_type() {
			Some(Proxy::add_proxy { proxy_type, .. } | Proxy::remove_proxy { proxy_type, .. })
				if !definition.proxy_type.is_superset(proxy_type) =>
				false,
			Some(Proxy::remove_proxies { .. } | Proxy::kill_pure { .. })
				if definition.proxy_type != T::ProxyType::default() =>
				false,
			_ => definition
				.proxy_type
				.filter(<T as pallet_proxy::Config>::RuntimeCall::from_ref(call)),
		};
		if !allowed {
			return None
		}
		Some((real, definition.proxy_type))
	}

	fn has_mature_announcement(
		delegate: &T::AccountId,
		real: &T::AccountId,
		call: &RuntimeCallOf<T>,
		delay: ProxyBlockNumberOf<T>,
	) -> bool {
		let now = <T as pallet_proxy::Config>::BlockNumberProvider::current_block_number();
		let hash = T::CallHasher::hash_of(call);
		let (announcements, _) = pallet_proxy::Pallet::<T>::announcements(delegate.clone());
		announcements.iter().any(|announcement| {
			type Record<T> = AnnouncementRecord<
				<T as frame_system::Config>::AccountId,
				<<T as pallet_proxy::Config>::CallHasher as Hash>::Output,
				ProxyBlockNumberOf<T>,
			>;
			let encoded = announcement.encode();
			let Ok(record) = Record::<T>::decode(&mut encoded.as_slice()) else { return false };

			if record.real != *real {
				return false
			}
			if record.call_hash != hash {
				return false
			}
			now.saturating_sub(record.height) >= delay
		})
	}
}

/// Derive a native multisig identity; callers bound the list before allocating it.
pub fn multisig_account<T: pallet_multisig::Config>(
	account: &T::AccountId,
	threshold: u16,
	others: &[T::AccountId],
) -> T::AccountId {
	let mut signatories = others.to_vec();
	signatories.push(account.clone());
	signatories.sort();
	pallet_multisig::Pallet::<T>::multi_account_id(&signatories, threshold)
}

#[derive(Decode)]
struct AnnouncementRecord<AccountId, CallHash, BlockNumber> {
	real: AccountId,
	call_hash: CallHash,
	height: BlockNumber,
}

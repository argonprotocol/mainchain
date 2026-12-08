#[macro_export]
macro_rules! call_filters {
	() => {
		pub struct BaseCallFilter;
		impl Contains<RuntimeCall> for BaseCallFilter {
			fn contains(call: &RuntimeCall) -> bool {
				// placeholder for filter
				match call {
					RuntimeCall::System(..) => true,
					_ => true,
				}
			}
		}

		/// Calls that cannot be paused by the tx-pause pallet.
		pub struct TxPauseWhitelistedCalls;

		impl Contains<RuntimeCallNameOf<Runtime>> for TxPauseWhitelistedCalls {
			fn contains(full_name: &RuntimeCallNameOf<Runtime>) -> bool {
				#[allow(clippy::match_like_matches_macro)]
				match (full_name.0.as_slice(), full_name.1.as_slice()) {
					(b"System", _) => true,
					_ => false,
				}
			}
		}

		/// The type used to represent the kinds of proxying allowed.
		#[derive(
			Copy,
			Clone,
			Eq,
			PartialEq,
			Ord,
			PartialOrd,
			TypeInfo,
			Encode,
			Decode,
			DecodeWithMemTracking,
			Debug,
			MaxEncodedLen,
		)]
		pub enum ProxyType {
			#[codec(index = 0)]
			Any,
			#[codec(index = 4)]
			MiningBidRealPaysFee,
		}
		impl Default for ProxyType {
			fn default() -> Self {
				Self::Any
			}
		}
		impl InstanceFilter<RuntimeCall> for ProxyType {
			fn filter(&self, c: &RuntimeCall) -> bool {
				match self {
					ProxyType::Any => true,
					ProxyType::MiningBidRealPaysFee => {
						let is_bid = |call: &RuntimeCall| {
							matches!(
								call,
								RuntimeCall::MiningSlot(
									pallet_mining_slot::Call::bid { .. } |
										pallet_mining_slot::Call::bid_max { .. }
								)
							)
						};
						if is_bid(c) {
							return true
						}
						CallStructure::<Runtime>::of(c)
							.batch_calls()
							.is_some_and(|calls| calls.iter().all(|call| is_bid(call.into_ref())))
					},
				}
			}
			fn is_superset(&self, o: &Self) -> bool {
				match (self, o) {
					(x, y) if x == y => true,
					(ProxyType::Any, _) => true,
					_ => false,
				}
			}
		}
	};
}

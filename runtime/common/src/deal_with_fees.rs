#[macro_export]
macro_rules! deal_with_fees {
	() => {
		use argon_primitives::treasury::{
			TreasuryPositionProvider, TreasuryPositionProviderWeightInfo,
		};
		use sp_runtime::AccountId32;
		pub struct DealWithFees<R>(PhantomData<R>);

		impl<R> OnUnbalanced<fungible::Credit<AccountId, pallet_balances::Pallet<R, ArgonToken>>>
			for DealWithFees<R>
		where
			R: frame_system::Config<AccountId = AccountId32>
				+ pallet_block_rewards::Config<Balance = Balance>
				+ pallet_balances::Config<ArgonToken, Balance = Balance>,
			AccountIdOf<R>: From<AccountId> + Into<AccountId>,
			<R as frame_system::Config>::RuntimeEvent: From<pallet_balances::Event<R, ArgonToken>>,
		{
			fn on_nonzero_unbalanced(
				imbalance: fungible::Credit<AccountId, pallet_balances::Pallet<R, ArgonToken>>,
			) {
				let author = pallet_block_rewards::Pallet::<R>::fees_account();
				let amount = imbalance.peek();
				match <R as pallet_block_rewards::Config>::PositionProvider::deposit_mining_earnings::<
					pallet_balances::Pallet<R, ArgonToken>,
				>(&author, imbalance)
				{
					Ok(()) => pallet_block_rewards::Pallet::<R>::track_fee(amount),
					Err(error) => log::warn!("Failed to deposit mining fees: {error:?}"),
				}
			}
		}

		pub struct WithMiningFeeWeights<R, Base>(PhantomData<(R, Base)>);

		impl<R, Base> pallet_transaction_payment::WeightInfo for WithMiningFeeWeights<R, Base>
		where
			R: pallet_block_rewards::Config<Balance = Balance>,
			Base: pallet_transaction_payment::WeightInfo,
		{
			fn charge_transaction_payment() -> Weight {
				let mining_fee_weight = <R::PositionProvider as TreasuryPositionProvider<
					R::AccountId,
					Balance,
				>>::Weights::deposit_mining_earnings();
				Base::charge_transaction_payment().saturating_add(mining_fee_weight)
			}
		}
	};
}

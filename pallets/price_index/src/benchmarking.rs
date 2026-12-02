use super::*;
use argon_primitives::{bitcoin::SATOSHIS_PER_BITCOIN, PriceProvider, MICROGONS_PER_ARGON};
use frame_support::{dispatch::CheckIfFeeless, traits::Hooks};
use frame_system::RawOrigin;
use pallet_prelude::benchmarking::{set_benchmark_mining_clock, BenchmarkMiningClock};
use polkadot_sdk::frame_benchmarking::v2::*;

#[benchmarks]
mod benchmarks {
	use super::*;

	#[benchmark]
	fn provider_is_feeless() {
		let caller: T::AccountId = whitelisted_caller();
		Operator::<T>::put(&caller);
		let call = Call::<T>::submit {
			index: benchmark_price_index(1),
			ethereum: None,
			stabilizer_pool_revision: None,
		};
		let origin = RawOrigin::Signed(caller).into();

		#[block]
		{
			assert!(core::hint::black_box(&call).is_feeless(&origin));
		}
	}

	#[benchmark]
	fn submit() -> Result<(), BenchmarkError> {
		let caller: T::AccountId = whitelisted_caller();
		let bucket_ticks = T::TicksPerFrame::get().div_ceil(24).max(1);
		let mut index = benchmark_price_index(48 * bucket_ticks);
		index.usdc_usd_price = Some(FixedU128::one());
		index.argon_usd_price = FixedU128::from_rational(9, 10);
		let pool_source = T::StabilizerPool::price_source()
			.ok_or(BenchmarkError::Stop("submit requires an approved pool price source"))?;
		let previous = PriceIndex { tick: index.tick - 1, ..index };
		Current::<T>::put(previous);
		let ethereum = EthereumPriceIndex {
			ethereum_usd_price: FixedU128::from_u32(3_000),
			ethereum_gas_price_wei: 1_000_000_000,
			tick: index.tick,
		};
		Operator::<T>::put(caller.clone());
		set_benchmark_mining_clock(BenchmarkMiningClock {
			current_frame_id: 1,
			current_tick: index.tick,
			did_start_new_frame: false,
		});
		#[cfg(test)]
		crate::mock::CurrentTick::set(index.tick);
		let mut history = BoundedVec::default();
		for bucket in (0..48).rev() {
			history
				.try_push(CpiMeasurementBucket {
					tick_range: (bucket * bucket_ticks, (bucket + 1) * bucket_ticks),
					total_cpi: ArgonCPI::zero(),
					measurements_count: 1,
				})
				.map_err(|_| BenchmarkError::Stop("CPI benchmark history overflow"))?;
		}
		HistoricArgonCPI::<T>::put(history);

		#[extrinsic_call]
		submit(
			RawOrigin::Signed(caller.clone()),
			index,
			Some(ethereum),
			Some(pool_source.revision),
		);

		assert_eq!(Current::<T>::get(), Some(index));
		assert_eq!(LastValid::<T>::get(), Some(previous));
		assert_eq!(CurrentEthereumPrice::<T>::get(), Some(ethereum));

		assert!(!HistoricEthereumPricesByFrame::<T>::get().is_empty());

		Ok(())
	}

	#[benchmark]
	fn set_operator() -> Result<(), BenchmarkError> {
		let operator: T::AccountId = whitelisted_caller();

		#[extrinsic_call]
		set_operator(RawOrigin::Root, operator.clone());

		assert_eq!(Operator::<T>::get(), Some(operator));

		Ok(())
	}

	#[benchmark]
	fn on_initialize() -> Result<(), BenchmarkError> {
		let index = benchmark_price_index(10);
		Current::<T>::put(index);
		CurrentFrameArgonotAverage::<T>::put(ArgonotAverageFrameAccumulator {
			frame_id: 1,
			total_microgons_per_argonot: T::Balance::from(2 * MICROGONS_PER_ARGON),
			sample_count: 2,
		});
		set_benchmark_mining_clock(BenchmarkMiningClock {
			current_frame_id: 2,
			current_tick: index.tick,
			did_start_new_frame: true,
		});

		#[block]
		{
			let _ = Pallet::<T>::on_initialize(1u32.into());
		}

		assert_eq!(LastValid::<T>::get(), Some(index));
		assert!(CurrentFrameArgonotAverage::<T>::get().is_some());
		assert!(!HistoricArgonotFloorByFrame::<T>::get().is_empty());

		Ok(())
	}

	#[benchmark]
	fn provider_get_lowest_microgons_per_argonot() -> Result<(), BenchmarkError> {
		let frame_id: FrameId = 2;
		let price = T::Balance::from(3 * MICROGONS_PER_ARGON);
		HistoricArgonotFloorByFrame::<T>::mutate(|history| {
			let _ = history.try_insert(frame_id, price);
		});

		#[block]
		{
			assert_eq!(
				<Pallet<T> as PriceProvider<T::Balance>>::get_lowest_microgons_per_argonot(1),
				Some(price)
			);
		}

		Ok(())
	}

	#[benchmark]
	fn provider_get_average_cpi_for_ticks() -> Result<(), BenchmarkError> {
		let cpi = ArgonCPI::from_rational(1, 20);
		let mut history = BoundedVec::default();
		for bucket in 0..48 {
			history
				.try_push(CpiMeasurementBucket {
					tick_range: (bucket * 60, (bucket + 1) * 60),
					total_cpi: cpi,
					measurements_count: 1,
				})
				.map_err(|_| BenchmarkError::Stop("CPI benchmark history overflow"))?;
		}
		HistoricArgonCPI::<T>::put(history);

		#[block]
		{
			assert_eq!(
				<Pallet<T> as PriceProvider<T::Balance>>::get_average_cpi_for_ticks((0, 48 * 60)),
				cpi
			);
		}
		Ok(())
	}

	#[benchmark]
	fn provider_get_average_microgons_per_argonot() -> Result<(), BenchmarkError> {
		let frame_id: FrameId = 2;
		let price = T::Balance::from(3 * MICROGONS_PER_ARGON);
		let mut history = BoundedBTreeMap::<_, _, T::MaxArgonotAverageHistoryFrames>::new();
		for offset in 0..T::MaxArgonotAverageHistoryFrames::get() {
			history
				.try_insert(frame_id + FrameId::from(offset), price)
				.map_err(|_| BenchmarkError::Stop("Argonot average history overflow"))?;
		}
		HistoricArgonotAverageByFrame::<T>::put(history);
		let frame_id =
			frame_id + FrameId::from(T::MaxArgonotAverageHistoryFrames::get().saturating_sub(1));

		#[block]
		{
			// Treasury values stakes and the next vault snapshot from this same entry.
			// Measure both lookups so the cache shares their database read and proof.
			for _ in 0..2 {
				assert_eq!(
					<Pallet<T> as PriceProvider<T::Balance>>::get_average_microgons_per_argonot(
						frame_id
					),
					Some(price)
				);
			}
		}
		Ok(())
	}

	#[benchmark]
	fn provider_get_ethereum_prices() -> Result<(), BenchmarkError> {
		let tick = 10;
		Current::<T>::put(benchmark_price_index(tick));
		CurrentEthereumPrice::<T>::put(EthereumPriceIndex {
			ethereum_usd_price: FixedU128::from_u32(3_000),
			ethereum_gas_price_wei: 1_000_000_000,
			tick,
		});
		let mut average = EthereumPriceFrameAccumulator::default();
		average.record(FixedU128::from_u32(3_000), 1_000_000_000);
		HistoricEthereumPricesByFrame::<T>::mutate(|history| {
			let _ = history.try_insert(1, average);
		});
		set_benchmark_mining_clock(BenchmarkMiningClock {
			current_frame_id: 1,
			current_tick: tick,
			did_start_new_frame: false,
		});

		#[block]
		{
			assert!(
				<Pallet<T> as PriceProvider<T::Balance>>::get_average_ethereum_prices_in_microgons(
					10
				)
				.is_some()
			);
		}

		Ok(())
	}

	#[benchmark]
	fn provider_get_argon_cpi() {
		let mut index = benchmark_price_index(10);
		index.argon_usd_target_price = FixedU128::from_rational(101u128, 100u128);
		Current::<T>::put(index);
		let cpi;

		#[block]
		{
			cpi = <Pallet<T> as PriceProvider<T::Balance>>::get_argon_cpi();
		}
		assert!(cpi.is_some_and(|value| value.is_positive()));
	}

	#[benchmark]
	fn provider_get_redemption_prices() {
		let mut index = benchmark_price_index(10);
		index.argon_usd_target_price = FixedU128::from_u32(1_000);
		Current::<T>::put(index);
		#[block]
		{
			assert!(<Pallet<T> as PriceProvider<T::Balance>>::get_btc_price_in_target_microgons(
				SATOSHIS_PER_BITCOIN,
			)
			.is_some());
			assert!(<Pallet<T> as PriceProvider<T::Balance>>::get_redemption_r_value().is_some());
		}
	}

	#[benchmark]
	fn provider_get_liquidity_change_needed() -> Result<(), BenchmarkError> {
		let mut index = benchmark_price_index(10);
		index.argon_usd_target_price = FixedU128::from_rational(101u128, 100u128);
		Current::<T>::put(index);

		#[block]
		{
			assert!(
				<Pallet<T> as PriceProvider<T::Balance>>::get_liquidity_change_needed().is_some()
			);
		}

		Ok(())
	}

	impl_benchmark_test_suite!(
		Pallet,
		{
			use argon_primitives::{StabilizerPoolPriceSource, UniswapPoolIdentity};
			let mut externalities = crate::mock::new_test_ext(Some(1));
			externalities.execute_with(|| {
				crate::mock::ApprovedStabilizerPool::set(Some(StabilizerPoolPriceSource {
					revision: 1,
					pool: UniswapPoolIdentity {
						chain_id: 1,
						pool_manager: H160::repeat_byte(1),
						pool_id: H256::repeat_byte(2),
					},
					argon_is_token0: true,
				}));
			});
			externalities
		},
		crate::mock::Test
	);
}

fn benchmark_price_index(tick: Tick) -> PriceIndex {
	PriceIndex {
		tick,
		btc_usd_price: FixedU128::from_rational(6_200_000u128, 100u128),
		argon_usd_price: FixedU128::from_u32(1),
		argon_usd_target_price: FixedU128::from_u32(1),
		argonot_usd_price: FixedU128::from_u32(2),
		argon_time_weighted_average_liquidity: 100_000_000,
		usdc_usd_price: None,
		stabilizer_pool_sqrt_price_x96: Some(U256::one() << 96),
	}
}

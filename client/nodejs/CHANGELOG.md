# Changelog

## [v1.8.5](https://github.com/argonprotocol/mainchain/compare/v1.8.4...83da2d78c972d591a8e1143731422be3b9f6a101) (2026-12-29)

### Features

* allow Liquid actions during pending paydowns
([5d37395](https://github.com/argonprotocol/mainchain/commit/5d373954b6ec424322f01e2b5027d9cfd431ad1c))

## [v1.8.4](https://github.com/argonprotocol/mainchain/compare/v1.8.3...v1.8.4) (2026-12-21)

### Fixes

* Updated runtime metadata for spec 166, which includes the Liquid relock fix.
  ([#746](https://github.com/argonprotocol/mainchain/pull/746))

## [v1.8.3](https://github.com/argonprotocol/mainchain/compare/v1.8.2...v1.8.3) (2026-12-21)

### Features

* **runtime:** simplify commitments and operator signup
([33c2c29](https://github.com/argonprotocol/mainchain/commit/33c2c293b897330ac13dfd1b6302a3624944b68f))

### Fixes

* **commitments:** reduce signup transaction fees (#742)
([d57026f](https://github.com/argonprotocol/mainchain/commit/d57026fdb218c65457c16ca4e4ef3eb9a89f41ac)),
closes [#742](https://github.com/argonprotocol/mainchain/issues/742)

## [v1.8.2](https://github.com/argonprotocol/mainchain/compare/v1.8.1...v1.8.2) (2026-12-16)

## [v1.8.1](https://github.com/argonprotocol/mainchain/compare/v1.8.0...v1.8.1) (2026-12-10)

## [v1.8.0](https://github.com/argonprotocol/mainchain/compare/v1.7.0...830a25e90154d10aa3d2c14844014aa7f021f30b) (2026-12-09)

### Features

* **account-commitments:** retain capital with rolling commitments
([df32420](https://github.com/argonprotocol/mainchain/commit/df324200cab2939698c380a7b81b60c0c92b3017))
* **account-security:** support composite exit signers
([b11f06e](https://github.com/argonprotocol/mainchain/commit/b11f06e586647c62a88df86799dff2fb45ea22c9))

### Fixes

* **commitments:** gate activation and split mining recovery
([7c0e5cb](https://github.com/argonprotocol/mainchain/commit/7c0e5cb57bb6d9c52da48e20eb3e605a5d02494a))
* **runtime:** use spec 163 for the next upgrade
([82ffd0c](https://github.com/argonprotocol/mainchain/commit/82ffd0c9b0200aa225cb6d7c33229df4a176f246))
* **client:** handle optional block options in proof tests
([9dcab8f](https://github.com/argonprotocol/mainchain/commit/9dcab8f0c478cc9009875df55411711c9b8d2cee))
* **mining:** defer reward collection until frame close
([a4cff11](https://github.com/argonprotocol/mainchain/commit/a4cff113f422579d1667cf398e16a56783189b98))

## [v1.7.0](https://github.com/argonprotocol/mainchain/compare/v1.6.0...v1.7.0) (2026-11-30)

### Features

* **stabilizer-pools:** finalize account reward collection
([899638a](https://github.com/argonprotocol/mainchain/commit/899638a5d7d8ffcacb079fb073e1add727e12262))
* **treasury:** taper rewards and fund reserve budgets
([40d117a](https://github.com/argonprotocol/mainchain/commit/40d117a7cef602f6f48e98b91a700f2c33fa01de))

### Fixes

* **client:** refresh receipt coordinates after event block reorgs
([3add5e8](https://github.com/argonprotocol/mainchain/commit/3add5e8975e19bf8c211de93f750cd31655f36f8))
* **client:** refresh gateway proofs without historical logs (#700)
([0331b72](https://github.com/argonprotocol/mainchain/commit/0331b7288ef28ed316ba48e807d87b409c399288)),
closes [#700](https://github.com/argonprotocol/mainchain/issues/700)
* **ethereum:** preserve RLP bytes in beacon proofs (#702)
([77f477a](https://github.com/argonprotocol/mainchain/commit/77f477a7dab575417e024ffeb686b7adc944eac7)),
closes [#702](https://github.com/argonprotocol/mainchain/issues/702)

## [v1.6.0](https://github.com/argonprotocol/mainchain/compare/v1.5.2...v1.6.0) (2026-11-14)

### Features

* **stabilizer:** remove inflation uplift from pool sales
([1ea24f0](https://github.com/argonprotocol/mainchain/commit/1ea24f04ec195684d402ea093b8e41d39457cf77))
* **mining:** clear opening bids and maximum disclosures in their inclusion
block
([1678975](https://github.com/argonprotocol/mainchain/commit/167897525ce5f127c92586f91a273f71e94bfd57))
* **account-security:** protect exits with independent signers
([5533e70](https://github.com/argonprotocol/mainchain/commit/5533e70042dfefbfdc511d5a3f650fcb83ad71de))
* **mining:** allow single-call max bid updates with the current bid as the
minimum (#692)
([4f5b015](https://github.com/argonprotocol/mainchain/commit/4f5b015ccb0f763b21f870b1a396f86f0f43cb1f)),
closes [#692](https://github.com/argonprotocol/mainchain/issues/692)
* repay liquids through stabilizer buys
([0d3501f](https://github.com/argonprotocol/mainchain/commit/0d3501fcdd9a4309a4ec5390321d8dd402249a68))
* support local Uniswap fixtures and file oracle prices (#680)
([b031c54](https://github.com/argonprotocol/mainchain/commit/b031c548e4c86191150ccef8fc54054e6fffc319)),
closes [#680](https://github.com/argonprotocol/mainchain/issues/680)
* **stabilizer:** add frame valuation and secure gateway syncing
([26a3645](https://github.com/argonprotocol/mainchain/commit/26a364598997981fbc986a8b68f5dec9724ac36e))
* **stabilization:** add Uniswap v4 position checkpoints
([9601a93](https://github.com/argonprotocol/mainchain/commit/9601a93c262aa5a7bd8c2596b4fad4f59dd85cfb))
* **ethereum:** support Gloas light-client updates
([7015cef](https://github.com/argonprotocol/mainchain/commit/7015cef9028a31690b98ba276bbea7d650cf0fe5))
* **stabilizer:** reward liquidity purchases through auctions
([0183885](https://github.com/argonprotocol/mainchain/commit/0183885e9146f892135f8abf27515f770760c91f))
* **ethereum:** add Uniswap purchase syncing
([904e8f1](https://github.com/argonprotocol/mainchain/commit/904e8f180f3f8918fb287c243e181fcc3fa2f21a))
* add purchase reward auction flows
([c9e832a](https://github.com/argonprotocol/mainchain/commit/c9e832a30b068d5d35051b19193ffd1d462aaf05))
* Preserve legacy bid rules and test auction lifecycles and treasury payouts
([a4f2287](https://github.com/argonprotocol/mainchain/commit/a4f22879354e601a0033dda2193c6ee93d57995c))

### Fixes

* **client:** handle empty bytes in EVM purchase hash test (#691)
([c911d61](https://github.com/argonprotocol/mainchain/commit/c911d613cca38642d0fa034b37dcbb1c88ba0dfd)),
closes [#691](https://github.com/argonprotocol/mainchain/issues/691)
* **operational-accounts:** bind proofs to complete registrations (#688)
([2effa30](https://github.com/argonprotocol/mainchain/commit/2effa30c99f14631be8a84f1e648a2325593b843)),
closes [#688](https://github.com/argonprotocol/mainchain/issues/688)
* **stabilizer:** authorize liquid repayment senders
([8190a3a](https://github.com/argonprotocol/mainchain/commit/8190a3a3065095521b51435a8d3d42cf16c92cc4))
* **ethereum:** allow authenticated beacon catch-up (#687)
([247195a](https://github.com/argonprotocol/mainchain/commit/247195a55ee8a90f2d0e4ffb2cd79a80b7555e60)),
closes [#687](https://github.com/argonprotocol/mainchain/issues/687)
* **sdk:** report unbridgeable beacon sync gaps (#684)
([c44b750](https://github.com/argonprotocol/mainchain/commit/c44b75066fa6d64f6af0468449f6148cce4d672f)),
closes [#684](https://github.com/argonprotocol/mainchain/issues/684)
* **stabilizer:** enforce reward auction inclusion cutoff
([b3ac85c](https://github.com/argonprotocol/mainchain/commit/b3ac85c4924fe8b29854fd85363cd98b695d55bb))
* **npm:** restore publishing and exclude test fixtures
([546f682](https://github.com/argonprotocol/mainchain/commit/546f6824724b627799162e80f0c86408336fc1cc))
* **runtime:** restore spec version 161 and regenerate metadata
([a3d2e45](https://github.com/argonprotocol/mainchain/commit/a3d2e458a5c091b67bba6e8ec04c7ecb168c799f))
* **stabilizer:** align pool naming and CI integration
([80be216](https://github.com/argonprotocol/mainchain/commit/80be21601219e9fa8ec08ee10cd706674ed96e10))
* **treasury:** align vault reward allocations
([83203ee](https://github.com/argonprotocol/mainchain/commit/83203ee59a7bf30160be570591fcd7e84812ad7c))
* **sdk:** leave bid compatibility to applications
([406455e](https://github.com/argonprotocol/mainchain/commit/406455e3e3429191cb523ca477fa04411834eaa2))
* **sdk:** keep general clients native
([92a628a](https://github.com/argonprotocol/mainchain/commit/92a628a7031475576b6eb9c17cc388291154c453))
* dropped runtime spec from 163 to 161
([9affb25](https://github.com/argonprotocol/mainchain/commit/9affb2519985a16485d20df76d9740142da8cf25))
* **mining:** bind reveals to frames, use a five-block window, correct bid
statistics, refresh bindings and weights
([8f9eacc](https://github.com/argonprotocol/mainchain/commit/8f9eacc9a82bf09e02f549627a2c4e773bbad6a9))
* **bitcoin:** finalize guarantee accounting and expiry
([4e335dd](https://github.com/argonprotocol/mainchain/commit/4e335dd50fb1ba82e36b62c361ff28d0515f08a1))
* **bitcoin:** preserve independent liquid guarantees
([dbfe101](https://github.com/argonprotocol/mainchain/commit/dbfe10183e14f6bad367deb740b8062b087efa34))
* **treasury:** backfill only flexible bond holder earnings
([bc95c53](https://github.com/argonprotocol/mainchain/commit/bc95c532a259ecec96decda1886f206c1cfd5635))

### [v1.5.2](https://github.com/argonprotocol/mainchain/compare/v1.5.1...v1.5.2) (2026-10-15)

#### Features

* **treasury:** make upstream reward participation configurable
([832ea90](https://github.com/argonprotocol/mainchain/commit/832ea90c326c514d2148cec39bdcbc1f58ab454f))

#### Fixes

* **treasury:** start upstream participation factor at five percent
([4e76bb3](https://github.com/argonprotocol/mainchain/commit/4e76bb3a07ed6229ffffad51c8506601705482d0))

### [v1.5.1](https://github.com/argonprotocol/mainchain/compare/v1.5.0...v1.5.1) (2026-10-15)

#### Features

* **treasury:** make argonot backing optional for vault rewards
([d900075](https://github.com/argonprotocol/mainchain/commit/d90007571cb2aee8f05fbfdc49fccfb30c4a3142))

## [v1.5.0](https://github.com/argonprotocol/mainchain/compare/v1.4.13...v1.5.0) (2026-10-14)

### Features

* **treasury:** expose minimum vault earnings percent
([f7ce35a](https://github.com/argonprotocol/mainchain/commit/f7ce35a8b961bf216cd58438827b5ebb817ff06d))
* **treasury:** factor upstream participation into vault earnings
([2dfea9b](https://github.com/argonprotocol/mainchain/commit/2dfea9b86f156866cd0b16e1ed3f38f93628108c))
* revise treasury rewards and securitization withdrawals
([1fa27a1](https://github.com/argonprotocol/mainchain/commit/1fa27a1e9a3e04804f04cebd3bda84be4566bdf1))

### Fixes

* **mining:** align seat forecasts with completed auctions
([b9641a5](https://github.com/argonprotocol/mainchain/commit/b9641a54f5d8916818db14f5444e63d04310fe7f))
* **vaults:** raise certification minimum to 2,500 ARGON
([b2d17a4](https://github.com/argonprotocol/mainchain/commit/b2d17a42485c4dede46cda72dfb97c57c5f1362b))
* **client:** reuse supplied RPC providers
([3177094](https://github.com/argonprotocol/mainchain/commit/317709454315857e8dc5f826e76653c1a18fed01))
* upgrade Mainchain client to Polkadot.js 17.0.1
([886e2b8](https://github.com/argonprotocol/mainchain/commit/886e2b8f26329fe6263a35dabf9114cf402f0cf2))

### [v1.4.13](https://github.com/argonprotocol/mainchain/compare/v1.4.12...v1.4.13) (2026-09-23)

#### Features

* **bitcoin:** support exact partial lock releases
([7ed6bbf](https://github.com/argonprotocol/mainchain/commit/7ed6bbf70100e0b85eb9065ee3a78fbca9bbbbc1))
* **bitcoin:** support multi-utxo locks
([c217e1f](https://github.com/argonprotocol/mainchain/commit/c217e1f14106c27c5859e64b4763397a86d825fe))
* add bitcoin fissions
([3b19218](https://github.com/argonprotocol/mainchain/commit/3b19218f71fb1a85d41ca09f8899f049fbf4b3f6))

#### Fixes

* **bitcoin:** align lock settlement with fission liabilities
([d8e0053](https://github.com/argonprotocol/mainchain/commit/d8e0053810485f145824213c55d77707241a31f2))
* **bitcoin:** tighten partial release validation (#621)
([27d1332](https://github.com/argonprotocol/mainchain/commit/27d1332613422f8f3762ddd85280d2eb22fdfc36)),
closes [#621](https://github.com/argonprotocol/mainchain/issues/621)
* **bitcoin:** expose fission lifecycle event context
([0cb6072](https://github.com/argonprotocol/mainchain/commit/0cb60726888d51495d1a4d8c87bca1643033baad))
* historical securitization ratio can be undefined
([ab3b4cf](https://github.com/argonprotocol/mainchain/commit/ab3b4cf787d93a07a7c47e88d92f7232435df8cc))

### [v1.4.12](https://github.com/argonprotocol/mainchain/compare/v1.4.11...v1.4.12) (2026-08-17)

#### Features

* reserve unused vault and bond capacity
([9882b55](https://github.com/argonprotocol/mainchain/commit/9882b5550459e0c1b6fee2c7fa264e69a97cab00))
* **treasury:** sign bond bonuses per purchase
([788c939](https://github.com/argonprotocol/mainchain/commit/788c939bb9d581924a515f5ba8380027560f7aee))
* **bitcoin:** authorize lock fee discounts with coupons
([3891d56](https://github.com/argonprotocol/mainchain/commit/3891d56181b747e4caa9d04b99f7b2c864a5a7b7))
* **operational-accounts:** make upgrade codes exclusive
([cbae401](https://github.com/argonprotocol/mainchain/commit/cbae4011fe35d15bfc0763563b9f944682f95a57))
* move vault names to operational account profiles
([21efd27](https://github.com/argonprotocol/mainchain/commit/21efd27400a28cd374c459884cecff87c01d1875))

#### Fixes

* **nodejs:** validate coupon target rate
([7be5f79](https://github.com/argonprotocol/mainchain/commit/7be5f794a8dbafd60f9eab8f191391e8dbb9ec0c))
* **bitcoin-locks:** remove duplicate fee coupon terms
([ff13b83](https://github.com/argonprotocol/mainchain/commit/ff13b836849599dee2950bb52ecff6805f63b4c3))
* **bitcoin-locks:** bind fee coupons to lock terms
([d4f360f](https://github.com/argonprotocol/mainchain/commit/d4f360f2fb2bfed5b3d112df84e5c12687169ecb))
* **treasury:** allow multiple bonus coupons
([651d592](https://github.com/argonprotocol/mainchain/commit/651d5921636dc06b60ab3ec5adb2d07b06e807b0))
* **bitcoin:** extend expired lock orphan detection
([e8a1ce5](https://github.com/argonprotocol/mainchain/commit/e8a1ce53f2f550e202fbd5de8c91073b960d5b92))
* **nodejs:** run package validation on Windows
([6de7afe](https://github.com/argonprotocol/mainchain/commit/6de7afe03672c7a192b779e5dcf6151d9266dfe6))
* **nodejs:** correct published client declarations
([1d47389](https://github.com/argonprotocol/mainchain/commit/1d473892a2efa33fc0bf4b6c66463d01bc4c745a))

### [v1.4.11](https://github.com/argonprotocol/mainchain/compare/v1.4.10...v1.4.11) (2026-07-31)

#### Features

* **price-index:** add ethereum repayment pricing
([b6f1709](https://github.com/argonprotocol/mainchain/commit/b6f1709ea4e2f7d502320a45843ded72ae6fa013))
* **vaults:** add backfill capacity
([f3d3f20](https://github.com/argonprotocol/mainchain/commit/f3d3f20625b54104a7c07c105c6cb2f65197a488))
* **bootstrap:** add chain-backed recovery lookup
([46a37b1](https://github.com/argonprotocol/mainchain/commit/46a37b1a3e72c391813dd00f636132981603e324))
* **crosschain:** schedule global issuance council rotations
([f3cb236](https://github.com/argonprotocol/mainchain/commit/f3cb236a6d70ad4538b87ad840efa646395942a3))

#### Fixes

* **client:** preserve Beacon API base paths
([fda12c9](https://github.com/argonprotocol/mainchain/commit/fda12c91c0d1af43b25438b6852dde9fccd9628d))
* **nodejs:** handle retracted transaction results
([3ccc4a1](https://github.com/argonprotocol/mainchain/commit/3ccc4a1c9a49d9cec90534b00c2de78908a021b7))

### [v1.4.10](https://github.com/argonprotocol/mainchain/compare/v1.4.9...v1.4.10) (2026-07-13)

#### Features

* **operational-accounts:** gate registration on minimums and upstream
approval
([8772e0d](https://github.com/argonprotocol/mainchain/commit/8772e0d45a87d43f034c617778de7083b211eceb))
* **operational-accounts:** add certification tiers
([6089908](https://github.com/argonprotocol/mainchain/commit/60899086e04b696eb9e283d195d7ae7cb594a539))
* **mint:** batch bitcoin mint payouts across frame windows
([ec80915](https://github.com/argonprotocol/mainchain/commit/ec80915a676e63c9863a8dcb70ed05f74313a433))
* **treasury:** add argonot treasury bonds
([6c9df1c](https://github.com/argonprotocol/mainchain/commit/6c9df1cf93545d33b81e43407526c50530505f85))

#### Fixes

* **fee-control:** report fee delegation accounts correctly
([052c599](https://github.com/argonprotocol/mainchain/commit/052c599f49d8c3ed08a6ff1f6fd9195886f07f54))
* **operational-accounts:** lower registration bond minimum to 200
([962fc68](https://github.com/argonprotocol/mainchain/commit/962fc68c5cf416d033fbd1a6d7fb5be62f22d631))
* align generated client metadata for operational progress
([da1bef5](https://github.com/argonprotocol/mainchain/commit/da1bef5c5568fa5339c3ec1a2e2ce5b6cdfaef6a))
* allow force_set_progress to mark operational accounts upgraded
([9f1c7e5](https://github.com/argonprotocol/mainchain/commit/9f1c7e5f5b1f1c0bd579ee5ecd160da116ca6d3b))
* **nodejs:** don’t blow up if a block number can’t be looked up
([e93a60f](https://github.com/argonprotocol/mainchain/commit/e93a60f958e92fe73871b5e36e3570e4ba3c5328))
* **treasury:** tighten payout accounting guards
([c9ce32a](https://github.com/argonprotocol/mainchain/commit/c9ce32a62cc7776f9e60d377ac2dc01a61d60a74))

### [v1.4.9](https://github.com/argonprotocol/mainchain/compare/v1.4.8...v1.4.9) (2026-06-28)

#### Features

* **block-rewards:** add voter rewards toggle and disable voter rewards by
default
([fffe0a0](https://github.com/argonprotocol/mainchain/commit/fffe0a0be20833a4b868459aea5f20deab04706c))

### [v1.4.8](https://github.com/argonprotocol/mainchain/compare/v1.4.7...v1.4.8) (2026-06-25)

#### Features

* **treasury:** add bonus to bonds
([b4140f4](https://github.com/argonprotocol/mainchain/commit/b4140f430a9d86dac9e0a6708896df31219919b6))
* add pricing tweaks
([3416464](https://github.com/argonprotocol/mainchain/commit/3416464db5edfe5c2649ddd43017996094473038))

#### Fixes

* **mining-slot:** base seat collateral on recent winning bids
([191d6e1](https://github.com/argonprotocol/mainchain/commit/191d6e132d18014264671698c17ce8a821e27125))
* **nodejs:** recover missing beacon sync committee from finality update
([4505add](https://github.com/argonprotocol/mainchain/commit/4505add957227ea00887b342d660e502efa73091))
* add tx errors
([c21a790](https://github.com/argonprotocol/mainchain/commit/c21a7903e69d0fd19e3a294e72832fdeb6750b02))

### [v1.4.7](https://github.com/argonprotocol/mainchain/compare/v1.4.6...v1.4.7) (2026-06-07)

#### Features

* **ethereum:** prepare gateway activity commitments for storage proofs
([b5961e9](https://github.com/argonprotocol/mainchain/commit/b5961e979a2395d75169bee8c783a0c6dcd6e218))

#### Fixes

* **ethereum:** add gateway execution anchor backfills
([1c2da44](https://github.com/argonprotocol/mainchain/commit/1c2da448cdccdf66ae8f10450428ce7cd78a5980))

### [v1.4.6](https://github.com/argonprotocol/mainchain/compare/v1.4.5...v1.4.6) (2026-06-05)

#### Fixes

* **ethereum:** proofs invalid when using full block logs
([163a11b](https://github.com/argonprotocol/mainchain/commit/163a11bd70e4a0a4bf77469a316a9ac120dff1c4))

### [v1.4.5](https://github.com/argonprotocol/mainchain/compare/v1.4.4...v1.4.5) (2026-05-29)

#### Fixes

* migrations not running for new pallets
([ff6a916](https://github.com/argonprotocol/mainchain/commit/ff6a916ea75011b5eca1e5c2276c05c55c077bb8))

### [v1.4.4](https://github.com/argonprotocol/mainchain/compare/v1.4.3...v1.4.4) (2026-05-29)

#### Features

* add ethereum deployment workflow and checklist
([7cd9f5e](https://github.com/argonprotocol/mainchain/commit/7cd9f5e683f6f41d93f3f03d267c272607ed1b1c))
* **crosschain:** nodejs client integration
([36a1bb1](https://github.com/argonprotocol/mainchain/commit/36a1bb1185d29903804d90c36653b18074ad8cc6))
* finish ethereum proof nodejs support
([4018d32](https://github.com/argonprotocol/mainchain/commit/4018d32137fa531d76ceafdb9cb8269260cf2647))
* add gateway-backed crosschain transfers
([665f2d2](https://github.com/argonprotocol/mainchain/commit/665f2d2f1a22a34d85b942e33896b5c24e83b257))
* **crosschain:** add Ethereum gateway activity proof flow for Argon transfers
([5328ddb](https://github.com/argonprotocol/mainchain/commit/5328ddb92ffcb4310af13e2917c95adf96835bf6))
* **ethereum:** define MintingGatewayV2 queue and proof flow
([50066bb](https://github.com/argonprotocol/mainchain/commit/50066bbc8d57da3613d31b33689bebd62f809c5a))
* Add client helpers for redemption and vault bond capacity
([6de0a80](https://github.com/argonprotocol/mainchain/commit/6de0a801ebaf1a09fe594f56b297be9c4c4f90c4))
* finished updating to locked target price
([8603b05](https://github.com/argonprotocol/mainchain/commit/8603b05a8371c5df676a40ebb00dcc297133e0b8))
* refactored bitcoin_lock so that mints and burns are always the same
([0f7d7ff](https://github.com/argonprotocol/mainchain/commit/0f7d7ff0f009302ee96b6fb3b7009dcd8ef1c044))
* ability to run a minimal ethereum beacon
([ca24824](https://github.com/argonprotocol/mainchain/commit/ca24824db8362402cd5736ef391d91035058dab9))
* **crosschain:** support relayed argon prove-transfer claims
([b902173](https://github.com/argonprotocol/mainchain/commit/b902173da309a09849f21cfdb06e4c409e087866))
* **crosschain:** support relayed argon prove-transfer claims
([bf6109a](https://github.com/argonprotocol/mainchain/commit/bf6109a2a24a4b3b91e6dd3ce3bd0269f38cad83))
* expose underlying ethereum contracts
([86e0dc6](https://github.com/argonprotocol/mainchain/commit/86e0dc63c9dda6af00aaa8f69dd89bf8e5d8bafe))
* ethereum burn proofs
([3178c09](https://github.com/argonprotocol/mainchain/commit/3178c0919423e6c334326038d898fb4b3b4aae42))
* ethereum light client + tx verification
([917cc19](https://github.com/argonprotocol/mainchain/commit/917cc19b8e675e5c42f6316f0161c5bd4f6565a1))
* rename chain_transfer pallet to localchain_transfer
([c05665c](https://github.com/argonprotocol/mainchain/commit/c05665c815e49f0c01507b458c457698288cd8ff))
* **nodejs:** allow a signing fn for signers
([2a1a40d](https://github.com/argonprotocol/mainchain/commit/2a1a40dc71a7e82f82ed04bd2bd26db5353af708))
* let operational accounts claim pending rewards
([78146d8](https://github.com/argonprotocol/mainchain/commit/78146d8d0693d6cbc9af3f5ef1c51064e23d7185))
* **treasury:** move treasury pools to bond lots
([1f94fb5](https://github.com/argonprotocol/mainchain/commit/1f94fb5fcc45004d6086f74d147630db9b53c5f1))
* add optional vault names and benchmark weights
([3c049cd](https://github.com/argonprotocol/mainchain/commit/3c049cdad93dece2c9536e8e3290ecac480dcc13))
* simplify bitcoin lock initialization and refresh metadata
([571d763](https://github.com/argonprotocol/mainchain/commit/571d76359642e85935f95a48d0fc4703ce19141f))
* **treasury:** simplify the bonds so that all funds are applied
([ba95f81](https://github.com/argonprotocol/mainchain/commit/ba95f8107199dbffd8966b21cf72b0f1e263d1ff))

#### Fixes

* harden bitcoin release e2e
([40be42a](https://github.com/argonprotocol/mainchain/commit/40be42a267f84fedb8a33a900acab0f7265d30ca))
* **crosschain:** handle forced council clear-outs
([fa30416](https://github.com/argonprotocol/mainchain/commit/fa304169ce3b72cd69a2841b35159460aa8975aa))
* embed ethereum execution proofs in verifier updates
([4a64899](https://github.com/argonprotocol/mainchain/commit/4a64899fd0ee34dc67d4d357bd60193ed5e26fc3))
* **nodejs:** keep test aliases out of package builds
([78b528c](https://github.com/argonprotocol/mainchain/commit/78b528cc354627b8cc9cbc742fa1d4e34d632a3f))
* clarify gateway proof planning and finalized header naming
([16a6d91](https://github.com/argonprotocol/mainchain/commit/16a6d91e1a68793ea74b0fee8a704f7a00389fd6))
* implemented a number of copilot suggestions
([5dfdd60](https://github.com/argonprotocol/mainchain/commit/5dfdd60bfe39cfd7b20aa2d5cca755e43b224a93))
* **ethereum:** sync next committees
([afd10c3](https://github.com/argonprotocol/mainchain/commit/afd10c339cdee3f5a34625994006ae2d10e97983))
* fixed some disrepencies between rust and ts code for calculating unlock
amount
([4564ef0](https://github.com/argonprotocol/mainchain/commit/4564ef0a5b68bcf1d12a9ed49b365b16ad216fa3))
* calculateRedemptionAmount now uses same formula in rust and ts
([5f207ff](https://github.com/argonprotocol/mainchain/commit/5f207ff6f6270798de8526d4ffe6f03888767691))
* a number of fixes to get tests working
([7c88f61](https://github.com/argonprotocol/mainchain/commit/7c88f611651678a8ae990c7040283d6bfb54b86a))
* **ethereum:** allow solo next committee sync
([4408f4f](https://github.com/argonprotocol/mainchain/commit/4408f4ffa98473cd9830a0d211149d1975ec9374))
* **ethereum:** beacon sync not updating in all scenarios
([76caee6](https://github.com/argonprotocol/mainchain/commit/76caee69f5c5b0847d410bed12183ddcd007d759))
* **ethereum:** remove redundant beacon proof
([5f01682](https://github.com/argonprotocol/mainchain/commit/5f01682df6ad2653c1c282d2a66f342f7d59e857))
* **nodejs:** refresh client build inputs
([89512be](https://github.com/argonprotocol/mainchain/commit/89512be44efca2f7fad9cf7d6ed5d1e847250006))
* harden sync replay and catchup
([8e77c08](https://github.com/argonprotocol/mainchain/commit/8e77c08f4ab22a490c9b9be50d4515f1ff205c92))
* **ci:** remove redundant nodejs pretest hooks
([7dfbc77](https://github.com/argonprotocol/mainchain/commit/7dfbc77f83461f4065d0a7b09e631faecf7205fb))
* **ci:** address vault and benchmark feedback
([8992848](https://github.com/argonprotocol/mainchain/commit/8992848cedbcc91edf8783663bbb1203c6da6b68))
* **bitcoin_locks:** guard initialize_for collisions and stale fee loss
([ce8b47e](https://github.com/argonprotocol/mainchain/commit/ce8b47ec050f6a2feef92787ee33a69c4827d602))

### [v1.4.3](https://github.com/argonprotocol/mainchain/compare/v1.4.2...v1.4.3) (2026-03-27)

#### Features

* **bitcoin_locks:** add per-vault UTXO index and remove completed migrations
([5078a46](https://github.com/argonprotocol/mainchain/commit/5078a46aecd9dd495a141f7284fd978d61394a7b))

#### Fixes

* missing migration for vault funders
([c4197f4](https://github.com/argonprotocol/mainchain/commit/c4197f4c159e6aa281824064733a62f0eb22bfc2))

### [v1.4.2](https://github.com/argonprotocol/mainchain/compare/v1.4.1...v1.4.2) (2026-03-24)

#### Fixes

* **bitcoin-locks:** treat spent release requests as completed releases
([ded1e25](https://github.com/argonprotocol/mainchain/commit/ded1e259dbccc4603e15151231dba2067279216a))

### [v1.4.1](https://github.com/argonprotocol/mainchain/compare/v1.4.0...v1.4.1) (2026-03-20)

#### Features

* **bitcoin:** add candidate return flow
([2242f27](https://github.com/argonprotocol/mainchain/commit/2242f27feeedb293676d131ac41b218424cae693))
* **operational-accounts:** simplify paid registration bootstrap
([03044c9](https://github.com/argonprotocol/mainchain/commit/03044c9985c277ccc170b825c99a259f8d085fe7))
* improve operational account recovery
([fb7b3b5](https://github.com/argonprotocol/mainchain/commit/fb7b3b5ccfddf1f96fb22c0d7be993488e7b150b))
* **vaults:** track locked and securitized satoshis
([7822163](https://github.com/argonprotocol/mainchain/commit/7822163831cf9ebf5cbfaf3ed01a5428d92ff767))
* **operational-accounts:** add root progress override patch
([2835686](https://github.com/argonprotocol/mainchain/commit/2835686bda0328f99c83fb11d9b0dff39e9cae10))
* **vaults:** track securitized satoshis phase 1
([1135732](https://github.com/argonprotocol/mainchain/commit/11357326893bee45c1cf9e62511dda9062fe90db))

#### Fixes

* **bitcoin:** avoid overweighting pending funding expiration cleanup
([3a19c75](https://github.com/argonprotocol/mainchain/commit/3a19c75b110a5616f049606f190755a1e3e88c13))

## [v1.4.0](https://github.com/argonprotocol/mainchain/compare/v1.3.27...v1.4.0) (2026-02-17)

### Features

* **consensus:** harden fork choice + block seal
([8c1e835](https://github.com/argonprotocol/mainchain/commit/8c1e8358ea2370894044e22bb01a6946fca72db5))
* **consensus:** harden fork choice + block seal
([87ffcf0](https://github.com/argonprotocol/mainchain/commit/87ffcf04390a4dc6027ba0b1e796bb5d6a805b7a))
* operational accounts + rewards
([e65a5a9](https://github.com/argonprotocol/mainchain/commit/e65a5a9fb4f794c738078a17dfeaf622313cdce1))
* **bitcoin_locks:** orphaned utxo as funding
([5f50aec](https://github.com/argonprotocol/mainchain/commit/5f50aecadd65824ca14dff644ef895c4efcdf790))
* ability to set treasury allocation
([f3b0985](https://github.com/argonprotocol/mainchain/commit/f3b098534e7365e593978243bc575befe0a2d7e9))
* vault ability to set a securitization target
([e4eb617](https://github.com/argonprotocol/mainchain/commit/e4eb617e35c1f3648be9daf4eb108d7302bcce8e))

### Fixes

* **weights:** align mining-slot/vault benchmarks
([bd7b405](https://github.com/argonprotocol/mainchain/commit/bd7b405224067c968097ce6c542b3fb5342ed01d))
* duplicate metadata field
([163d2ce](https://github.com/argonprotocol/mainchain/commit/163d2cee25f0e3432025c24332dd6893f1edadd6))
* **nodejs/client:** bitcoin txid reversed
([53a5f71](https://github.com/argonprotocol/mainchain/commit/53a5f71c6bbe04c908ca4a4cea2dce403dcb2ce4))

### [v1.3.27](https://github.com/argonprotocol/mainchain/compare/v1.3.26...v1.3.27) (2026-01-29)

### [v1.3.26](https://github.com/argonprotocol/mainchain/compare/v1.3.25...v1.3.26) (2026-01-25)

#### Features

* add a default max fee to mining proxy
([559dcb1](https://github.com/argonprotocol/mainchain/commit/559dcb1599336e999e4ca444a54c855fdcaf686a))
* add ability to sponsor a transaction
([92d3161](https://github.com/argonprotocol/mainchain/commit/92d3161ab444b9c9d55a38c27242a49ef495cef3))
* **bitcoin:** allow mismatched satoshis
([26a896c](https://github.com/argonprotocol/mainchain/commit/26a896c67260d25b907e84c4d5d8030f59caa59b))
* **bitcoin:** allow mismatched satoshis
([7d62775](https://github.com/argonprotocol/mainchain/commit/7d6277514f8cfe47232acae9d2e12800f55dd92b))

### [v1.3.25](https://github.com/argonprotocol/mainchain/compare/v1.3.24...v1.3.25) (2026-01-13)

#### Fixes

* oracle should handle - as price from BLS
([54ee4bf](https://github.com/argonprotocol/mainchain/commit/54ee4bfe47a7d7f02aa77a5a44d53fb61302276f))

### [v1.3.24](https://github.com/argonprotocol/mainchain/compare/v1.3.23...v1.3.24) (2025-12-10)

#### Fixes

* migrate argons per block to min
([2931068](https://github.com/argonprotocol/mainchain/commit/29310689f681062caa25a8413a44254f5b0a5043))

### [v1.3.23](https://github.com/argonprotocol/mainchain/compare/v1.3.22...v1.3.23) (2025-12-08)

#### Features

* update mining block growth trend
([ac0be7b](https://github.com/argonprotocol/mainchain/commit/ac0be7ba23032d0367ab39664030ae3f89558678))

### [v1.3.22](https://github.com/argonprotocol/mainchain/compare/v1.3.21...v1.3.22) (2025-12-03)

#### Features

* add frame id to digest log
([50228b3](https://github.com/argonprotocol/mainchain/commit/50228b331236bcc9a45dbb695e9abfbb67ad1015))
* Mining Frame transition to reward ticks
([e67bb6d](https://github.com/argonprotocol/mainchain/commit/e67bb6d6cdf56b154f86ea20ce5c9c7f64ec3610))

### [v1.3.21](https://github.com/argonprotocol/mainchain/compare/v1.3.20...v1.3.21) (2025-11-20)

#### Features

* **client/nodejs:** preregister metadata
([c57a919](https://github.com/argonprotocol/mainchain/commit/c57a9198af68557811dbe417aa89aa6ed80bafb3))

#### Fixes

* copilot fixes
([025ad0a](https://github.com/argonprotocol/mainchain/commit/025ad0a17af9292cc93ea9b035c2de00bc6952f3))
* **mining_slot:** schedule cohort size changes
([1c2458e](https://github.com/argonprotocol/mainchain/commit/1c2458e26986d773e2f88b54699249444588c077))

### [v1.3.20](https://github.com/argonprotocol/mainchain/compare/v1.3.19...v1.3.20) (2025-11-13)

#### Fixes

* **mining_slot:** fix mining nonce score history
([ce9d920](https://github.com/argonprotocol/mainchain/commit/ce9d920515bb345ab0a88fd3d2758bf830ba8768))

### [v1.3.19](https://github.com/argonprotocol/mainchain/compare/v1.3.18...v1.3.19) (2025-11-08)

### [v1.3.18](https://github.com/argonprotocol/mainchain/compare/v1.3.17...v1.3.18) (2025-11-06)

### [v1.3.17](https://github.com/argonprotocol/mainchain/compare/v1.3.16...v1.3.17) (2025-11-04)

### [v1.3.16](https://github.com/argonprotocol/mainchain/compare/v1.3.15...v1.3.16) (2025-11-04)

### [v1.3.15](https://github.com/argonprotocol/mainchain/compare/v1.3.14...v1.3.15) (2025-11-03)

### [v1.3.14](https://github.com/argonprotocol/mainchain/compare/v1.3.13...v1.3.14) (2025-11-02)

#### Fixes

* update distribution of miners chosen
([7a771a6](https://github.com/argonprotocol/mainchain/commit/7a771a6fd8990033587865d3188980f42086bc47))

### [v1.3.13](https://github.com/argonprotocol/mainchain/compare/v1.3.12...v1.3.13) (2025-10-30)

#### Features

* **client/nodejs:** allow external progress
([5a99c96](https://github.com/argonprotocol/mainchain/commit/5a99c962ec04e4d35517f05711ec21bd9faf37e5))

### [v1.3.12](https://github.com/argonprotocol/mainchain/compare/v1.3.11...v1.3.12) (2025-10-27)

#### Fixes

* **client/nodejs:** add fee to btc release cost
([168fade](https://github.com/argonprotocol/mainchain/commit/168fade5c63a182cc28ff1818b884cd077591ba3))
* **treasury:** fix double burn of uncollected
([071bb24](https://github.com/argonprotocol/mainchain/commit/071bb24308c51b4d8ff2dac3322266623656b008))

### [v1.3.11](https://github.com/argonprotocol/mainchain/compare/v1.3.10...v1.3.11) (2025-10-15)

### [v1.3.10](https://github.com/argonprotocol/mainchain/compare/v1.3.9...v1.3.10) (2025-10-15)

### [v1.3.9](https://github.com/argonprotocol/mainchain/compare/v1.3.8...v1.3.9) (2025-10-12)

#### Fixes

* **migration:** fix comparison in migration
([f0c2efd](https://github.com/argonprotocol/mainchain/commit/f0c2efd7123b34db0f412c0d2d4fe470b8f67582))
* **treasury:** don’t roll vault earnings
([3f6cbb9](https://github.com/argonprotocol/mainchain/commit/3f6cbb9c5c79ff19819008f348b2ca62a25aa916))
* **treasury:** change frame for bonds
([b311295](https://github.com/argonprotocol/mainchain/commit/b31129544d50ddea503ddff19a3790dda1f9a65c))
* **client:** bitcoin locks liquidity promised
([d9b2594](https://github.com/argonprotocol/mainchain/commit/d9b25943fe9dcdbd992bf8b8ee67227364ab65c7))

### [v1.3.8](https://github.com/argonprotocol/mainchain/compare/v1.3.7...v1.3.8) (2025-10-02)

#### Features

* **bitcoin:** track locked liquidity value
([2149d7f](https://github.com/argonprotocol/mainchain/commit/2149d7fb8895754c40a9a9c42c64ce5271519665))

#### Fixes

* **vaults:** only allow a single vault per account
([b567081](https://github.com/argonprotocol/mainchain/commit/b56708170eb912983261fe260a59a2c86e8f26e8))
* **nodejs:** cohort bidder subscriptions broken
([dee6c33](https://github.com/argonprotocol/mainchain/commit/dee6c33d9a3524f77e2f31aa56b93c4a41b4587f))

### [v1.3.7](https://github.com/argonprotocol/mainchain/compare/v1.3.6...v1.3.7) (2025-08-14)

#### Features

* **client/nodejs:** add account minisecret
([d21d36a](https://github.com/argonprotocol/mainchain/commit/d21d36a82cc7139c3a5c42c0d367673691259b14))

#### Fixes

* **client/nodejs:** handle negative bigints
([1688fe4](https://github.com/argonprotocol/mainchain/commit/1688fe429e740fbc69709754af60d67c6b772324))

### [v1.3.6](https://github.com/argonprotocol/mainchain/compare/v1.3.5...v1.3.6) (2025-08-05)

#### Features

* **client/nodejs:** cohort bidder callbacks
([7d017bd](https://github.com/argonprotocol/mainchain/commit/7d017bd7f592d40277bc138c18059ac9497878df))
* **liquidity_pool:** simplify prebond amount
([f4242c4](https://github.com/argonprotocol/mainchain/commit/f4242c4c6d079dc86982cfa8b9f20b4c5db522c3))
* **vaults:** earnings must be collected
([ab688ce](https://github.com/argonprotocol/mainchain/commit/ab688cebc6354ec66b8dfe4a488ad1f1f13ad028))

#### Fixes

* **block_rewards:** grant fees to rewards account
([5bb00c5](https://github.com/argonprotocol/mainchain/commit/5bb00c5158be1340bf4107627d3d367a80832476))

### [v1.3.5](https://github.com/argonprotocol/mainchain/compare/v1.3.4...v1.3.5) (2025-07-28)

#### Fixes

* **bitcoin/nodejs:** enable signet
([75d6857](https://github.com/argonprotocol/mainchain/commit/75d6857755bd7456716260f1d8d3ac7d3ca20053))

### [v1.3.4](https://github.com/argonprotocol/mainchain/compare/v1.3.3...v1.3.4) (2025-07-27)

#### Features

* **client/nodejs:** add progress callback to transaction submission
([cdc7d12](https://github.com/argonprotocol/mainchain/commit/cdc7d12f11cb83f86f90d120dbfa685fc6bdda8a))

#### Fixes

* **bitcoin/nodejs:** signing without derive issues
([f2e3831](https://github.com/argonprotocol/mainchain/commit/f2e3831af7ac17d13d94fdc3575c6107c9a5aa43))
* **bitcoin/nodejs:** fix browser compat
([69e364e](https://github.com/argonprotocol/mainchain/commit/69e364e9502c758051b36db87b514dbbcfa7e1de))

### [v1.3.3](https://github.com/argonprotocol/mainchain/compare/v1.3.2...v1.3.3) (2025-07-23)

#### Features

* **client:** make nodejs libs browser friendly
([3d2df95](https://github.com/argonprotocol/mainchain/commit/3d2df95b5766b9a4729d3440f2307a2404c19ba8))

### [v1.3.2](https://github.com/argonprotocol/mainchain/compare/v1.3.1...v1.3.2) (2025-07-07)

### [v1.3.1](https://github.com/argonprotocol/mainchain/compare/v1.3.0...v1.3.1) (2025-07-06)

## [v1.3.0](https://github.com/argonprotocol/mainchain/compare/v1.2.0...v1.3.0) (2025-07-04)

### Features

* **liquidity_pools:** vault operator prebonding
([e6066fe](https://github.com/argonprotocol/mainchain/commit/e6066febe05897393c648afca2bce75d5cba6772))
* **node:** allow multiple miners to submit a vote
([b98e8fa](https://github.com/argonprotocol/mainchain/commit/b98e8fa81e8982f7879601c048f19514886bfaa0))
* **bitcoin:** nodejs library for psbt
([83d2288](https://github.com/argonprotocol/mainchain/commit/83d2288eced197b87087736719662513cac17753))

### Fixes

* **bitcoin:** wasm generation
([1ceaa00](https://github.com/argonprotocol/mainchain/commit/1ceaa00406b69d79ba13ac8d189de1975e5af578))

## [v1.2.0](https://github.com/argonprotocol/mainchain/compare/v1.1.0...v1.2.0) (2025-06-11)

### Features

* **bitcoin:** use xpriv for bitcoin
([0847d50](https://github.com/argonprotocol/mainchain/commit/0847d50158d1decc25b1f935242f2edfa8981b69))
* **bitcoin_lock:** ratcheting
([d47296e](https://github.com/argonprotocol/mainchain/commit/d47296e42e763ac182d496fe0a002441d70920e2))
* **mining_slot:** dynamic seats
([d874e82](https://github.com/argonprotocol/mainchain/commit/d874e82b2a2ef42614e739d7e9472318a99769c7))

### Fixes

* **client:** tests broken from xpriv
([7eddd59](https://github.com/argonprotocol/mainchain/commit/7eddd59d2058e9dfc2631954f98b05c6acc916ff))
* remove nanoevents dependency
([8009109](https://github.com/argonprotocol/mainchain/commit/8009109481f8d75043b93a2dc5682b9383b1f718))
* **client/node:** don’t make deps optional
([1328e6e](https://github.com/argonprotocol/mainchain/commit/1328e6e1834d969bba01de135ca32b391f6d3919))

## [v1.1.0](https://github.com/argonprotocol/mainchain/compare/v1.0.18...v1.1.0) (2025-05-12)

### Features

* **vaults:** track revenue per frame
([0147fce](https://github.com/argonprotocol/mainchain/commit/0147fce4098aa9a59d03e135d145a0fc826dddf2))
* **client:** add bidding history to cohortbidder
([8a69d17](https://github.com/argonprotocol/mainchain/commit/8a69d17184682baa34d70262488eb6813c6ce865))
* **client:** ability to use a password file
([b08cfdd](https://github.com/argonprotocol/mainchain/commit/b08cfdd9f9a6065a525968d6b7d540a918c82dce))
* **mining_slot:** add tick to bids + mining reg
([4e8e475](https://github.com/argonprotocol/mainchain/commit/4e8e4755af2367e42e042be76e79b880c31141e4))
* upgrade to polkadot-sdk umbrella
([06f0e09](https://github.com/argonprotocol/mainchain/commit/06f0e098f65e19204d1da64e22e6dcf096a859ad))
* hyperbridge doc
([fd8a425](https://github.com/argonprotocol/mainchain/commit/fd8a425e82dfb7adc923805dafbb34818f12a108))
* **client:** add nodejs cli + bidding
([babcfb6](https://github.com/argonprotocol/mainchain/commit/babcfb6070d7d430ba13b39a0bbbbd7d9ffb2bcd))
* **mining-bonds:** Mining Bonds
([ab75e7f](https://github.com/argonprotocol/mainchain/commit/ab75e7fa8e5804d2e9df31ee5a880f7caed0f5e7))

### Fixes

* **client:** cap budget by balance
([4286a17](https://github.com/argonprotocol/mainchain/commit/4286a172c15741fd3ba618ece025cdf959bc8456))
* **client:** rotation id still one off
([fe3d1d6](https://github.com/argonprotocol/mainchain/commit/fe3d1d6c7571b84374a85b698246179ea89ba4f7))
* **node:** additional fast sync fixes
([45adbc5](https://github.com/argonprotocol/mainchain/commit/45adbc5c5c4c581311c66206f50ac453cd59db22))
* mining rotations calculation
([58e39df](https://github.com/argonprotocol/mainchain/commit/58e39df794b965585a6ef38274a8d79054f2f9d4))
* **bitcoin_locks:** add error decode
([59771b5](https://github.com/argonprotocol/mainchain/commit/59771b5e5fc91e57843ca582634f1a70fd275201))
* **client:** codeql issue
([edb2c7d](https://github.com/argonprotocol/mainchain/commit/edb2c7dd5a3cd1bb2da8e06bc7e3b3b5b0dc73a1))
* **nodejs:** change rotation calculation
([476035c](https://github.com/argonprotocol/mainchain/commit/476035c2befa0baf17670c0f000a7b3307757bee))
* bump spec version
([ea2887b](https://github.com/argonprotocol/mainchain/commit/ea2887ba1fe2f95e007e093c9bda9c8e566d62f5))
* **client:** update nodejs testing
([1e0908c](https://github.com/argonprotocol/mainchain/commit/1e0908cbeeefadf71255657c7c286d5205f0ee3a))

### [v1.0.18](https://github.com/argonprotocol/mainchain/compare/v1.0.17...v1.0.18) (2025-03-22)

#### Features

* **mint:** track per-cohort mint amounts
([5350fdd](https://github.com/argonprotocol/mainchain/commit/5350fddf176ee9ddf184be6762a81277192b4342))
* **proxy:** add a mining bid and vault proxy
([42f69c4](https://github.com/argonprotocol/mainchain/commit/42f69c4b6b3f63af2a278ace434e7d6cf9e849b4))
* **block_rewards:** scale with target price
([23104e9](https://github.com/argonprotocol/mainchain/commit/23104e9e2f2cde69e4ea6421a0941aace93ce57c))
* bid pools for mining
([010b838](https://github.com/argonprotocol/mainchain/commit/010b838e836b5e09c2cdf3f860f0e8a9412032b1))

#### Fixes

* **vaults:** store apr for calculating prorata
([1bbcaa1](https://github.com/argonprotocol/mainchain/commit/1bbcaa1842e0e25dcef7722d34a41bd19fba6c13))
* **mining_slot:** miners losing lookup index
([c55e6b0](https://github.com/argonprotocol/mainchain/commit/c55e6b01fc4519e42bcc6f52d2d2beea2f9af601))
* **mining_slot:** allow full balance bid
([26e08ea](https://github.com/argonprotocol/mainchain/commit/26e08ea600ff6f39f7896adbea1322b264579059))

### [v1.0.17](https://github.com/argonprotocol/mainchain/compare/v1.0.16...v1.0.17) (2025-03-14)

#### Fixes

* **mint:** use twal for liquidity in mint
([b997171](https://github.com/argonprotocol/mainchain/commit/b997171ae1bb4db99c1ebedfdbc331f4c372b4fc))
* **bitcoin:** allow unlock of mismatched utxo
([6ead704](https://github.com/argonprotocol/mainchain/commit/6ead7045ce43e3f002bcf551d635b774e9d23410))

### [v1.0.16](https://github.com/argonprotocol/mainchain/compare/v1.0.15...v1.0.16) (2025-02-26)

### [v1.0.15](https://github.com/argonprotocol/mainchain/compare/v1.0.14...v1.0.15) (2025-02-26)

#### Fixes

* **mining_slot:** don’t allow vault mismatch
([5b5480b](https://github.com/argonprotocol/mainchain/commit/5b5480b4d7a00bd5979ff592dc4fb84949ff3ab6))

### [v1.0.14](https://github.com/argonprotocol/mainchain/compare/v1.0.13...v1.0.14) (2025-02-21)

### [v1.0.13](https://github.com/argonprotocol/mainchain/compare/v1.0.12...v1.0.13) (2025-02-17)

#### Fixes

* **vaults:** vault activation delay
([e04dcfc](https://github.com/argonprotocol/mainchain/commit/e04dcfcc188ea46276f8ea5024d7f14b1d6c1ff3))

### [v1.0.12](https://github.com/argonprotocol/mainchain/compare/v1.0.11...v1.0.12) (2025-02-12)

#### Features

* **block_rewards:** disable compute rewards
([fd393c7](https://github.com/argonprotocol/mainchain/commit/fd393c7c157d999651545cdba203f8ecf9d7e86f))
* **mining_slot:** disallow duplicate key reg
([4660021](https://github.com/argonprotocol/mainchain/commit/4660021aa2f77ddb0ca62cb712a9ac74fb433f82))

### [v1.0.11](https://github.com/argonprotocol/mainchain/compare/v1.0.10...v1.0.11) (2025-02-10)

#### Fixes

* separate runtimes
([5c5df56](https://github.com/argonprotocol/mainchain/commit/5c5df562356a7f2143e6e2fd0f99c35f4f00bbe4))

### [v1.0.10](https://github.com/argonprotocol/mainchain/compare/v1.0.9...v1.0.10) (2025-02-07)

#### Fixes

* **vault:** disable reward sharing for now
([768351b](https://github.com/argonprotocol/mainchain/commit/768351b19cdd30b023b05a185f6195492ea82c7c))
* convert mining slots gap to ticks
([4035bfd](https://github.com/argonprotocol/mainchain/commit/4035bfd774449087a8cf60b1c5d22efbdc23a01b))
* **runtme:** fixup grandpa set id history
([4614da2](https://github.com/argonprotocol/mainchain/commit/4614da20284fecb01488ddb0fe30c5d3538a14b9))

### [v1.0.9](https://github.com/argonprotocol/mainchain/compare/v1.0.8...v1.0.9) (2025-01-28)

#### Features

* **block_rewards:** ability to pause rewards
([a81c547](https://github.com/argonprotocol/mainchain/commit/a81c547149a2d5a13e378c5be13ac4478635ffdc))

### [v1.0.8](https://github.com/argonprotocol/mainchain/compare/v1.0.7...v1.0.8) (2025-01-27)

### [v1.0.7](https://github.com/argonprotocol/mainchain/compare/v1.0.6...v1.0.7) (2025-01-27)

### [v1.0.6](https://github.com/argonprotocol/mainchain/compare/v1.0.5...v1.0.6) (2025-01-24)

### [v1.0.5](https://github.com/argonprotocol/mainchain/compare/v1.0.4...v1.0.5) (2025-01-23)

### [v1.0.4](https://github.com/argonprotocol/mainchain/compare/v1.0.3...v1.0.4) (2025-01-21)

#### Fixes

* needed to update spec_version
([bcc326f](https://github.com/argonprotocol/mainchain/commit/bcc326f9682691a3a0d56b093a3dc1e3a272d481))

### [v1.0.3](https://github.com/argonprotocol/mainchain/compare/v1.0.2...v1.0.3) (2025-01-21)

#### Fixes

* **vaults:** account for pending bitcoin
([733071b](https://github.com/argonprotocol/mainchain/commit/733071be1a1cf4ad39c2323473b6d329838c0e64))

### [v1.0.2](https://github.com/argonprotocol/mainchain/compare/v1.0.1...v1.0.2) (2025-01-18)

### [v1.0.1](https://github.com/argonprotocol/mainchain/compare/v1.0.0...v1.0.1) (2025-01-16)

## [v1.0.0](https://github.com/argonprotocol/mainchain/compare/v0.0.27...v1.0.0) (2025-01-15)

### [v0.0.27](https://github.com/argonprotocol/mainchain/compare/v0.0.26...v0.0.27) (2025-01-14)

#### Fixes

* **seal_spec:** trim to 80th pctl of block times
([4c3458d](https://github.com/argonprotocol/mainchain/commit/4c3458da6ab4b402892507639be246206e6f5d8b))

### [v0.0.26](https://github.com/argonprotocol/mainchain/compare/v0.0.25...v0.0.26) (2025-01-13)

#### Fixes

* update metadata
([c5273ad](https://github.com/argonprotocol/mainchain/commit/c5273ad9bf1c623c8be770774d68186a0dac7fbf))
* **mining_slot:** cap ownership max amount at 80%
([15387e1](https://github.com/argonprotocol/mainchain/commit/15387e1e20e3ce2c42caacffcf32d7a3cabd2045))

### [v0.0.25](https://github.com/argonprotocol/mainchain/compare/v0.0.24...v0.0.25) (2025-01-06)

#### Features

* **oracle:** move cpi to env var
([68828c6](https://github.com/argonprotocol/mainchain/commit/68828c66f71bd5d873272109c893a63f8d306680))
* **node:** add earnings metrics
([7f7dc1e](https://github.com/argonprotocol/mainchain/commit/7f7dc1e4f3faab0b3ef7881bc912a4628b14b3f5))

#### Fixes

* **ticks:** max 5 blocks per tick
([0e43dbb](https://github.com/argonprotocol/mainchain/commit/0e43dbbed467d1978f4aba969c4b859b60377aae))
* **mining:** starts slots after ticks vs blocks
([ff4428f](https://github.com/argonprotocol/mainchain/commit/ff4428f53acdf0735121492cd2a6a810d75db8e6))

### [v0.0.24](https://github.com/argonprotocol/mainchain/compare/v0.0.23...v0.0.24) (2024-12-19)

### [v0.0.23](https://github.com/argonprotocol/mainchain/compare/v0.0.22...v0.0.23) (2024-12-19)

### [v0.0.22](https://github.com/argonprotocol/mainchain/compare/v0.0.21...v0.0.22) (2024-12-16)

### [v0.0.21](https://github.com/argonprotocol/mainchain/compare/v0.0.20...v0.0.21) (2024-12-07)

### [v0.0.20](https://github.com/argonprotocol/mainchain/compare/v0.0.19...v0.0.20) (2024-12-06)

### [v0.0.19](https://github.com/argonprotocol/mainchain/compare/v0.0.18...v0.0.19) (2024-12-05)

### [v0.0.18](https://github.com/argonprotocol/mainchain/compare/v0.0.17...v0.0.18) (2024-12-05)

#### Features

* **client:** add a wage protector
([c2bba70](https://github.com/argonprotocol/mainchain/commit/c2bba7038005251280a15f21829577359853d955))
* **node:** remove compute notebook block sort
([e087392](https://github.com/argonprotocol/mainchain/commit/e08739228cad43b071b1d2181de0cb3197ae12c5))
* **chain_transfer:** bridge scripts
([de5f351](https://github.com/argonprotocol/mainchain/commit/de5f351c9253de09c5be939f5ca6d830089d72a1))
* **chain_transfer:** add ability to pause bridge
([3cfd210](https://github.com/argonprotocol/mainchain/commit/3cfd21014038a476fc2b610d187445cd6e643252))
* **runtime:** add a canary runtime
([1eb7a61](https://github.com/argonprotocol/mainchain/commit/1eb7a61e25183d29bef294d3fab99c8d842ff66c))
* convert ticks to use unix epoch
([36d230e](https://github.com/argonprotocol/mainchain/commit/36d230e0f18e631a92da0e9b1b466028f02cde13))
* **runtime:** integrate hyperbridge to evm
([e5b8d35](https://github.com/argonprotocol/mainchain/commit/e5b8d3587b5ba285c96470a628f16fc1b1fde5f5))
* **runtime:** lower minimum vote start
([d7bfbab](https://github.com/argonprotocol/mainchain/commit/d7bfbab847742bf55db866fca01b2329f3e8c1f0))

#### Fixes

* build
([7628e02](https://github.com/argonprotocol/mainchain/commit/7628e02d9566eb03e019bd23d897fe7fdd1d5a31))
* **block_rewards:** start with smaller rewards
([237971a](https://github.com/argonprotocol/mainchain/commit/237971a211fac9e770a7e11b1d1cabb4ad789554))
* **node:** default block votes
([4c5f52d](https://github.com/argonprotocol/mainchain/commit/4c5f52d9a73d5de4d3b53a93b9d5d672c1933582))
* **mining_slot:** remove miner zero
([52f33f1](https://github.com/argonprotocol/mainchain/commit/52f33f10b04b2314e49257e749aebf4ac2096de5))
* **block_seal:** sign full block
([e73cfc9](https://github.com/argonprotocol/mainchain/commit/e73cfc965b91a161bdf67b79e872294bafdb5d00))

### [v0.0.17](https://github.com/argonprotocol/mainchain/compare/v0.0.16...v0.0.17) (2024-10-25)

### [v0.0.16](https://github.com/argonprotocol/mainchain/compare/v0.0.15...v0.0.16) (2024-10-25)

### [v0.0.15](https://github.com/argonprotocol/mainchain/compare/v0.0.14...v0.0.15) (2024-10-24)

#### Features

* **notary:** stop apis if audit fails
([5787461](https://github.com/argonprotocol/mainchain/commit/57874612671dc6f4f178438a86653592d6fa0bee))
* **notebook:** allow a notary to recover
([e1246d5](https://github.com/argonprotocol/mainchain/commit/e1246d5c61fd4e1397bd65b4b5e173455098acd0))

#### Fixes

* **ticks:** only allow a single block per tick
([cdf295a](https://github.com/argonprotocol/mainchain/commit/cdf295aae082adae7f72deb4ddc9517b48e9ccbd))

### [v0.0.14](https://github.com/argonprotocol/mainchain/compare/v0.0.13...v0.0.14) (2024-10-10)

### [v0.0.13](https://github.com/argonprotocol/mainchain/compare/v0.0.12...v0.0.13) (2024-10-09)

### [v0.0.12](https://github.com/argonprotocol/mainchain/compare/v0.0.11...v0.0.12) (2024-10-08)

### [v0.0.11](https://github.com/argonprotocol/mainchain/compare/v0.0.10...v0.0.11) (2024-10-07)

### [v0.0.10](https://github.com/argonprotocol/mainchain/compare/v0.0.9...v0.0.10) (2024-10-07)

#### Fixes

* **localchain:** require a vote to include a tick
([996d153](https://github.com/argonprotocol/mainchain/commit/996d153e147ffa50ec151c79fe1ffd3ed6451b2e))
* **localchain:** simplify balance_sync
([8b337ab](https://github.com/argonprotocol/mainchain/commit/8b337ab1ed774a970936bcc17e1a6b54e9dd15c4))

### [v0.0.9](https://github.com/argonprotocol/mainchain/compare/v0.0.8...v0.0.9) (2024-10-01)

#### Features

* integrate keys into mining slots
([662bdd6](https://github.com/argonprotocol/mainchain/commit/662bdd61963c87147ec6f1de6dc3d8662c980dd7))

### [v0.0.8](https://github.com/argonprotocol/mainchain/compare/v0.0.7...v0.0.8) (2024-09-23)

### [v0.0.7](https://github.com/argonprotocol/mainchain/compare/v0.0.6...v0.0.7) (2024-09-23)

### [v0.0.6](https://github.com/argonprotocol/mainchain/compare/v0.0.5...v0.0.6) (2024-09-22)

#### Fixes

* broken transaction order from refactor
([c05160f](https://github.com/argonprotocol/mainchain/commit/c05160f3b2f4e07348d789750050183f4cee33be))

### [v0.0.5](https://github.com/argonprotocol/mainchain/compare/v0.0.4...v0.0.5) (2024-09-21)

#### Fixes

* don’t require data domain for votes
([714e3b0](https://github.com/argonprotocol/mainchain/commit/714e3b045c3e2bbe448f88d0ceaa976a54016094))

### [v0.0.4](https://github.com/argonprotocol/mainchain/compare/v0.0.3...v0.0.4) (2024-09-06)

### [v0.0.3](https://github.com/argonprotocol/mainchain/compare/v0.0.2...v0.0.3) (2024-08-29)

### [v0.0.2](https://github.com/argonprotocol/mainchain/compare/v0.0.1...v0.0.2) (2024-08-27)

#### Fixes

* npm publish for 0.0.1 broke
([d14caf1](https://github.com/argonprotocol/mainchain/commit/d14caf1970f323dec5a4c835ad49201f43fb6a31))

### v0.0.1 (2024-08-27)

#### Features

* reduce testnet minimum bitcoins to 5000 sats
([9a5289c](https://github.com/argonprotocol/mainchain/commit/9a5289c7e08bdd780e0fa5075e916f2f81c4eee6))
* don't require old bitcoin block sync
([8e242c2](https://github.com/argonprotocol/mainchain/commit/8e242c2beebd22cd42af141bda210ed4c8a9b6e0))
* **localchain:** add a cli for transactions
([2e4360c](https://github.com/argonprotocol/mainchain/commit/2e4360cf5b347b31eb55f05a8b27cceb1d2afa30))
* **bitcoin/cli:** cli for managing bitcoin
([a582fae](https://github.com/argonprotocol/mainchain/commit/a582fae78e3b2f7a4df1cb21cb51048d8233d358))
* **bitcoin:** restrict addresses to network
([fa5f2ac](https://github.com/argonprotocol/mainchain/commit/fa5f2ac53fe1909eef7dbe6b31bc6710731c7475))
* **vault:** convert to xpub keys
([5e7c06c](https://github.com/argonprotocol/mainchain/commit/5e7c06cb62fe5296af64bcbe7bba11aafe2969ac))
* **vaults:** allow changing vault terms
([ad42e55](https://github.com/argonprotocol/mainchain/commit/ad42e55f8e43b7910bd750e17e52f1e32bfeec5e))
* **oracle:** add ability to run oracles
([8b6dab8](https://github.com/argonprotocol/mainchain/commit/8b6dab81cbcaaf0909aa224c97f3317573fe6325))
* **vaults:** allow vault to issue profit sharing
([6905a7f](https://github.com/argonprotocol/mainchain/commit/6905a7f02968cbae9889f278b026919f4c4c7b9f))
* **mining_slot:** adjust shares by target bids
([9df3acb](https://github.com/argonprotocol/mainchain/commit/9df3acb6139abc784531c86dc5c895670911a2bf))
* **mining_slot:** close bidding with seal as vrf
([54adbea](https://github.com/argonprotocol/mainchain/commit/54adbea308d71d2ecfea3bc7c72a6348aba37557))
* **notary:** allow notaries to have names
([06e5abd](https://github.com/argonprotocol/mainchain/commit/06e5abd59b1932bce1735429fbbe5a6c7b40e60d))
* **localchain:** add delegated escrow signing
([7602274](https://github.com/argonprotocol/mainchain/commit/7602274555708cfca10ee839a5690677a66ab4f3))
* add multisig pallet
([bb29ded](https://github.com/argonprotocol/mainchain/commit/bb29ded5d4ce51c2e33894debd36b972e5df0bdd))
* mining and bitcoin bonds
([9a2e67b](https://github.com/argonprotocol/mainchain/commit/9a2e67bb2416761f6fe1b867c78e027b81b9ecf6))
* bitcoin minting
([8d7bee7](https://github.com/argonprotocol/mainchain/commit/8d7bee7f95a2a0da69635169eab97c409b3a80da))
* **localchain:** add uniffi bindings for ios
([cd156ec](https://github.com/argonprotocol/mainchain/commit/cd156ecd746e06bcefcd54033992a058fa8d59fd))
* **localchain:** transaction log
([069ffa8](https://github.com/argonprotocol/mainchain/commit/069ffa825e4f61a99c0465a3e7a813c722c4750c))
* **localchain:** transactions
([925b8cc](https://github.com/argonprotocol/mainchain/commit/925b8cc4b5c3032d3fff886da9de44975d781b1f))
* embedded keystore
([0e5db86](https://github.com/argonprotocol/mainchain/commit/0e5db862b541b6f130fbb24434d00bf44a896293))
* argon file type
([44e3f90](https://github.com/argonprotocol/mainchain/commit/44e3f909bee671e17e66bb29c8a0c7efd08df11d))
* **localchain:** add cli
([b5ef73a](https://github.com/argonprotocol/mainchain/commit/b5ef73a4e5e51e6ffae2b29ef0c1bca5e9621e06))
* data domains as strings + parsing
([2da520c](https://github.com/argonprotocol/mainchain/commit/2da520c4e02184c0d5e9e85dccf7dc56658f0660))
* add preferred notary id to zone record
([1d0a483](https://github.com/argonprotocol/mainchain/commit/1d0a483d51fdfefbd6d0d5f8ecadb3e31586928c))
* localchain
([3793d5c](https://github.com/argonprotocol/mainchain/commit/3793d5c8d80fe1cc5535e0d55d52615e3b19d71e))

#### Fixes

* github builds
([ea6e6d8](https://github.com/argonprotocol/mainchain/commit/ea6e6d829a369d81f6d9997d68e778aeef81a603))
* **vault:** require hardened xpub
([52d11ad](https://github.com/argonprotocol/mainchain/commit/52d11ad98f3a1c318aa59b2c6fc9822155271d73))
* **notebook:** do not halt if bad notebook data
([633b503](https://github.com/argonprotocol/mainchain/commit/633b503a36a4a613758f5ee460b711431ce3c40a))
* **vaults:** convert min fees to base + prorata
([a77dc87](https://github.com/argonprotocol/mainchain/commit/a77dc8717a589201d4ada599f66c24bbaf781b59))
* use fixed u128 for prices and rates
([4708dbe](https://github.com/argonprotocol/mainchain/commit/4708dbe2e370788314e1c630cdceabe942958bea))
* use transfer ids for tx -> localchain
([6982aaf](https://github.com/argonprotocol/mainchain/commit/6982aaf9934c9a40c607ba3f1bfbb38d627a9873))
* convert data domain to hash in network
([94417a5](https://github.com/argonprotocol/mainchain/commit/94417a5df5cabcefda1a1e8e2d55afc9f89f5984))

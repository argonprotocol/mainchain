# Changelog

## [v1.8.5](https://github.com/argonprotocol/mainchain/compare/v1.8.4...83da2d78c972d591a8e1143731422be3b9f6a101) (2026-12-29)

### Features

* allow Liquid actions during pending paydowns
([5d37395](https://github.com/argonprotocol/mainchain/commit/5d373954b6ec424322f01e2b5027d9cfd431ad1c))

### Fixes

* validate notebooks and recover blocked notaries
([c67e1a3](https://github.com/argonprotocol/mainchain/commit/c67e1a35cd786f81b5b847dd9e928d4f764a2722))
* name the return type for fission portions
([1d738e7](https://github.com/argonprotocol/mainchain/commit/1d738e718b7c4b61c8904d5f02ad79daf59f2534))

## [v1.8.4](https://github.com/argonprotocol/mainchain/compare/v1.8.3...v1.8.4) (2026-12-21)

### Fixes

* **Liquid relock:** Recreating a repaid Liquid from the same Bitcoin Lock now reuses its paid
  guarantee, even when the vault has no spare collateral. It rents additional coverage only
  for the shortfall. This fix is included in runtime spec 166.
  ([#746](https://github.com/argonprotocol/mainchain/pull/746))

## [v1.8.3](https://github.com/argonprotocol/mainchain/compare/v1.8.2...v1.8.3) (2026-12-21)

### Features

* **runtime:** simplify commitments and operator signup
([33c2c29](https://github.com/argonprotocol/mainchain/commit/33c2c293b897330ac13dfd1b6302a3624944b68f))

### Fixes

* **runtime:** refund unsigned operator bridge requests
([f214787](https://github.com/argonprotocol/mainchain/commit/f2147871386af9c73b274b9be1b30504ce878e7e))
* **commitments:** reduce signup transaction fees (#742)
([d57026f](https://github.com/argonprotocol/mainchain/commit/d57026fdb218c65457c16ca4e4ef3eb9a89f41ac)),
closes [#742](https://github.com/argonprotocol/mainchain/issues/742)

## [v1.8.2](https://github.com/argonprotocol/mainchain/compare/v1.8.1...v1.8.2) (2026-12-16)

### Features

* **mint:** allow committed accounts to mint below target
([84c3c83](https://github.com/argonprotocol/mainchain/commit/84c3c83bdad28ba5afa58db19cb02609788c2f6e))

### Fixes

* **oracle:** bound v4 spot-price RPC observations
([f000708](https://github.com/argonprotocol/mainchain/commit/f00070894dc37c7ea314beea8aaa11d3d86be89c))
* **commitments:** collapse unused notice hold guard
([76208eb](https://github.com/argonprotocol/mainchain/commit/76208eb087fc04238780082f18ad0f5f0cf20dc5))
* **commitments:** exempt bridge fees from withdrawal notices
([c7e4b34](https://github.com/argonprotocol/mainchain/commit/c7e4b3409657ab4e689ba7d0c4a8b30626253415))

## [v1.8.1](https://github.com/argonprotocol/mainchain/compare/v1.8.0...v1.8.1) (2026-12-10)

### Fixes

* **mining:** recover bids from ARGON rewards before ARGNOT rewards
([1df7e8f](https://github.com/argonprotocol/mainchain/commit/1df7e8f4cff21865ffdbfc98a067f9bedf062f56))

## [v1.8.0](https://github.com/argonprotocol/mainchain/compare/v1.7.0...830a25e90154d10aa3d2c14844014aa7f021f30b) (2026-12-09)

### Features

* **account-commitments:** retain capital with rolling commitments
([df32420](https://github.com/argonprotocol/mainchain/commit/df324200cab2939698c380a7b81b60c0c92b3017))
* **account-security:** support composite exit signers
([b11f06e](https://github.com/argonprotocol/mainchain/commit/b11f06e586647c62a88df86799dff2fb45ea22c9))
* **bitcoin:** roll funded locks into successor locks
([d6ace20](https://github.com/argonprotocol/mainchain/commit/d6ace204d93343a2d85841f59102f585837ed787))
* **treasury:** track mining cost basis and reward value
([caeb6af](https://github.com/argonprotocol/mainchain/commit/caeb6af3413e8f4c773136945a3bcee082392a2a))

### Fixes

* **ci:** activate commitments in settlement fixture
([1dca4b9](https://github.com/argonprotocol/mainchain/commit/1dca4b9aa3f23bb9fbbe5af31d4dafca8bc08fc8))
* **commitments:** gate activation and split mining recovery
([7c0e5cb](https://github.com/argonprotocol/mainchain/commit/7c0e5cb57bb6d9c52da48e20eb3e605a5d02494a))
* **ci:** restore Treasury builds and Bitcoin scenarios
([3c5a36a](https://github.com/argonprotocol/mainchain/commit/3c5a36acbf68c4c459289edc1d8f1cdbed1b0525))
* **runtime:** use spec 163 for the next upgrade
([82ffd0c](https://github.com/argonprotocol/mainchain/commit/82ffd0c9b0200aa225cb6d7c33229df4a176f246))
* **client:** refresh bitcoin lock frame metadata (#730)
([cdbb34e](https://github.com/argonprotocol/mainchain/commit/cdbb34e4b5d8fea73cc0182315eaf2fc603324c8)),
closes [#730](https://github.com/argonprotocol/mainchain/issues/730)
* **bitcoin:** honor frame timing for lock action cutoffs
([98a2820](https://github.com/argonprotocol/mainchain/commit/98a28202059b18eb12015fdffdd0439d648cda6f))
* **deps:** update cross-spawn for Windows command security (#728)
([936c3ed](https://github.com/argonprotocol/mainchain/commit/936c3ed0cf554cee815eb9eaf7439b088f07e013)),
closes [#728](https://github.com/argonprotocol/mainchain/issues/728)
* **ci:** test bitcoin signing through the package entry point
([1602f80](https://github.com/argonprotocol/mainchain/commit/1602f802d2442ed53cd23d0cc07b10f233b4345e))
* **ci:** restore nodejs metadata and wasm tests
([5a051c0](https://github.com/argonprotocol/mainchain/commit/5a051c099c221f7f69bfe3329c39bff26684ef79))
* **bitcoin:** allow vault cosigning to finalize psbts
([3acec66](https://github.com/argonprotocol/mainchain/commit/3acec66aa79493415ce1cc4e419aa5bfabf3049f))
* **bitcoin:** repay extension fees when requested
([7b12141](https://github.com/argonprotocol/mainchain/commit/7b12141263a020bfce46968ceb4e8a4b6ea6312f))
* **build:** use Rust 1.94.1 for ML-DSA support
([2994e73](https://github.com/argonprotocol/mainchain/commit/2994e738fecf7c80e69b9f7c57dcbf933026cae2))
* **client:** handle optional block options in proof tests
([9dcab8f](https://github.com/argonprotocol/mainchain/commit/9dcab8f0c478cc9009875df55411711c9b8d2cee))
* **vaults:** allow withdrawal of surplus argonot backing
([13b5331](https://github.com/argonprotocol/mainchain/commit/13b5331d88b1ec8ab49792f303f59915ecd725c9))
* **weights:** correct mint, repayment and bond charges (#721)
([855d831](https://github.com/argonprotocol/mainchain/commit/855d831a96cec012cb87a1e2e1980dd698b99fc8)),
closes [#721](https://github.com/argonprotocol/mainchain/issues/721)
* **e2e:** use runtime default for mining collateral
([eb51d48](https://github.com/argonprotocol/mainchain/commit/eb51d4882089239e6a4fb865b6ef6f4afba03692))
* **mining:** defer reward collection until frame close
([a4cff11](https://github.com/argonprotocol/mainchain/commit/a4cff113f422579d1667cf398e16a56783189b98))

## [v1.7.0](https://github.com/argonprotocol/mainchain/compare/v1.6.0...v1.7.0) (2026-11-30)

### Features

* **mining-slot:** preserve or raise automatic bid maxima on hashless
replacement
([658849f](https://github.com/argonprotocol/mainchain/commit/658849ff3573c80d4ce45ec0bde2f12ed80e3d9b))
* collect mining rewards through treasury positions
([d2109f7](https://github.com/argonprotocol/mainchain/commit/d2109f79a59efc745ab6a0c74f2557572c2a95e4))
* add manual earnings collection
([3f634d8](https://github.com/argonprotocol/mainchain/commit/3f634d843211ed07fc1e70e3c29255dd7773ea6a))
* preserve stabilizer enrollment across NFT rollovers
([5441d65](https://github.com/argonprotocol/mainchain/commit/5441d65a4970ed9e2d1a6d395eb48f7e5831dfeb))
* **treasury:** configure Argonot rewards and use nominal upstream targets
([89c2a6b](https://github.com/argonprotocol/mainchain/commit/89c2a6bdf515b5d94f65d77ba953f794314e99db))
* **stabilizer-pools:** finalize account reward collection
([899638a](https://github.com/argonprotocol/mainchain/commit/899638a5d7d8ffcacb079fb073e1add727e12262))
* **treasury-positions:** accrue stabilizer rewards
([922e50a](https://github.com/argonprotocol/mainchain/commit/922e50a48a54e097c2c08846c91c80c6a9ff5d88))
* **stabilizer-pools:** submit proof-backed claims
([efaf883](https://github.com/argonprotocol/mainchain/commit/efaf883e001132828ad2d805a1754daa741dfa5e))
* **stabilizer-pools:** finalize frame participation
([dcb963f](https://github.com/argonprotocol/mainchain/commit/dcb963f1d9663f60bc6444e1718c63ba4dd90507))
* **stabilizer-pools:** track registered range liquidity
([fd4f1b2](https://github.com/argonprotocol/mainchain/commit/fd4f1b28f9140a6fdde360dcef7ab643b7140eff))
* **stabilizer-pools:** retain attributed frame prices
([5d363bc](https://github.com/argonprotocol/mainchain/commit/5d363bcbe8d30e88ec59a6a6e7ea525f11035064))
* **stabilizer-pools:** sample a frame price
([f6682df](https://github.com/argonprotocol/mainchain/commit/f6682dffae4789bdfca16c67c51dbe831f9b778b))
* **stabilizer-pools:** configure the reward price band
([174a06d](https://github.com/argonprotocol/mainchain/commit/174a06d84330be4e42fb5d6460959bdd9da8e3bf))
* **stabilizer-pools:** value shared liquidity ranges
([8f1bc9b](https://github.com/argonprotocol/mainchain/commit/8f1bc9bc1a1ba8d3bbbffe4a3a4eda8f7b5e0680))
* **treasury:** configure stabilizer circulation reference
([d321633](https://github.com/argonprotocol/mainchain/commit/d3216338a132c39bcae1370bc99dc9b3f9885cce))
* **treasury:** fund stabilizer pool rewards
([949a4ef](https://github.com/argonprotocol/mainchain/commit/949a4efad3efa9a99e93b228714a48fd68115be8))
* **treasury:** taper rewards and fund reserve budgets
([40d117a](https://github.com/argonprotocol/mainchain/commit/40d117a7cef602f6f48e98b91a700f2c33fa01de))

### Fixes

* **client:** refresh receipt coordinates after event block reorgs
([3add5e8](https://github.com/argonprotocol/mainchain/commit/3add5e8975e19bf8c211de93f750cd31655f36f8))
* **rewards:** correct burn attribution and stabilizer buy funding
([8e1182d](https://github.com/argonprotocol/mainchain/commit/8e1182d309c6a772303d4c31abdcc16292087b78))
* **treasury:** restore default-feature test builds (#717)
([5fd40a5](https://github.com/argonprotocol/mainchain/commit/5fd40a5ae99df662dfb5e448cfdae11a254821ce)),
closes [#717](https://github.com/argonprotocol/mainchain/issues/717)
* **oracle:** retry transient Ethereum RPC failures (#716)
([cc2a2d9](https://github.com/argonprotocol/mainchain/commit/cc2a2d94b006cf14c98043de6ea250bb92d9a3b7)),
closes [#716](https://github.com/argonprotocol/mainchain/issues/716)
* satisfy Clippy in Bitcoin download setup
([372c4d8](https://github.com/argonprotocol/mainchain/commit/372c4d8405a0d0f6183109288bdeb715fafd3231))
* update vulnerable dependencies and Bitcoin test binary
([27e6c25](https://github.com/argonprotocol/mainchain/commit/27e6c259886356993bef956fa3539327538fa26c))
* fund vote-mining test bids from collected rewards (#712)
([0f1257c](https://github.com/argonprotocol/mainchain/commit/0f1257cf68d1732cb2f7337baec7aa2b4d16f292)),
closes [#712](https://github.com/argonprotocol/mainchain/issues/712)
* **mining-slot:** use a cohort type alias to satisfy Clippy
([a4e8730](https://github.com/argonprotocol/mainchain/commit/a4e8730a6efb289adc2a32c24966049df89a9170))
* collect rewards before funding bitcoin test vaults
([78b0052](https://github.com/argonprotocol/mainchain/commit/78b00525af5a067461479358f6a0cbd7edec8c01))
* **mining-slot:** rank winners and publish final bidder positions
([5c41bdd](https://github.com/argonprotocol/mainchain/commit/5c41bdd0a88f8048432990eab50c04844f039351))
* make position unpublishing free and deduplicate reports
([2cba99b](https://github.com/argonprotocol/mainchain/commit/2cba99b37597252c44d00eea9b006238281d0d96))
* skip upstream rewards when support minimums lapse
([610e255](https://github.com/argonprotocol/mainchain/commit/610e2555447034ab47cbac31c773909a4aeb9d25))
* configure mint provider in bitcoin lock tests
([77b31c5](https://github.com/argonprotocol/mainchain/commit/77b31c575437141066fbfaff2e9e4a50c63db030))
* reconcile expired vault holds during collect migration
([8f1b009](https://github.com/argonprotocol/mainchain/commit/8f1b0095eaa3fb58d745c0eb209416df39e6a790))
* derive vault payout frame from locked capital
([f1878f4](https://github.com/argonprotocol/mainchain/commit/f1878f4783c3947efaede895aa496f385199de27))
* Update Bitcoin Docker image to Debian Bookworm slim
([c1fb932](https://github.com/argonprotocol/mainchain/commit/c1fb932c6dbe74b64a872d41944f9503a83b15df))
* **ethereum:** verify deployments with minimal source bundles (#703)
([270525d](https://github.com/argonprotocol/mainchain/commit/270525da6910c0b32db334515bbda66def3ce60f)),
closes [#703](https://github.com/argonprotocol/mainchain/issues/703)
* **client:** refresh gateway proofs without historical logs (#700)
([0331b72](https://github.com/argonprotocol/mainchain/commit/0331b7288ef28ed316ba48e807d87b409c399288)),
closes [#700](https://github.com/argonprotocol/mainchain/issues/700)
* **ethereum:** preserve RLP bytes in beacon proofs (#702)
([77f477a](https://github.com/argonprotocol/mainchain/commit/77f477a7dab575417e024ffeb686b7adc944eac7)),
closes [#702](https://github.com/argonprotocol/mainchain/issues/702)
* **ci:** correct solochain upgrade proposal hashes (#701)
([e588a9b](https://github.com/argonprotocol/mainchain/commit/e588a9bd91e5baa1ee3b98feed5c11c298db929f)),
closes [#701](https://github.com/argonprotocol/mainchain/issues/701)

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
* **oracle:** support combined Uniswap v3 and v4 sources
([9776b9d](https://github.com/argonprotocol/mainchain/commit/9776b9dbcaa2fa24f184f1a542e3ca308a163a3f))

### Fixes

* **ci:** update runtime council approval fixture
([2013381](https://github.com/argonprotocol/mainchain/commit/2013381a93c971b88288d386ada04847f1012de7))
* **stabilizer:** retain the best Liquid repayment deal
([59e2163](https://github.com/argonprotocol/mainchain/commit/59e21634a4371c01c99ce1b806a69fb7c3ea0447))
* **mining:** benchmark full-cohort auction cleanup and regenerate runtime
weights
([d16610a](https://github.com/argonprotocol/mainchain/commit/d16610ab037512883f7432068bc03cea6a7118bc))
* **testing:** use USDC v2 permits in purchase fixtures
([e3c0f4a](https://github.com/argonprotocol/mainchain/commit/e3c0f4af1e91954922f2abe26b8231c70520d74a))
* **account-security:** reconcile main and refresh metadata
([3668562](https://github.com/argonprotocol/mainchain/commit/36685620281c4344889c31fe727e70734224ba96))
* **client:** handle empty bytes in EVM purchase hash test (#691)
([c911d61](https://github.com/argonprotocol/mainchain/commit/c911d613cca38642d0fa034b37dcbb1c88ba0dfd)),
closes [#691](https://github.com/argonprotocol/mainchain/issues/691)
* **crosschain-transfer:** preserve outstanding transfer quotes
([83c3c92](https://github.com/argonprotocol/mainchain/commit/83c3c92381641e8b0fb6700ec8e2f37000fe9b1d))
* **operational-accounts:** bind proofs to complete registrations (#688)
([2effa30](https://github.com/argonprotocol/mainchain/commit/2effa30c99f14631be8a84f1e648a2325593b843)),
closes [#688](https://github.com/argonprotocol/mainchain/issues/688)
* **stabilizer:** authorize liquid repayment senders
([8190a3a](https://github.com/argonprotocol/mainchain/commit/8190a3a3065095521b51435a8d3d42cf16c92cc4))
* **ethereum:** allow authenticated beacon catch-up (#687)
([247195a](https://github.com/argonprotocol/mainchain/commit/247195a55ee8a90f2d0e4ffb2cd79a80b7555e60)),
closes [#687](https://github.com/argonprotocol/mainchain/issues/687)
* **randomx:** speed up repeated proof verification (#686)
([862caf8](https://github.com/argonprotocol/mainchain/commit/862caf8c79b180ca718980cd0f5950248deb87a9)),
closes [#686](https://github.com/argonprotocol/mainchain/issues/686)
* **ethereum:** decode exact receipt trie envelopes
([eec7338](https://github.com/argonprotocol/mainchain/commit/eec733880583ac099cebe78ca6d016d9044104eb))
* **sdk:** report unbridgeable beacon sync gaps (#684)
([c44b750](https://github.com/argonprotocol/mainchain/commit/c44b75066fa6d64f6af0468449f6148cce4d672f)),
closes [#684](https://github.com/argonprotocol/mainchain/issues/684)
* **stabilizer:** enforce reward auction inclusion cutoff
([b3ac85c](https://github.com/argonprotocol/mainchain/commit/b3ac85c4924fe8b29854fd85363cd98b695d55bb))
* **ci:** prepare scan archives for the selected platform (#682)
([5634c98](https://github.com/argonprotocol/mainchain/commit/5634c98009b10bbda8f6bf4ca3b258ff2b024b8f)),
closes [#682](https://github.com/argonprotocol/mainchain/issues/682)
* **ci:** check main-build images for vulnerabilities (#681)
([5a6c09a](https://github.com/argonprotocol/mainchain/commit/5a6c09acfe2b4323a4dd23dd68d1d319a01e150b)),
closes [#681](https://github.com/argonprotocol/mainchain/issues/681)
* **npm:** restore publishing and exclude test fixtures
([546f682](https://github.com/argonprotocol/mainchain/commit/546f6824724b627799162e80f0c86408336fc1cc))
* **runtime:** restore spec version 161 and regenerate metadata
([a3d2e45](https://github.com/argonprotocol/mainchain/commit/a3d2e458a5c091b67bba6e8ec04c7ecb168c799f))
* **deps:** harden Ethereum proofs and integer shifts
([bab9d59](https://github.com/argonprotocol/mainchain/commit/bab9d59e3b3d622088fa91f9dafa0f8c4fdee656))
* **ci:** stabilize verification and enable Slither
([20e4ee3](https://github.com/argonprotocol/mainchain/commit/20e4ee30524522411d1c6a6f8a1c6633895b9683))
* **ci:** install fuzz tools with stable Rust
([0dea26b](https://github.com/argonprotocol/mainchain/commit/0dea26b4be0291211d43600bfbea6f7c960aaceb))
* **e2e:** initialize optional stabilizer pool price
([c483bcd](https://github.com/argonprotocol/mainchain/commit/c483bcd23a3c4ac17bc4e188fa963b508b163900))
* **price-index:** keep fixed-size generated calls inline
([8294b07](https://github.com/argonprotocol/mainchain/commit/8294b07a656fe08bfa202ea1c05fb0eb44eb3da6))
* **stabilizer:** align pool naming and CI integration
([80be216](https://github.com/argonprotocol/mainchain/commit/80be21601219e9fa8ec08ee10cd706674ed96e10))
* **treasury:** align vault reward allocations
([83203ee](https://github.com/argonprotocol/mainchain/commit/83203ee59a7bf30160be570591fcd7e84812ad7c))
* **testing:** prevent macOS startup hangs and data collisions
([fe1c617](https://github.com/argonprotocol/mainchain/commit/fe1c6172ebc8aaed947149202b234d3de4bb8171))
* **sdk:** leave bid compatibility to applications
([406455e](https://github.com/argonprotocol/mainchain/commit/406455e3e3429191cb523ca477fa04411834eaa2))
* **sdk:** keep general clients native
([92a628a](https://github.com/argonprotocol/mainchain/commit/92a628a7031475576b6eb9c17cc388291154c453))
* Fix E2E miner registration to wait for open auctions and safely retry cutoff
races
([f6edb73](https://github.com/argonprotocol/mainchain/commit/f6edb73079f43c669c57465b991aa49f84234fbe))
* Fix legacy auction bid admission during the activation block
([8c6e794](https://github.com/argonprotocol/mainchain/commit/8c6e794e6d0353d13053712785eb3a996d4c9a2a))
* dropped runtime spec from 163 to 161
([9affb25](https://github.com/argonprotocol/mainchain/commit/9affb2519985a16485d20df76d9740142da8cf25))
* **mining:** bind reveals to frames, use a five-block window, correct bid
statistics, refresh bindings and weights
([8f9eacc](https://github.com/argonprotocol/mainchain/commit/8f9eacc9a82bf09e02f549627a2c4e773bbad6a9))
* **ci:** scope try-runtime secrets to explicit references
([0d9caab](https://github.com/argonprotocol/mainchain/commit/0d9caab6d2086d947e32a8be6af6581e633ef43b))
* **bitcoin:** finalize guarantee accounting and expiry
([4e335dd](https://github.com/argonprotocol/mainchain/commit/4e335dd50fb1ba82e36b62c361ff28d0515f08a1))
* **bitcoin:** preserve independent liquid guarantees
([dbfe101](https://github.com/argonprotocol/mainchain/commit/dbfe10183e14f6bad367deb740b8062b087efa34))
* **treasury:** reward vault Bitcoin and bonds by network share
([df421fa](https://github.com/argonprotocol/mainchain/commit/df421fab306b3c6ae6cd4243484f32531cfc3dba))
* **treasury:** backfill only flexible bond holder earnings
([bc95c53](https://github.com/argonprotocol/mainchain/commit/bc95c532a259ecec96decda1886f206c1cfd5635))
* **ci:** run tests with bounded parallelism
([5e69c9d](https://github.com/argonprotocol/mainchain/commit/5e69c9df6abf550311226d6e9c2f75af9bb281c3))
* **ci:** reduce RandomX startup load in tests
([a41b98e](https://github.com/argonprotocol/mainchain/commit/a41b98e5d18286b09f228d89a44ae6ad9d25187b))
* **runtime:** restore dependency for fee-control tests
([29ca489](https://github.com/argonprotocol/mainchain/commit/29ca489d9a89edd47c342c544a1aaeacf694ee17))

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
* **ethereum:** update Hardhat to address security advisories
([7e4dbe2](https://github.com/argonprotocol/mainchain/commit/7e4dbe2913e6ac386d4641ea1ca935131436bed2))
* **treasury:** consolidate position codec bounds
([ad8e3a0](https://github.com/argonprotocol/mainchain/commit/ad8e3a0c6a6ce76ad479cf7c6942ccb905a14613))
* **consensus:** keep mining memory recovery safe to retry
([4774082](https://github.com/argonprotocol/mainchain/commit/477408289545aeca8fa990e8e50aeccc901d91aa))
* **consensus:** release compute memory after vote recovery
([bbed111](https://github.com/argonprotocol/mainchain/commit/bbed11159eb237f0b68b76f5a012ac1ac06fe95e))
* **ci:** reuse shared Cargo artifacts for CodeQL
([304c7ae](https://github.com/argonprotocol/mainchain/commit/304c7ae3c61c40e411c2e2c642a414e4b1758317))
* keep bitcoin sync results consistent across concurrent calls
([3c3cfdb](https://github.com/argonprotocol/mainchain/commit/3c3cfdbeadf4f60413dad6b4b8f7afb7dc164822))
* **client:** reuse supplied RPC providers
([3177094](https://github.com/argonprotocol/mainchain/commit/317709454315857e8dc5f826e76653c1a18fed01))
* upgrade Mainchain client to Polkadot.js 17.0.1
([886e2b8](https://github.com/argonprotocol/mainchain/commit/886e2b8f26329fe6263a35dabf9114cf402f0cf2))
* build Argon RPC from merged Subway commit
([87107aa](https://github.com/argonprotocol/mainchain/commit/87107aa0b1d2d1938c19a25f0a85ee70aa345c7d))
* **ci:** use available MinIO image for Node.js tests
([474a9fc](https://github.com/argonprotocol/mainchain/commit/474a9fce1659b09e7a64ca203129fce1f2733ccd))
* restore MinIO for dev Docker and tests
([0cecf4e](https://github.com/argonprotocol/mainchain/commit/0cecf4eb86f82e62c46f2d2b272f4fbb9ab228e6))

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
* **treasury:** recover stranded bond releases
([229fa51](https://github.com/argonprotocol/mainchain/commit/229fa51493b3507b4f8aa8560de497fdedc05c3f))
* **crosschain:** set transfer-out fee to 1.5%
([7537221](https://github.com/argonprotocol/mainchain/commit/753722195b68a876d0c1a3fee1806d19a28aa6e5))
* **bitcoin:** tighten partial release validation (#621)
([27d1332](https://github.com/argonprotocol/mainchain/commit/27d1332613422f8f3762ddd85280d2eb22fdfc36)),
closes [#621](https://github.com/argonprotocol/mainchain/issues/621)
* **ci:** install Go before building MinIO
([6c975e2](https://github.com/argonprotocol/mainchain/commit/6c975e296811b9e9ea9de8bf837735a2428f3f8a))
* use pinned MinIO image everywhere
([79cd637](https://github.com/argonprotocol/mainchain/commit/79cd637e6ca04945624d72dfbfcaed775a3ed681))
* **ci:** build MinIO from pinned source
([773b1ed](https://github.com/argonprotocol/mainchain/commit/773b1ed9bcab20907c5414d1421ca79a6c1d4337))
* pin MinIO image to Quay
([3999a9f](https://github.com/argonprotocol/mainchain/commit/3999a9f5f788cd921d00ac8108c9ad99e2a41675))
* **oracle:** extend price transaction mortality
([ddc78ce](https://github.com/argonprotocol/mainchain/commit/ddc78ced34022d0b1114cf0ab1caf8ab9b307a38))
* **consensus:** space vote block attempts
([cfe2439](https://github.com/argonprotocol/mainchain/commit/cfe243970c9f4bb575745fae5b8fbb54e045169f))
* **bitcoin:** expose fission lifecycle event context
([0cb6072](https://github.com/argonprotocol/mainchain/commit/0cb60726888d51495d1a4d8c87bca1643033baad))
* **ci:** complete operational account test hooks
([60aef16](https://github.com/argonprotocol/mainchain/commit/60aef16190cf04889ae78497feec0af899fa452a))
* **ci:** satisfy bitcoin locks clippy checks
([0ad9bc0](https://github.com/argonprotocol/mainchain/commit/0ad9bc0bb8d5718f0e32c7bfabf67a3ec342e940))
* **consensus:** back off unavailable notebook headers
([eae31df](https://github.com/argonprotocol/mainchain/commit/eae31dfe3acff5a887d3a7a379650cc252b30861))
* historical securitization ratio can be undefined
([ab3b4cf](https://github.com/argonprotocol/mainchain/commit/ab3b4cf787d93a07a7c47e88d92f7232435df8cc))
* **ci:** limit try-runtime secret exposure
([503c18f](https://github.com/argonprotocol/mainchain/commit/503c18fe7bb7f25d03db78761d6fba4e119dad5a))
* **ci:** use protected RPC for try-runtime
([530d824](https://github.com/argonprotocol/mainchain/commit/530d824dad5cd8a00187b49593a6197558ddad9c))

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
* increase the MinimumArgonsPerContributor on canary from 1 to 10
([5743fb5](https://github.com/argonprotocol/mainchain/commit/5743fb5c4dd08acbc85a6d5477400c70b21732c7))

#### Fixes

* **nodejs:** validate coupon target rate
([7be5f79](https://github.com/argonprotocol/mainchain/commit/7be5f794a8dbafd60f9eab8f191391e8dbb9ec0c))
* **bitcoin-locks:** remove duplicate fee coupon terms
([ff13b83](https://github.com/argonprotocol/mainchain/commit/ff13b836849599dee2950bb52ecff6805f63b4c3))
* **bitcoin-locks:** bind fee coupons to lock terms
([d4f360f](https://github.com/argonprotocol/mainchain/commit/d4f360f2fb2bfed5b3d112df84e5c12687169ecb))
* **bitcoin-locks:** correct ratchet liquidity accounting
([f873206](https://github.com/argonprotocol/mainchain/commit/f8732062f0b9559875704b5b53aaad678491f665))
* **ci:** run interrupted fast-sync recovery test
([26ac26f](https://github.com/argonprotocol/mainchain/commit/26ac26f260693436af17350016e1cea57ef32372))
* **node:** reject stateless best block on startup
([bcb711b](https://github.com/argonprotocol/mainchain/commit/bcb711bf5bf1737159d57e78a91485701dbea66f))
* **runtime:** regenerate operational account weights
([124a9ef](https://github.com/argonprotocol/mainchain/commit/124a9efa8d1cee87595d13c01326de354371bba6))
* **operational-accounts:** benchmark invited register path
([0535bbe](https://github.com/argonprotocol/mainchain/commit/0535bbe376888cbff884f1063948845c8ccdec6f))
* **operational-accounts:** requeue ready upstream access code awards
([2a05c20](https://github.com/argonprotocol/mainchain/commit/2a05c200606cf0b000352c0f43c2931f76d1a867))
* **nodejs:** restore clean typechecking
([344c20c](https://github.com/argonprotocol/mainchain/commit/344c20c6903bf00b36a36db337f46435785ebc21))
* **operations:** allow linked accounts to set names
([f230cd5](https://github.com/argonprotocol/mainchain/commit/f230cd51a11ca004f23884da62238433139828e0))
* **operations:** reconcile funded bitcoin accounting
([e16ae3f](https://github.com/argonprotocol/mainchain/commit/e16ae3faafbd9cb026a8e189fd9803905ad27a10))
* **ci:** derive test bonus nonce from runtime state
([14d3e34](https://github.com/argonprotocol/mainchain/commit/14d3e34018808e538356f7426be221b955170846))
* **ci:** avoid test-only CodeQL false positives
([f73807e](https://github.com/argonprotocol/mainchain/commit/f73807eb7817e4d7b93ac5eb872eecc4cdb755c7))
* charge reservation operator lookup weight
([c7430e4](https://github.com/argonprotocol/mainchain/commit/c7430e4c0d3a6b61542e99d04ac736f9afc420f5))
* update vault provider extension callers
([5dd6e30](https://github.com/argonprotocol/mainchain/commit/5dd6e303138b5bf99808af9de088acf7fb050f17))
* honor flexible capacity permissions for extensions
([370eaf7](https://github.com/argonprotocol/mainchain/commit/370eaf7b390c7c5f9467067f9dae2ebc193e12e0))
* **treasury:** allow multiple bonus coupons
([651d592](https://github.com/argonprotocol/mainchain/commit/651d5921636dc06b60ab3ec5adb2d07b06e807b0))
* **bitcoin:** keep expired candidates watched
([96cdbac](https://github.com/argonprotocol/mainchain/commit/96cdbacc163e4c92d5954e7b84aef3c7ee6379ed))
* **bitcoin:** wait for sync before expired cleanup
([886452a](https://github.com/argonprotocol/mainchain/commit/886452a8c83e7e3f708fea724b541b91dc2eb907))
* **bitcoin:** extend expired lock orphan detection
([e8a1ce5](https://github.com/argonprotocol/mainchain/commit/e8a1ce53f2f550e202fbd5de8c91073b960d5b92))
* **notary:** recover silent notebook listeners
([7b94ad8](https://github.com/argonprotocol/mainchain/commit/7b94ad8e3eed8ef63fc60512d7fafbb597c060cd))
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

* **treasury:** allow bonds against vault securitization
([9eb1522](https://github.com/argonprotocol/mainchain/commit/9eb15223f995163b15e27422211f612ce05a2581))
* **ci:** restore full Rust CodeQL coverage
([0930113](https://github.com/argonprotocol/mainchain/commit/09301135816e16127d5d7101701bf1484f780175))
* **ci:** restrict CodeQL to default Rust features
([af3f618](https://github.com/argonprotocol/mainchain/commit/af3f6187f8b318e5314eff53721a36ad402cbde3))
* **ci:** free space before Rust CodeQL
([311504f](https://github.com/argonprotocol/mainchain/commit/311504f9a69f94e8dc7ff9c43e7e43610efcf3c1))
* **ci:** narrow CodeQL paths-ignore to macro-heavy runtime entrypoints only
([711affb](https://github.com/argonprotocol/mainchain/commit/711affb2b8817cec1237e48f7e32ee161cb540d1))
* **ci:** use glob wildcards in CodeQL paths-ignore patterns
([f1f8864](https://github.com/argonprotocol/mainchain/commit/f1f8864cbd5a93417c9782f8f9e12ace48bd8fcf))
* **ci:** reduce CodeQL Rust extraction scope and memory limits
([766ec7e](https://github.com/argonprotocol/mainchain/commit/766ec7ea774b6176f513e76aca3c0fc60807ea44))
* **ci:** prepare Rust dependencies for CodeQL
([34bbf9d](https://github.com/argonprotocol/mainchain/commit/34bbf9dc994bdb108f51ef19fc827c4c25e5bce2))
* **ci:** leave more capacity for CodeQL runner
([06f6d25](https://github.com/argonprotocol/mainchain/commit/06f6d25185a7b4d14646fc43be28b4618b3a6fda))
* **ci:** limit CodeQL runner resource usage
([f0c9467](https://github.com/argonprotocol/mainchain/commit/f0c94671c7f276a92c40325fdb9f8a9b3d79e887))
* **ethereum:** read bootstrap bonds from vault state
([7322767](https://github.com/argonprotocol/mainchain/commit/73227679643144f4c25e880972957a0ee1d63e26))
* **oracle:** use RPC fallbacks with Uniswap TWAL
([ba0f802](https://github.com/argonprotocol/mainchain/commit/ba0f802db950a85eae3faa856c177c9726ef0bf0))
* **client:** preserve Beacon API base paths
([fda12c9](https://github.com/argonprotocol/mainchain/commit/fda12c91c0d1af43b25438b6852dde9fccd9628d))
* **oracle:** retry opaque internal RPC errors
([5a3cf7b](https://github.com/argonprotocol/mainchain/commit/5a3cf7b7b545c77ba185978b1b1c763afc595f67))
* **mining-slot:** prevent scheduled seat compounding
([488b38b](https://github.com/argonprotocol/mainchain/commit/488b38bc42787e7e3d0da5cb88b6fa9f99f68c64))
* **oracle:** timeout stalled transaction watchers
([e46f028](https://github.com/argonprotocol/mainchain/commit/e46f028dfe4e8af623b4014e7c96c5b24b2fd8f9))
* **nodejs:** handle retracted transaction results
([3ccc4a1](https://github.com/argonprotocol/mainchain/commit/3ccc4a1c9a49d9cec90534b00c2de78908a021b7))

### [v1.4.10](https://github.com/argonprotocol/mainchain/compare/v1.4.9...v1.4.10) (2026-07-13)

#### Features

* **node:** expose sync status via rpc
([4a71b79](https://github.com/argonprotocol/mainchain/commit/4a71b79714df79e2512d766c0c2bd245fc648c4a))
* **operational-accounts:** gate registration on minimums and upstream
approval
([8772e0d](https://github.com/argonprotocol/mainchain/commit/8772e0d45a87d43f034c617778de7083b211eceb))
* add argon rpc gateway to dev docker stack
([df00811](https://github.com/argonprotocol/mainchain/commit/df008118d3ed1ba143253387dd6077113412896b))
* add argon rpc gateway to dev docker stack
([a4fb952](https://github.com/argonprotocol/mainchain/commit/a4fb9521378b69da4a5ca9b3138d9eeec34015e7))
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
* **runtime:** tighten mining proxy fee sponsorship
([6eef657](https://github.com/argonprotocol/mainchain/commit/6eef65748e9f02b7d0ce5e782dc4ae2fd8752a7e))
* align generated client metadata for operational progress
([da1bef5](https://github.com/argonprotocol/mainchain/commit/da1bef5c5568fa5339c3ec1a2e2ce5b6cdfaef6a))
* allow force_set_progress to mark operational accounts upgraded
([9f1c7e5](https://github.com/argonprotocol/mainchain/commit/9f1c7e5f5b1f1c0bd579ee5ecd160da116ca6d3b))
* require operational upgrades for vault and mining entry
([f94f146](https://github.com/argonprotocol/mainchain/commit/f94f1463a8b0ccea2fa1e39f2aca81e9b5aff80d))
* **nodejs:** don’t blow up if a block number can’t be looked up
([e93a60f](https://github.com/argonprotocol/mainchain/commit/e93a60f958e92fe73871b5e36e3570e4ba3c5328))
* **fee-control:** refund sponsored mining bid fees on success
([df2198d](https://github.com/argonprotocol/mainchain/commit/df2198dadf74fc755964bce898e64f3e6c360bdf))
* argon rpc version
([871817a](https://github.com/argonprotocol/mainchain/commit/871817a16a5bbd37f8addf2e0552a083db2fa392))
* **ethereum:** validate beacon sync committee public keys
([0210f46](https://github.com/argonprotocol/mainchain/commit/0210f4641ea62552aea328bb139010bda4724b35))
* **treasury:** tighten payout accounting guards
([c9ce32a](https://github.com/argonprotocol/mainchain/commit/c9ce32a62cc7776f9e60d377ac2dc01a61d60a74))

### [v1.4.9](https://github.com/argonprotocol/mainchain/compare/v1.4.8...v1.4.9) (2026-06-28)

#### Features

* **block-rewards:** add voter rewards toggle and disable voter rewards by
default
([fffe0a0](https://github.com/argonprotocol/mainchain/commit/fffe0a0be20833a4b868459aea5f20deab04706c))

#### Fixes

* **runtime:** enforce invite-only operational account access
([cbe619d](https://github.com/argonprotocol/mainchain/commit/cbe619da16d4032a46f646f65b016b6c3df2f41c))
* **mining-slot:** floor seat argonots at initial minimum
([6efae74](https://github.com/argonprotocol/mainchain/commit/6efae7412a32b6cea43065ac6cc4ed524f76ed68))

### [v1.4.8](https://github.com/argonprotocol/mainchain/compare/v1.4.7...v1.4.8) (2026-06-25)

#### Features

* **treasury:** add bonus to bonds
([b4140f4](https://github.com/argonprotocol/mainchain/commit/b4140f430a9d86dac9e0a6708896df31219919b6))
* clean up crosschain gateway proof-block cleanup
([fbceae2](https://github.com/argonprotocol/mainchain/commit/fbceae2f79dfbc75b732a58acc36cd8470cef6dc))
* add pricing tweaks
([3416464](https://github.com/argonprotocol/mainchain/commit/3416464db5edfe5c2649ddd43017996094473038))

#### Fixes

* nodejs compile issue
([7449378](https://github.com/argonprotocol/mainchain/commit/74493782725a18285f3d9fca39d7e4d7de141e7f))
* **mining-slot:** base seat collateral on recent winning bids
([191d6e1](https://github.com/argonprotocol/mainchain/commit/191d6e132d18014264671698c17ce8a821e27125))
* **bitcoin-locks:** restore vault release cosign derivation
([00913a8](https://github.com/argonprotocol/mainchain/commit/00913a863eac05517966b5e189443a9f670ab1c6))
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

#### Features

* add etherscan details
([d038251](https://github.com/argonprotocol/mainchain/commit/d03825170c84ef64407c61867f3b3a3655f171e1))

#### Fixes

* recover notary notebook processing after db interruptions
([32854f0](https://github.com/argonprotocol/mainchain/commit/32854f0554147d43339e173c80f98d431c7b29c9))
* **bitcoin-locks:** clear stale overdue cosign state
([bf79f3c](https://github.com/argonprotocol/mainchain/commit/bf79f3c95ec30f8347f7ddcb2876ea9cdcecf3f3))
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
* erc20 gateway
([35e868d](https://github.com/argonprotocol/mainchain/commit/35e868d7f152873ca84052f81a9194133f582ee8))
* rename chain_transfer pallet to localchain_transfer
([c05665c](https://github.com/argonprotocol/mainchain/commit/c05665c815e49f0c01507b458c457698288cd8ff))
* **nodejs:** allow a signing fn for signers
([2a1a40d](https://github.com/argonprotocol/mainchain/commit/2a1a40dc71a7e82f82ed04bd2bd26db5353af708))
* let operational accounts claim pending rewards
([78146d8](https://github.com/argonprotocol/mainchain/commit/78146d8d0693d6cbc9af3f5ef1c51064e23d7185))
* **treasury:** move treasury pools to bond lots
([1f94fb5](https://github.com/argonprotocol/mainchain/commit/1f94fb5fcc45004d6086f74d147630db9b53c5f1))
* **consensus:** defer full imports for replay
([72a8a76](https://github.com/argonprotocol/mainchain/commit/72a8a76aa588a7e0c6909cc43dab35565ab45d42))
* add optional vault names and benchmark weights
([3c049cd](https://github.com/argonprotocol/mainchain/commit/3c049cdad93dece2c9536e8e3290ecac480dcc13))
* benchmark ticks and wire external runtime weights
([ead1277](https://github.com/argonprotocol/mainchain/commit/ead1277936bdd204514fbcae44c040dd3c577af1))
* simplify bitcoin lock initialization and refresh metadata
([571d763](https://github.com/argonprotocol/mainchain/commit/571d76359642e85935f95a48d0fc4703ce19141f))
* enforce operational vault floor and unlock rules
([589bcb4](https://github.com/argonprotocol/mainchain/commit/589bcb4cb6e6df94251199bf32af22ffbd9b3de1))
* **treasury:** simplify the bonds so that all funds are applied
([ba95f81](https://github.com/argonprotocol/mainchain/commit/ba95f8107199dbffd8966b21cf72b0f1e263d1ff))

#### Fixes

* harden bitcoin release e2e
([40be42a](https://github.com/argonprotocol/mainchain/commit/40be42a267f84fedb8a33a900acab0f7265d30ca))
* fix runtime migrations
([8074465](https://github.com/argonprotocol/mainchain/commit/8074465b55b2e2804f062d0021e07a750a738e52))
* update deploy measure request shape
([2602cec](https://github.com/argonprotocol/mainchain/commit/2602ceca7e9f31180b999df9b5616d3f9270e3b4))
* **crosschain:** handle forced council clear-outs
([fa30416](https://github.com/argonprotocol/mainchain/commit/fa304169ce3b72cd69a2841b35159460aa8975aa))
* embed ethereum execution proofs in verifier updates
([4a64899](https://github.com/argonprotocol/mainchain/commit/4a64899fd0ee34dc67d4d357bd60193ed5e26fc3))
* keep ethereum verifier latest anchor monotonic
([e617b8d](https://github.com/argonprotocol/mainchain/commit/e617b8d9f588034bfc27ec220a07da7f00fa28a8))
* **runtime:** refund vault admin maintenance batches
([425e4a2](https://github.com/argonprotocol/mainchain/commit/425e4a24b206ee164e72333a35a8b3d89a1e36df))
* **nodejs:** typecheck testing against mainchain source
([3b91008](https://github.com/argonprotocol/mainchain/commit/3b91008bb5a0731ca041ece619d5b50ae5c24d5c))
* **nodejs:** keep test aliases out of package builds
([78b528c](https://github.com/argonprotocol/mainchain/commit/78b528cc354627b8cc9cbc742fa1d4e34d632a3f))
* **crosschain:** fix benchmarks
([0dd43fb](https://github.com/argonprotocol/mainchain/commit/0dd43fb94a4d722716ae76228a6325a4686a6472))
* clarify gateway proof planning and finalized header naming
([16a6d91](https://github.com/argonprotocol/mainchain/commit/16a6d91e1a68793ea74b0fee8a704f7a00389fd6))
* **ethereum:** microgonsPerArgonot now per council
([580e6e5](https://github.com/argonprotocol/mainchain/commit/580e6e5c176b2a00500153ef70050c6f03e295c1))
* **fee-control:** preserve feeless tx priority by dispatch class
([d0c9b76](https://github.com/argonprotocol/mainchain/commit/d0c9b76b7f0bb72914bc7d74bfe8c5fe25ed4e80))
* implemented a number of copilot suggestions
([5dfdd60](https://github.com/argonprotocol/mainchain/commit/5dfdd60bfe39cfd7b20aa2d5cca755e43b224a93))
* **ethereum:** sync next committees
([afd10c3](https://github.com/argonprotocol/mainchain/commit/afd10c339cdee3f5a34625994006ae2d10e97983))
* fixed some disrepencies between rust and ts code for calculating unlock
amount
([4564ef0](https://github.com/argonprotocol/mainchain/commit/4564ef0a5b68bcf1d12a9ed49b365b16ad216fa3))
* added lint allow
([1e92483](https://github.com/argonprotocol/mainchain/commit/1e92483abebd9b37695b6fb857cdca9e6af131de))
* calculateRedemptionAmount now uses same formula in rust and ts
([5f207ff](https://github.com/argonprotocol/mainchain/commit/5f207ff6f6270798de8526d4ffe6f03888767691))
* a number of fixes to get tests working
([7c88f61](https://github.com/argonprotocol/mainchain/commit/7c88f611651678a8ae990c7040283d6bfb54b86a))
* retry fast-sync smoke test state check on current best
([3ff858e](https://github.com/argonprotocol/mainchain/commit/3ff858e78ba9d22ccfb88bd026dee65c00c14cf6))
* **ethereum:** allow solo next committee sync
([4408f4f](https://github.com/argonprotocol/mainchain/commit/4408f4ffa98473cd9830a0d211149d1975ec9374))
* **ethereum:** beacon sync not updating in all scenarios
([76caee6](https://github.com/argonprotocol/mainchain/commit/76caee69f5c5b0847d410bed12183ddcd007d759))
* **ticks:** restore the ISTM timestamp digest
([879867b](https://github.com/argonprotocol/mainchain/commit/879867bb8456bfc9753a099a8983e623d74bb62f))
* **ethereum:** remove redundant beacon proof
([5f01682](https://github.com/argonprotocol/mainchain/commit/5f01682df6ad2653c1c282d2a66f342f7d59e857))
* **ci:** skip latest retag when no stable release exists
([90b9fb6](https://github.com/argonprotocol/mainchain/commit/90b9fb69aff91103eceebae0b79293292bf6fe2a))
* **ci:** make tag validation bash-safe
([e68cd3c](https://github.com/argonprotocol/mainchain/commit/e68cd3cc30d52b6f4a83aae22d9ce53c30943a1b))
* **ci:** escape release tag in changelog extraction
([df5dd89](https://github.com/argonprotocol/mainchain/commit/df5dd89da4a891d2623352dc749550468213fd2e))
* require minimum localhcain transfer
([1d27c0d](https://github.com/argonprotocol/mainchain/commit/1d27c0d9cab381aa64598f98c9bb0e12fd889d9e))
* don’t allow reaping burn account
([efecf61](https://github.com/argonprotocol/mainchain/commit/efecf61b8763b29d3c94004018b6b8942f6ce6b7))
* **testing:** normalize fork bootnode addresses
([b30ddc8](https://github.com/argonprotocol/mainchain/commit/b30ddc88ef300992be2b6209c9d7f0f5b5216704))
* **nodejs:** refresh client build inputs
([89512be](https://github.com/argonprotocol/mainchain/commit/89512be44efca2f7fad9cf7d6ed5d1e847250006))
* harden sync replay and catchup
([8e77c08](https://github.com/argonprotocol/mainchain/commit/8e77c08f4ab22a490c9b9be50d4515f1ff205c92))
* **ci:** remove redundant nodejs pretest hooks
([7dfbc77](https://github.com/argonprotocol/mainchain/commit/7dfbc77f83461f4065d0a7b09e631faecf7205fb))
* unused vars breaking build
([fb713c9](https://github.com/argonprotocol/mainchain/commit/fb713c921aeea27dd368eb67b6ecfb81ac21fad1))
* **bitcoin-locks:** prorate ratchet-up fees by remaining term
([c971af4](https://github.com/argonprotocol/mainchain/commit/c971af456298a23c73dbce926189028ee02b79d0))
* try to fix sync test
([9a33e3e](https://github.com/argonprotocol/mainchain/commit/9a33e3e8b97baf834d51ef2f5cd694448ebe0098))
* bitcoin wasm builds broke
([6cdce31](https://github.com/argonprotocol/mainchain/commit/6cdce31973dc344d3df5275747da16148cffd956))
* don’t run sync concurrent
([28428ee](https://github.com/argonprotocol/mainchain/commit/28428ee9733a7196b9375024eeacf6408cbe8645))
* **node:** restore pre-refactor sync import flow
([15108d8](https://github.com/argonprotocol/mainchain/commit/15108d8a9a8fc21e96ede86a92df9dce70ea718e))
* **node:** require finalized state
([64d7123](https://github.com/argonprotocol/mainchain/commit/64d71239fe9cc7a324f1df7e14c64d04c9dcdc39))
* **node:** require finalized state
([ff74b85](https://github.com/argonprotocol/mainchain/commit/ff74b853ba7b5ca92b394183f3dacbbde5ec5ee0))
* preserve bitcoin rpc error details
([e66849a](https://github.com/argonprotocol/mainchain/commit/e66849abee98231e9bc5b7d7540093cfad2199f2))
* **consensus:** keep pruned sync blocks off best
([9215fb6](https://github.com/argonprotocol/mainchain/commit/9215fb6166dd8726a01a5d32df5ab672cc1f1dd1))
* clean up bitcoin test rpc dependencies
([8d0b982](https://github.com/argonprotocol/mainchain/commit/8d0b982b7b3ab4e57e88b04895e0ce829ffe30f5))
* pin randomx git dependency
([0158648](https://github.com/argonprotocol/mainchain/commit/01586485b5c9258524402fb140c9c5a66c79d220))
* **consensus:** restore sync recovery across historical handoffs
([54204bf](https://github.com/argonprotocol/mainchain/commit/54204bfdb88bce593c2999e0fdc1cc6e6539d252))
* use supported dependabot security-only config
([e341dd8](https://github.com/argonprotocol/mainchain/commit/e341dd84c62b19967da57e05d7cf01e9c654896b))
* remove invalid dependabot allow rules
([4002a76](https://github.com/argonprotocol/mainchain/commit/4002a769010722d51f412657f43c936440b84a18))
* update rand trait imports
([96b1e25](https://github.com/argonprotocol/mainchain/commit/96b1e25d180c582c3901de774829d02db1ef6031))
* **consensus:** reconnect stale notary subscriptions
([842bdea](https://github.com/argonprotocol/mainchain/commit/842bdea58aa2c617773229d716c79d5885e46ad8))
* **consensus:** skip idle notary worker hash lookup
([5026bb4](https://github.com/argonprotocol/mainchain/commit/5026bb44f833996eef7959e81667422ab2047223))
* **notary:** use lock_timeout for notebook close lock
([a09820a](https://github.com/argonprotocol/mainchain/commit/a09820afd315c331dd66290024691a9900fe89f1))
* **oracle:** keep price index updating when uniswap liquidity disappears
([c0ad013](https://github.com/argonprotocol/mainchain/commit/c0ad013719660ce1798a06c4939efd646bb57dd0))
* gate operational uniswap transfers on native token bridge support
([ea23f8d](https://github.com/argonprotocol/mainchain/commit/ea23f8d56d841f9044b16ceee748bed57b00f59f))
* **ci:** address vault and benchmark feedback
([8992848](https://github.com/argonprotocol/mainchain/commit/8992848cedbcc91edf8783663bbb1203c6da6b68))
* **bitcoin_locks:** guard initialize_for collisions and stale fee loss
([ce8b47e](https://github.com/argonprotocol/mainchain/commit/ce8b47ec050f6a2feef92787ee33a69c4827d602))
* wire vault weight wrapper trait
([42575be](https://github.com/argonprotocol/mainchain/commit/42575bec9e1a6dd43852352975cbec035317dc33))

### [v1.4.3](https://github.com/argonprotocol/mainchain/compare/v1.4.2...v1.4.3) (2026-03-27)

#### Features

* **bitcoin_locks:** add per-vault UTXO index and remove completed migrations
([5078a46](https://github.com/argonprotocol/mainchain/commit/5078a46aecd9dd495a141f7284fd978d61394a7b))

#### Fixes

* missing migration for vault funders
([c4197f4](https://github.com/argonprotocol/mainchain/commit/c4197f4c159e6aa281824064733a62f0eb22bfc2))
* chain transfer escrow safety and zero-amount validation
([062ea8d](https://github.com/argonprotocol/mainchain/commit/062ea8d3bf9d18abfff27ce10a98603e5e24798a))
* **notary:** enable reconnecting when notary subscription dies
([f014d97](https://github.com/argonprotocol/mainchain/commit/f014d97bd329ae92453a512f7bac8e66dfe03d28))
* **tests:** stabilize end-to-end tx submission
([e1be922](https://github.com/argonprotocol/mainchain/commit/e1be92257663def75d2d7db4354be74f03ebe88f))

### [v1.4.2](https://github.com/argonprotocol/mainchain/compare/v1.4.1...v1.4.2) (2026-03-24)

#### Fixes

* **bitcoin-locks:** treat spent release requests as completed releases
([ded1e25](https://github.com/argonprotocol/mainchain/commit/ded1e259dbccc4603e15151231dba2067279216a))
* **node:** avoid GRANDPA genesis state reads at startup (#439)
([7d670fb](https://github.com/argonprotocol/mainchain/commit/7d670fbfa9b02f795385cb22d8525d40a2c06cda)),
closes [#439](https://github.com/argonprotocol/mainchain/issues/439)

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
* **benchmarks:** wire provider weight composition
([22cadc4](https://github.com/argonprotocol/mainchain/commit/22cadc4b9ce445ed346f467605a8bf4d0a6a8e6d))
* **operational-accounts:** add root progress override patch
([2835686](https://github.com/argonprotocol/mainchain/commit/2835686bda0328f99c83fb11d9b0dff39e9cae10))
* **vaults:** track securitized satoshis phase 1
([1135732](https://github.com/argonprotocol/mainchain/commit/11357326893bee45c1cf9e62511dda9062fe90db))
* **security:** harden bitcoin CLI secret handling
([80a6c3f](https://github.com/argonprotocol/mainchain/commit/80a6c3f2a7e7d3821f738be42a77ac23942f14f8))
* **rewards:** settle operational payouts once per frame
([2deed46](https://github.com/argonprotocol/mainchain/commit/2deed465bd2ac46eafd7b7e02c7362991bcb1043))
* **node:** enforce notebook download trust and size policy
([9310a3e](https://github.com/argonprotocol/mainchain/commit/9310a3ec9f7f63d146adc2a2cb4e690a00a13e4e))

#### Fixes

* arithmetic safety, tax burn accounting, and treasury pool cap
([e7d830a](https://github.com/argonprotocol/mainchain/commit/e7d830a2630bdb39081882b676aedf656fee5abe))
* **bitcoin:** avoid overweighting pending funding expiration cleanup
([3a19c75](https://github.com/argonprotocol/mainchain/commit/3a19c75b110a5616f049606f190755a1e3e88c13))
* **consensus:** correct vote-seal delay window math
([9964842](https://github.com/argonprotocol/mainchain/commit/9964842e8e24aaa087c80d80a140ffc35912fbc6))
* clear pending release when a bitcoin lock burns
([4d61584](https://github.com/argonprotocol/mainchain/commit/4d615846f5224c832e5a0a51c069515b4e358c3b))
* **node:** repair warp sync across historical handoffs
([a80aaea](https://github.com/argonprotocol/mainchain/commit/a80aaea768abd83a472fe7b8850485ce9b4e81b7)),
closes [#272](https://github.com/argonprotocol/mainchain/issues/272)
* tests failing for voting_mining (#423)
([97b012d](https://github.com/argonprotocol/mainchain/commit/97b012d5e1e625650915433b701f80db13d9b474)),
closes [#423](https://github.com/argonprotocol/mainchain/issues/423)
* **consensus:** keep import audit catchup active
([f528425](https://github.com/argonprotocol/mainchain/commit/f528425b0f33c69a72bb54d0719bfda94081e998))
* **consensus:** rollback notary queue state fallback
([c3ed160](https://github.com/argonprotocol/mainchain/commit/c3ed160ddcf53f2404e2c29fd9c7f4ba4f49ffd6))
* **notary:** stabilize audit failure notification test
([c9db5c0](https://github.com/argonprotocol/mainchain/commit/c9db5c0149f338a0b12dac0e7f8fe04df1666341))
* attempt to fix vote mining
([0de71cc](https://github.com/argonprotocol/mainchain/commit/0de71ccfd39991aa8a380d9e0bc0c9f1cddc504b))

## [v1.4.0](https://github.com/argonprotocol/mainchain/compare/v1.3.27...v1.4.0) (2026-02-17)

### Features

* **consensus:** harden fork choice + block seal
([8c1e835](https://github.com/argonprotocol/mainchain/commit/8c1e8358ea2370894044e22bb01a6946fca72db5))
* **consensus:** harden fork choice + block seal
([87ffcf0](https://github.com/argonprotocol/mainchain/commit/87ffcf04390a4dc6027ba0b1e796bb5d6a805b7a))
* **notary:** make rpc rate-limit configurable
([dd6e57c](https://github.com/argonprotocol/mainchain/commit/dd6e57c916c347750ec27c432e2d2ed82296ba13))
* **node:** make large RPC payload limits opt-in
([8ab59d5](https://github.com/argonprotocol/mainchain/commit/8ab59d515108a9f13980c3879c020a2ae29a2c80))
* copilot feedback
([c1d6d22](https://github.com/argonprotocol/mainchain/commit/c1d6d226551f632f8111a9c8aa2aadbd6b05a899))
* operational accounts + rewards
([e65a5a9](https://github.com/argonprotocol/mainchain/commit/e65a5a9fb4f794c738078a17dfeaf622313cdce1))
* **bitcoin_locks:** orphaned utxo as funding
([5f50aec](https://github.com/argonprotocol/mainchain/commit/5f50aecadd65824ca14dff644ef895c4efcdf790))
* **benchmarking:** add mining_slot rotation benchmarks + weights
([74befb9](https://github.com/argonprotocol/mainchain/commit/74befb97f5aaf28d790fb87c20a028b62e807d11))
* ability to set treasury allocation
([f3b0985](https://github.com/argonprotocol/mainchain/commit/f3b098534e7365e593978243bc575befe0a2d7e9))
* vault ability to set a securitization target
([e4eb617](https://github.com/argonprotocol/mainchain/commit/e4eb617e35c1f3648be9daf4eb108d7302bcce8e))
* catch the bitcoin transaction error
([36ad6c5](https://github.com/argonprotocol/mainchain/commit/36ad6c522c7e667832323fb98877fb318ebda058))

### Fixes

* migrations for vault wrong
([a5db044](https://github.com/argonprotocol/mainchain/commit/a5db044c74c574bb1b0873c7bc29f86004f6031a))
* lint
([f68edea](https://github.com/argonprotocol/mainchain/commit/f68edea6acde1a15c9dacb3e6310f77b895bb441))
* **notary:** address rpc rate-limit review comments
([5365e5a](https://github.com/argonprotocol/mainchain/commit/5365e5a4afd071852d177084c2c3ffa133d99a38))
* **oracle:** harden CPI schedule and smoothing
([b9c7974](https://github.com/argonprotocol/mainchain/commit/b9c79740f9fab5717bbc8ee0c7f4dcf9a57b47f3))
* **mining-slot:** handle zero VRF close window safely
([f0d5c18](https://github.com/argonprotocol/mainchain/commit/f0d5c188a09d6ecedffba97efa33dfe79ba88136))
* **notaries:** select signing key by effective tick
([fdab61c](https://github.com/argonprotocol/mainchain/commit/fdab61cd17317a286bea64def0c1029638940947))
* **consensus:** clarify compute nonce verifier panic rationale
([4cd0a78](https://github.com/argonprotocol/mainchain/commit/4cd0a784591d4d84cf36a1eb70074a70262888cc))
* **chain-transfer:** finalize expirations and harden transfer ids
([a1dd3b2](https://github.com/argonprotocol/mainchain/commit/a1dd3b2624975d54cb00ae508f47c57fdb81eef1))
* don’t use live price index
([1a6c8f4](https://github.com/argonprotocol/mainchain/commit/1a6c8f4788f684ef5eebee8c61f53cc9d94b74fb))
* **weights:** align mining-slot/vault benchmarks
([bd7b405](https://github.com/argonprotocol/mainchain/commit/bd7b405224067c968097ce6c542b3fb5342ed01d))
* compiler error
([8f6b267](https://github.com/argonprotocol/mainchain/commit/8f6b267eef7a721c986d11e6d6fafd799116de13))
* attempt to fix ci for gh actions
([83ad97c](https://github.com/argonprotocol/mainchain/commit/83ad97c298d0c34f312a397bd639d1817d2a6d7d))
* duplicate metadata field
([163d2ce](https://github.com/argonprotocol/mainchain/commit/163d2cee25f0e3432025c24332dd6893f1edadd6))
* **mining-slot:** reconcile argonot holds
([8d8bb76](https://github.com/argonprotocol/mainchain/commit/8d8bb768b2ddf387d11246478477d66d0769943c))
* **nodejs/client:** bitcoin txid reversed
([53a5f71](https://github.com/argonprotocol/mainchain/commit/53a5f71c6bbe04c908ca4a4cea2dce403dcb2ce4))
* **bitcoin_locks:** signing not properly verified
([0cb1925](https://github.com/argonprotocol/mainchain/commit/0cb1925dc478d998073def90c9298890e7df8421))
* migration test errors
([b8ecd7f](https://github.com/argonprotocol/mainchain/commit/b8ecd7fba1566a8b2672d19ab7a87922225ae472))

### [v1.3.27](https://github.com/argonprotocol/mainchain/compare/v1.3.26...v1.3.27) (2026-01-29)

#### Fixes

* don’t add fee coupon revenue as uncollected
([6d16e57](https://github.com/argonprotocol/mainchain/commit/6d16e57abd90aa00f42330a4ae9bdf9e698c73df))

### [v1.3.26](https://github.com/argonprotocol/mainchain/compare/v1.3.25...v1.3.26) (2026-01-25)

#### Features

* don’t submit default price index prices
([f75d5c1](https://github.com/argonprotocol/mainchain/commit/f75d5c17d019f9ddc570cd5cf4c49ff94e2a304e))
* make mining slot argonots cap 40% of circ
([e20b787](https://github.com/argonprotocol/mainchain/commit/e20b787efaafaa71d99f597df3238e040212fb97))
* add a default max fee to mining proxy
([559dcb1](https://github.com/argonprotocol/mainchain/commit/559dcb1599336e999e4ca444a54c855fdcaf686a))
* add ability to sponsor a transaction
([92d3161](https://github.com/argonprotocol/mainchain/commit/92d3161ab444b9c9d55a38c27242a49ef495cef3))
* **bitcoin:** allow mismatched satoshis
([26a896c](https://github.com/argonprotocol/mainchain/commit/26a896c67260d25b907e84c4d5d8030f59caa59b))
* **bitcoin:** allow mismatched satoshis
([7d62775](https://github.com/argonprotocol/mainchain/commit/7d6277514f8cfe47232acae9d2e12800f55dd92b))
* add more coin providers
([15f51ae](https://github.com/argonprotocol/mainchain/commit/15f51ae68308304099c4f4b98e1a1b61a28e2605))

### [v1.3.25](https://github.com/argonprotocol/mainchain/compare/v1.3.24...v1.3.25) (2026-01-13)

#### Features

* truncate cpi offsets within 0.001 of target
([a622573](https://github.com/argonprotocol/mainchain/commit/a6225735b88becbf14d63aefd86e2624f953ab69))

#### Fixes

* tests using cached resources
([930f1f2](https://github.com/argonprotocol/mainchain/commit/930f1f2f97a86a27fae276c500c59453fbfacdd1))
* oracle tests broken
([7b71f8a](https://github.com/argonprotocol/mainchain/commit/7b71f8ad566edf143a514fc94847a61433738ea3))
* oracle should handle - as price from BLS
([54ee4bf](https://github.com/argonprotocol/mainchain/commit/54ee4bfe47a7d7f02aa77a5a44d53fb61302276f))
* **node:** reconnect to disconnected notaries
([3caab87](https://github.com/argonprotocol/mainchain/commit/3caab876e0e4789f39f31a9d00787b959962ff9b))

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

#### Fixes

* **mint:** don’t take min when cpi positive
([7ab2987](https://github.com/argonprotocol/mainchain/commit/7ab298711eeac627caa92290aac0eb3e634e3f8a))
* **treasury:** don’t roll off funders under min
([7839221](https://github.com/argonprotocol/mainchain/commit/78392216c5402ee05de354f88d4a43d46e49ca60))

### [v1.3.21](https://github.com/argonprotocol/mainchain/compare/v1.3.20...v1.3.21) (2025-11-20)

#### Features

* **proxy:** add a refunding fee type of proxy
([5520d31](https://github.com/argonprotocol/mainchain/commit/5520d31eecf09133ee92d7cd18d11cd0672fea7d))
* **client/nodejs:** preregister metadata
([c57a919](https://github.com/argonprotocol/mainchain/commit/c57a9198af68557811dbe417aa89aa6ed80bafb3))

#### Fixes

* handle fees with refunds
([b9cf0f8](https://github.com/argonprotocol/mainchain/commit/b9cf0f887abdec389469b1b0a8a5cc41622a5585))
* copilot fixes
([025ad0a](https://github.com/argonprotocol/mainchain/commit/025ad0a17af9292cc93ea9b035c2de00bc6952f3))
* **oracle:** handle timeframe mismatches for price
([ca37e67](https://github.com/argonprotocol/mainchain/commit/ca37e678fce1c38dab123a599712431f9bad2627))
* **localchain:** handle unreconnecting client
([6039592](https://github.com/argonprotocol/mainchain/commit/60395923190f7a306fe0ee3a4804c499944eccb8))
* **mining_slot:** schedule cohort size changes
([1c2458e](https://github.com/argonprotocol/mainchain/commit/1c2458e26986d773e2f88b54699249444588c077))

### [v1.3.20](https://github.com/argonprotocol/mainchain/compare/v1.3.19...v1.3.20) (2025-11-13)

#### Fixes

* **mining_slot:** fix mining nonce score history
([ce9d920](https://github.com/argonprotocol/mainchain/commit/ce9d920515bb345ab0a88fd3d2758bf830ba8768))

### [v1.3.19](https://github.com/argonprotocol/mainchain/compare/v1.3.18...v1.3.19) (2025-11-08)

### [v1.3.18](https://github.com/argonprotocol/mainchain/compare/v1.3.17...v1.3.18) (2025-11-06)

#### Fixes

* impose a penalty for recent block closers
([fa4a3a1](https://github.com/argonprotocol/mainchain/commit/fa4a3a1ba86bd80142e17c737a03ec5c9ab374e1))

### [v1.3.17](https://github.com/argonprotocol/mainchain/compare/v1.3.16...v1.3.17) (2025-11-04)

#### Fixes

* **mining_slot:** handle large negatives
([b8d14fd](https://github.com/argonprotocol/mainchain/commit/b8d14fd3a5120f47899b2e3147d39a5d5cb4beb9))

### [v1.3.16](https://github.com/argonprotocol/mainchain/compare/v1.3.15...v1.3.16) (2025-11-04)

#### Fixes

* miner nonce for wrong tick
([1ea2ca3](https://github.com/argonprotocol/mainchain/commit/1ea2ca3907c16ac2b3c65b1823870cd714b58ef5))

### [v1.3.15](https://github.com/argonprotocol/mainchain/compare/v1.3.14...v1.3.15) (2025-11-03)

#### Fixes

* use safe math
([87d4ad0](https://github.com/argonprotocol/mainchain/commit/87d4ad0e3056f50a1d0378c50aa533cdc3e1be9a))
* change mining slot max miners per cohort
([e7a0b00](https://github.com/argonprotocol/mainchain/commit/e7a0b00b932e730f8298c6b34479722f3a156a8f))
* **mining_slot:** adjust distribution over time
([fe02942](https://github.com/argonprotocol/mainchain/commit/fe029426b0adadb3948a2b284c2e230e33974ab4))
* **mining_slot:** fix ties in miner nonce scores
([34a242d](https://github.com/argonprotocol/mainchain/commit/34a242d8e0ca50655f5593635d55f7337088677c))
* **mining_slot:** fix ties in miner nonce scores
([aff9c54](https://github.com/argonprotocol/mainchain/commit/aff9c54d058d5c638cfc11329647e1a3811399ce))

### [v1.3.14](https://github.com/argonprotocol/mainchain/compare/v1.3.13...v1.3.14) (2025-11-02)

#### Fixes

* adjust some comments per feedback
([56363f4](https://github.com/argonprotocol/mainchain/commit/56363f4c50c5db7cc1aac194c4b9ac4b060d6947))
* update distribution of miners chosen
([7a771a6](https://github.com/argonprotocol/mainchain/commit/7a771a6fd8990033587865d3188980f42086bc47))

### [v1.3.13](https://github.com/argonprotocol/mainchain/compare/v1.3.12...v1.3.13) (2025-10-30)

#### Features

* **client/nodejs:** allow external progress
([5a99c96](https://github.com/argonprotocol/mainchain/commit/5a99c962ec04e4d35517f05711ec21bd9faf37e5))

### [v1.3.12](https://github.com/argonprotocol/mainchain/compare/v1.3.11...v1.3.12) (2025-10-27)

#### Fixes

* remove unneeded var per copilot feedback
([8887c64](https://github.com/argonprotocol/mainchain/commit/8887c6487be7ed20f67eb00320bf6d84ad8666bf))
* **node:** hanging sync for notary
([7c4fcb4](https://github.com/argonprotocol/mainchain/commit/7c4fcb4ea7486a3e93cf8d43d2876032264063e1))
* **client/nodejs:** add fee to btc release cost
([168fade](https://github.com/argonprotocol/mainchain/commit/168fade5c63a182cc28ff1818b884cd077591ba3))
* **treasury:** prebond not adding existing correct
([c7f3092](https://github.com/argonprotocol/mainchain/commit/c7f3092f77f33fbf57a1403314f83fdee68aa99f))
* **treasury:** fix double burn of uncollected
([071bb24](https://github.com/argonprotocol/mainchain/commit/071bb24308c51b4d8ff2dac3322266623656b008))

### [v1.3.11](https://github.com/argonprotocol/mainchain/compare/v1.3.10...v1.3.11) (2025-10-15)

#### Fixes

* increment spec
([d7a7cff](https://github.com/argonprotocol/mainchain/commit/d7a7cffe5e5e5185dafed8314065e76b49d9c0e1))
* **treasury:** remove infinite loop
([4ee4f7c](https://github.com/argonprotocol/mainchain/commit/4ee4f7cce4918c57b0c60c76f78bd10b54615ad1))

### [v1.3.10](https://github.com/argonprotocol/mainchain/compare/v1.3.9...v1.3.10) (2025-10-15)

#### Fixes

* **treasury:** migrations broke
([da22ef6](https://github.com/argonprotocol/mainchain/commit/da22ef68dc585973a528fba2890ef442d17f03ca))

### [v1.3.9](https://github.com/argonprotocol/mainchain/compare/v1.3.8...v1.3.9) (2025-10-12)

#### Fixes

* **migration:** fix comparison in migration
([f0c2efd](https://github.com/argonprotocol/mainchain/commit/f0c2efd7123b34db0f412c0d2d4fe470b8f67582))
* **treasury:** don’t roll vault earnings
([3f6cbb9](https://github.com/argonprotocol/mainchain/commit/3f6cbb9c5c79ff19819008f348b2ca62a25aa916))
* add revenue migration
([552fc5f](https://github.com/argonprotocol/mainchain/commit/552fc5fcd09f8e8f87b69d1ea0e08304da6ef7ba))
* **vaults:** migration bug
([b8e50de](https://github.com/argonprotocol/mainchain/commit/b8e50de742fb5215d71091c4f942233244e2b1fe))
* **bitcoin:** output tx for release
([9171dbc](https://github.com/argonprotocol/mainchain/commit/9171dbcaf338f2b87eab45bddaa59faff5db829c))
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
* **runtime:** remove 1 second minimum time
([87891be](https://github.com/argonprotocol/mainchain/commit/87891be737d029b084c23b065beec3ad7ca829c2))
* bitcoin wasm builds broken
([6411c57](https://github.com/argonprotocol/mainchain/commit/6411c571c4b7abdd1aa5bb826d647ec2cd1aebc5))
* **node:** don’t set best block in verifier
([03d3289](https://github.com/argonprotocol/mainchain/commit/03d32890cc079708dbe2a0f74814b5ed3d0878f0))
* **nodejs:** cohort bidder subscriptions broken
([dee6c33](https://github.com/argonprotocol/mainchain/commit/dee6c33d9a3524f77e2f31aa56b93c4a41b4587f))

### [v1.3.7](https://github.com/argonprotocol/mainchain/compare/v1.3.6...v1.3.7) (2025-08-14)

#### Features

* **client/nodejs:** add account minisecret
([d21d36a](https://github.com/argonprotocol/mainchain/commit/d21d36a82cc7139c3a5c42c0d367673691259b14))

#### Fixes

* **client/nodejs:** handle negative bigints
([1688fe4](https://github.com/argonprotocol/mainchain/commit/1688fe429e740fbc69709754af60d67c6b772324))
* **node:** improve fast sync speed
([b6ef61f](https://github.com/argonprotocol/mainchain/commit/b6ef61f9d1ad6bb81dedb65ffee3f8e019a83740))

### [v1.3.6](https://github.com/argonprotocol/mainchain/compare/v1.3.5...v1.3.6) (2025-08-05)

#### Features

* **client/nodejs:** cohort bidder callbacks
([7d017bd](https://github.com/argonprotocol/mainchain/commit/7d017bd7f592d40277bc138c18059ac9497878df))
* **liquidity_pool:** simplify prebond amount
([f4242c4](https://github.com/argonprotocol/mainchain/commit/f4242c4c6d079dc86982cfa8b9f20b4c5db522c3))
* **vaults:** earnings must be collected
([ab688ce](https://github.com/argonprotocol/mainchain/commit/ab688cebc6354ec66b8dfe4a488ad1f1f13ad028))
* **vaults:** don’t charge operator for bitcoin
([88262ba](https://github.com/argonprotocol/mainchain/commit/88262baa62ea9fbd498e60c6250fadb940bf3817))

#### Fixes

* **docker:** use mempool electrs
([19fddbe](https://github.com/argonprotocol/mainchain/commit/19fddbe93f5f26a5b20a7f3ea84bdd81c43f95d6))
* **oracle:** add a lifetime to price index
([382cbd8](https://github.com/argonprotocol/mainchain/commit/382cbd85434ebac9544522c65483f1b275bdd47a))
* **node:** don’t do duplicate check on reimports
([0a75855](https://github.com/argonprotocol/mainchain/commit/0a75855f45882d67f911629e361e26d5f0fa3588))
* **block_rewards:** grant fees to rewards account
([5bb00c5](https://github.com/argonprotocol/mainchain/commit/5bb00c5158be1340bf4107627d3d367a80832476))

### [v1.3.5](https://github.com/argonprotocol/mainchain/compare/v1.3.4...v1.3.5) (2025-07-28)

#### Fixes

* **docker:** use a named wallet to avoid conflict
([d1f9d89](https://github.com/argonprotocol/mainchain/commit/d1f9d897f84011aa84cfe4f7f824872b35562764))
* **node:** migration broke notebooks
([2c07ca0](https://github.com/argonprotocol/mainchain/commit/2c07ca022f31e65fecb190924b3dbad781def42c))
* **bitcoin/nodejs:** enable signet
([75d6857](https://github.com/argonprotocol/mainchain/commit/75d6857755bd7456716260f1d8d3ac7d3ca20053))

### [v1.3.4](https://github.com/argonprotocol/mainchain/compare/v1.3.3...v1.3.4) (2025-07-27)

#### Features

* **client/nodejs:** add progress callback to transaction submission
([cdc7d12](https://github.com/argonprotocol/mainchain/commit/cdc7d12f11cb83f86f90d120dbfa685fc6bdda8a))

#### Fixes

* **docker:** use correct image and user
([4009f95](https://github.com/argonprotocol/mainchain/commit/4009f953d01a44711f7fba9f16a8a4d98c67a6f5))
* **bitcoin/nodejs:** signing without derive issues
([f2e3831](https://github.com/argonprotocol/mainchain/commit/f2e3831af7ac17d13d94fdc3575c6107c9a5aa43))
* **bitcoin/nodejs:** fix browser compat
([69e364e](https://github.com/argonprotocol/mainchain/commit/69e364e9502c758051b36db87b514dbbcfa7e1de))
* **tests:** don’t loop forever in bitcoin test
([5860e89](https://github.com/argonprotocol/mainchain/commit/5860e8935dc0f87ffdb035efd56bcb9f5061fe06))

### [v1.3.3](https://github.com/argonprotocol/mainchain/compare/v1.3.2...v1.3.3) (2025-07-23)

#### Features

* **docker:** add voting cli and bitcoin mining
([3c580c6](https://github.com/argonprotocol/mainchain/commit/3c580c637918d89703e1ff7b1697db83ff4b0b7d))
* **client:** make nodejs libs browser friendly
([3d2df95](https://github.com/argonprotocol/mainchain/commit/3d2df95b5766b9a4729d3440f2307a2404c19ba8))

#### Fixes

* **mining_slot:** migration bug for next frame
([dc3ead1](https://github.com/argonprotocol/mainchain/commit/dc3ead15481b2a8b2f8b1a3d4c881feaf1dcd610))
* **node:** remove best block sync service check
([7dd7909](https://github.com/argonprotocol/mainchain/commit/7dd790988d16f38e77bbea2a51f3ddc7522e4809))

### [v1.3.2](https://github.com/argonprotocol/mainchain/compare/v1.3.1...v1.3.2) (2025-07-07)

#### Features

* **bitcoin/nodejs:** expose bitcoinjs primitives
([8730f84](https://github.com/argonprotocol/mainchain/commit/8730f84afd6effda4b845f552684cb674479c085))

#### Fixes

* **compute:** ensure solver version matches
([699dd3f](https://github.com/argonprotocol/mainchain/commit/699dd3ffa567afa8c9fec898d53ebdb6e373b2d0))
* **node:** backwards compatiblity.
([6579d52](https://github.com/argonprotocol/mainchain/commit/6579d52847c27729d80788dffbb6eca3a180c374))
* **node:** enable rocks db in node
([5a02820](https://github.com/argonprotocol/mainchain/commit/5a028208b676d779cb03ddb69a50891bee7d356a))

### [v1.3.1](https://github.com/argonprotocol/mainchain/compare/v1.3.0...v1.3.1) (2025-07-06)

#### Fixes

* **consensus:** log prehash for compute
([c229516](https://github.com/argonprotocol/mainchain/commit/c2295164102e7df997a6a4f10016b231548daea0))
* **actions:** add oracle for aarch to gh actions
([962e2cc](https://github.com/argonprotocol/mainchain/commit/962e2cc0e199eb66e6331985e7bb881e945b9ebf))

## [v1.3.0](https://github.com/argonprotocol/mainchain/compare/v1.2.0...v1.3.0) (2025-07-04)

### Features

* add a docker compose to run local testnet
([6d8c7f1](https://github.com/argonprotocol/mainchain/commit/6d8c7f1a1b6cf8a96ead05721efa9d9237ea80d6))
* **liquidity_pools:** vault operator prebonding
([e6066fe](https://github.com/argonprotocol/mainchain/commit/e6066febe05897393c648afca2bce75d5cba6772))
* **node:** allow multiple miners to submit a vote
([b98e8fa](https://github.com/argonprotocol/mainchain/commit/b98e8fa81e8982f7879601c048f19514886bfaa0))
* **bitcoin:** nodejs library for psbt
([83d2288](https://github.com/argonprotocol/mainchain/commit/83d2288eced197b87087736719662513cac17753))
* **vaults:** remove opened delay
([d874b04](https://github.com/argonprotocol/mainchain/commit/d874b043e30f226327b6ac390c1fec996bbabf46))

### Fixes

* **bitcoin:** wasm generation
([1ceaa00](https://github.com/argonprotocol/mainchain/commit/1ceaa00406b69d79ba13ac8d189de1975e5af578))
* **consensus:** ensure we have notebooks for block
([3dd8284](https://github.com/argonprotocol/mainchain/commit/3dd828436c1062fb69f74d5d335b0688bfc39de0))
* **import_queue:** make re-imports safe
([79ed9ce](https://github.com/argonprotocol/mainchain/commit/79ed9ceca8a004ba3621d1786fc563596ab744f9))
* **bitcoin_locks:** truncation in redemption price
([8b7726e](https://github.com/argonprotocol/mainchain/commit/8b7726e89b0e7f5d8d5deaece2edff0b685781b9))
* prevent underflow
([d8e7bf9](https://github.com/argonprotocol/mainchain/commit/d8e7bf987c30cedd8e936bd31fbca63fbb689c05))

## [v1.2.0](https://github.com/argonprotocol/mainchain/compare/v1.1.0...v1.2.0) (2025-06-11)

### Features

* **bitcoin:** use xpriv for bitcoin
([0847d50](https://github.com/argonprotocol/mainchain/commit/0847d50158d1decc25b1f935242f2edfa8981b69))
* **ci:** split docker from nodejs
([1e4d209](https://github.com/argonprotocol/mainchain/commit/1e4d2093845583e47eb619b1b95dd2f57e032c86))
* **bitcoin:** implement whitepaper unlock formula
([34581b9](https://github.com/argonprotocol/mainchain/commit/34581b91244db5116fd419889ef9d783293035e4))
* **bitcoin_lock:** ratcheting
([d47296e](https://github.com/argonprotocol/mainchain/commit/d47296e42e763ac182d496fe0a002441d70920e2))
* **mining_slot:** dynamic seats
([d874e82](https://github.com/argonprotocol/mainchain/commit/d874e82b2a2ef42614e739d7e9472318a99769c7))

### Fixes

* **client:** tests broken from xpriv
([7eddd59](https://github.com/argonprotocol/mainchain/commit/7eddd59d2058e9dfc2631954f98b05c6acc916ff))
* **ci:** attempt to fix github actions
([fa9d2fe](https://github.com/argonprotocol/mainchain/commit/fa9d2fedae733480edc7cf19ccfc4f8e51f2a353))
* remove nanoevents dependency
([8009109](https://github.com/argonprotocol/mainchain/commit/8009109481f8d75043b93a2dc5682b9383b1f718))
* **client/node:** don’t make deps optional
([1328e6e](https://github.com/argonprotocol/mainchain/commit/1328e6e1834d969bba01de135ca32b391f6d3919))
* end-to-end compile issue
([1a4e69d](https://github.com/argonprotocol/mainchain/commit/1a4e69d17c94973b5fafe554d953fff904df5a8e))

## [v1.1.0](https://github.com/argonprotocol/mainchain/compare/v1.0.18...v1.1.0) (2025-05-12)

### Features

* **vaults:** track revenue per frame
([0147fce](https://github.com/argonprotocol/mainchain/commit/0147fce4098aa9a59d03e135d145a0fc826dddf2))
* **client:** add bidding history to cohortbidder
([8a69d17](https://github.com/argonprotocol/mainchain/commit/8a69d17184682baa34d70262488eb6813c6ce865))
* **client:** ability to use a password file
([b08cfdd](https://github.com/argonprotocol/mainchain/commit/b08cfdd9f9a6065a525968d6b7d540a918c82dce))
* clear more space
([138a836](https://github.com/argonprotocol/mainchain/commit/138a836946658347963a795868c163ff348352e6))
* **mining_slot:** add tick to bids + mining reg
([4e8e475](https://github.com/argonprotocol/mainchain/commit/4e8e4755af2367e42e042be76e79b880c31141e4))
* upgrade to polkadot-sdk umbrella
([06f0e09](https://github.com/argonprotocol/mainchain/commit/06f0e098f65e19204d1da64e22e6dcf096a859ad))
* **client:** clarify storage height
([2007632](https://github.com/argonprotocol/mainchain/commit/200763227b16edb1acb6ec9d269511acfc520059))
* hyperbridge doc
([fd8a425](https://github.com/argonprotocol/mainchain/commit/fd8a425e82dfb7adc923805dafbb34818f12a108))
* **client:** add nodejs cli + bidding
([babcfb6](https://github.com/argonprotocol/mainchain/commit/babcfb6070d7d430ba13b39a0bbbbd7d9ffb2bcd))
* **mining-bonds:** Mining Bonds
([ab75e7f](https://github.com/argonprotocol/mainchain/commit/ab75e7fa8e5804d2e9df31ee5a880f7caed0f5e7))
* **notary/oracle:** verify key during insert
([ce966d5](https://github.com/argonprotocol/mainchain/commit/ce966d5cbcb27199300465726159358ca1b386c7))

### Fixes

* **vaults:** make all fees paid upfront
([c898195](https://github.com/argonprotocol/mainchain/commit/c89819521d782f415b01b4aad2068e67137894e2))
* **client:** cap budget by balance
([4286a17](https://github.com/argonprotocol/mainchain/commit/4286a172c15741fd3ba618ece025cdf959bc8456))
* **node:** check finalization before marking best
([f5dba60](https://github.com/argonprotocol/mainchain/commit/f5dba60efa43f226920537db005d09bde6f9608b))
* **gh:** glibc incapatability
([48a81d2](https://github.com/argonprotocol/mainchain/commit/48a81d24b6121199e932db2855af49288f9e3ab8))
* **testing:** bitcoin unavailable in docker
([6d8cc4e](https://github.com/argonprotocol/mainchain/commit/6d8cc4e4814fcbfa672df2a7abfe2d1ea59beb8a))
* **client:** rotation id still one off
([fe3d1d6](https://github.com/argonprotocol/mainchain/commit/fe3d1d6c7571b84374a85b698246179ea89ba4f7))
* **ga:** caching of files
([079232f](https://github.com/argonprotocol/mainchain/commit/079232f69f54b2b712a050685c490be48cda30c7))
* **node:** additional fast sync fixes
([45adbc5](https://github.com/argonprotocol/mainchain/commit/45adbc5c5c4c581311c66206f50ac453cd59db22))
* aarch64 can’t find openssl
([2ae1a4f](https://github.com/argonprotocol/mainchain/commit/2ae1a4fbb79633c49a0e6d6e41bd193f819d409e))
* check space
([b4f5107](https://github.com/argonprotocol/mainchain/commit/b4f51072e7e21cd81b2dc8cc231d91882ce8ebd7))
* **node:** handle state unavailable in sync
([34e0223](https://github.com/argonprotocol/mainchain/commit/34e0223b35db18508f144e71647b15391e268a91))
* mining rotations calculation
([58e39df](https://github.com/argonprotocol/mainchain/commit/58e39df794b965585a6ef38274a8d79054f2f9d4))
* **node:** fast sync bugs with state
([690ba42](https://github.com/argonprotocol/mainchain/commit/690ba42d141b4779c5074f37155968ce3517fc33))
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
* **node:** properly retieve aux data
([8f1eef5](https://github.com/argonprotocol/mainchain/commit/8f1eef59728f0bf981f0ae13a0cbe753c4a51e0e))
* **bitcoin:** allow https servers
([cadca32](https://github.com/argonprotocol/mainchain/commit/cadca327b4475fa7864a7f573fdb9963b831dc9d))
* crash if unable to allocate randomx for hash
([7fa84fb](https://github.com/argonprotocol/mainchain/commit/7fa84fbd8ae502aae36c79d563ca9b2ec112f43b))
* **node:** fast sync issues accessing state
([2453ba4](https://github.com/argonprotocol/mainchain/commit/2453ba4590d72aeb8f2337fe502ef39e66b0cee5))
* **srtool:** try updating rust version
([b39a781](https://github.com/argonprotocol/mainchain/commit/b39a781382d384848ba0f0d532c0856c70e2a430))

### [v1.0.18](https://github.com/argonprotocol/mainchain/compare/v1.0.17...v1.0.18) (2025-03-22)

#### Features

* **mint:** track per-cohort mint amounts
([5350fdd](https://github.com/argonprotocol/mainchain/commit/5350fddf176ee9ddf184be6762a81277192b4342))
* **proxy:** add a mining bid and vault proxy
([42f69c4](https://github.com/argonprotocol/mainchain/commit/42f69c4b6b3f63af2a278ace434e7d6cf9e849b4))
* **client:** auto-update with version changes
([5b8f8b4](https://github.com/argonprotocol/mainchain/commit/5b8f8b4e0a5bdbb456c3a736c06652416145877e))
* **block_rewards:** scale with target price
([23104e9](https://github.com/argonprotocol/mainchain/commit/23104e9e2f2cde69e4ea6421a0941aace93ce57c))
* bid pools for mining
([010b838](https://github.com/argonprotocol/mainchain/commit/010b838e836b5e09c2cdf3f860f0e8a9412032b1))

#### Fixes

* **vaults:** store apr for calculating prorata
([1bbcaa1](https://github.com/argonprotocol/mainchain/commit/1bbcaa1842e0e25dcef7722d34a41bd19fba6c13))
* **vaults:** migration broken due to stalled oblg
([d70eb4a](https://github.com/argonprotocol/mainchain/commit/d70eb4a6cb948af8a4d7a0de0d6c1ad5abaef2cf))
* **ci:** attempt to fix ci tests
([7130054](https://github.com/argonprotocol/mainchain/commit/7130054cde93709196bfa1b767ed89c9781c24cf))
* **mining_slot:** miners losing lookup index
([c55e6b0](https://github.com/argonprotocol/mainchain/commit/c55e6b01fc4519e42bcc6f52d2d2beea2f9af601))
* **vaults:** don’t distribute pool when 0 bonded
([d55d52d](https://github.com/argonprotocol/mainchain/commit/d55d52d172ad33c47da4504974e6705778b4728b))
* **sync:** warp sync not properly importing gaps
([0a184ce](https://github.com/argonprotocol/mainchain/commit/0a184ce102aca1462a0c02f6be7ec12e9815161f))
* **mining_slot:** allow full balance bid
([26e08ea](https://github.com/argonprotocol/mainchain/commit/26e08ea600ff6f39f7896adbea1322b264579059))
* **oracle:** don’t try http lookups on ci
([eb2fd34](https://github.com/argonprotocol/mainchain/commit/eb2fd34ccd2f2e5e14caf2ec559039558a6ae3f7))

### [v1.0.17](https://github.com/argonprotocol/mainchain/compare/v1.0.16...v1.0.17) (2025-03-14)

#### Fixes

* try runtime issue
([83fa5dd](https://github.com/argonprotocol/mainchain/commit/83fa5dd78f3d3795b73675fd2439ccba11ccd515))
* **mint:** use twal for liquidity in mint
([b997171](https://github.com/argonprotocol/mainchain/commit/b997171ae1bb4db99c1ebedfdbc331f4c372b4fc))
* **bitcoin:** allow unlock of mismatched utxo
([6ead704](https://github.com/argonprotocol/mainchain/commit/6ead7045ce43e3f002bcf551d635b774e9d23410))
* **mining_slot:** change bid target to 200%
([eefef90](https://github.com/argonprotocol/mainchain/commit/eefef90af50784d88e8bd9040a26fcf724dab2fa))
* **mining_slot:** use seal proof for vrf close
([321cf04](https://github.com/argonprotocol/mainchain/commit/321cf046ee67c2488cde879f6eae803783a6feb1))

### [v1.0.16](https://github.com/argonprotocol/mainchain/compare/v1.0.15...v1.0.16) (2025-02-26)

### [v1.0.15](https://github.com/argonprotocol/mainchain/compare/v1.0.14...v1.0.15) (2025-02-26)

#### Features

* add vrf close event
([4691608](https://github.com/argonprotocol/mainchain/commit/4691608df00f0f64e1400b156f53895cf7eec8af))

#### Fixes

* **mining_slot:** don’t allow vault mismatch
([5b5480b](https://github.com/argonprotocol/mainchain/commit/5b5480b4d7a00bd5979ff592dc4fb84949ff3ab6))
* **vaults:** available bonded argons wrong
([ab27a07](https://github.com/argonprotocol/mainchain/commit/ab27a07dfeb2c3b7e2f30690b63bb4285b84c680))
* **notebook:** sort notarizations correctly
([0d35a23](https://github.com/argonprotocol/mainchain/commit/0d35a2306d5c09131fb753c12b5a4a4b145063f0))

### [v1.0.14](https://github.com/argonprotocol/mainchain/compare/v1.0.13...v1.0.14) (2025-02-21)

#### Features

* indicate to user why xpriv needs rpc
([f3255d7](https://github.com/argonprotocol/mainchain/commit/f3255d7052b97447d8fea28065084c378322640e))

#### Fixes

* pin toolchchain to 1.0.84 for lint
([aeee3f0](https://github.com/argonprotocol/mainchain/commit/aeee3f08d88dd76b233f9f9747fe88687dd50530))
* **node:** don’t build on unfinalizable blocks
([f30240d](https://github.com/argonprotocol/mainchain/commit/f30240dc450758fb958c783a533201acf26d480f))
* **gh:** slow down block creation in tests
([bed41ec](https://github.com/argonprotocol/mainchain/commit/bed41ec62abb75cd28b7448d854f9e8754d40fc4))
* **mining_slot:** fix slot bidding arg
([02e5d14](https://github.com/argonprotocol/mainchain/commit/02e5d1457acf7c96301a7a960224b2661018c35d))
* **oracle:** delay retrying cpi if fails
([8373f47](https://github.com/argonprotocol/mainchain/commit/8373f474024347e0364dd641aae7a53d8bb346fd))
* **runtime:** add on-chain-release-build feature
([1b529ac](https://github.com/argonprotocol/mainchain/commit/1b529ac3f9d0f374742d062b5554bcfd4eefa054))
* **gh:** srtool not building metadata hash
([fb66221](https://github.com/argonprotocol/mainchain/commit/fb662216e8c2b4d9c19564adc78c9eb19a912eaf))
* **vaults:** return pending bonded argons on close
([954d3eb](https://github.com/argonprotocol/mainchain/commit/954d3eb9c12dd45a05b9b140b3dc0f01c2232361))

### [v1.0.13](https://github.com/argonprotocol/mainchain/compare/v1.0.12...v1.0.13) (2025-02-17)

#### Fixes

* **end-to-end:** tests needed cohort id
([1b9e313](https://github.com/argonprotocol/mainchain/commit/1b9e313494d83dcdaa6e9915406684e93871f302))
* **node:** attempt to fix warp sync with new api
([3c1ac8c](https://github.com/argonprotocol/mainchain/commit/3c1ac8cb6b56f8b9ddf20f9b20c76f3b94fddbf7))
* **vaults:** vault activation delay
([e04dcfc](https://github.com/argonprotocol/mainchain/commit/e04dcfcc188ea46276f8ea5024d7f14b1d6c1ff3))
* coindesk api removed
([c971269](https://github.com/argonprotocol/mainchain/commit/c971269fab1988f5db8ee2eec072db933e4e33d3))

### [v1.0.12](https://github.com/argonprotocol/mainchain/compare/v1.0.11...v1.0.12) (2025-02-12)

#### Features

* **block_rewards:** disable compute rewards
([fd393c7](https://github.com/argonprotocol/mainchain/commit/fd393c7c157d999651545cdba203f8ecf9d7e86f))
* **mining_slot:** disallow duplicate key reg
([4660021](https://github.com/argonprotocol/mainchain/commit/4660021aa2f77ddb0ca62cb712a9ac74fb433f82))
* **block_seal_spec:** reset difficulty every 10 blocks
([1a2fc75](https://github.com/argonprotocol/mainchain/commit/1a2fc75a2f54e3e1c6e9e61027d3ed9eff1ba0e4))

#### Fixes

* **hyperbridge:** upgrade hyperbridge to fix trie
([303c074](https://github.com/argonprotocol/mainchain/commit/303c074981e918b131d50ff3009413c6e6e5b267))
* **block_seal:** run xor closest before weight
([36c533d](https://github.com/argonprotocol/mainchain/commit/36c533d50869274e7dbbd64cdef0021a9369c81a))
* **ghactions:** don’t set as latest unless latest
([2d062be](https://github.com/argonprotocol/mainchain/commit/2d062be553580ae16f9f99ed72384ff4f27eb3a2))
* **node:** don’t stack same weight blocks
([301605a](https://github.com/argonprotocol/mainchain/commit/301605a2753ff2a6037aec01ebce1a8f79ecf8c2))
* **localchain:** add notebook archive to tests
([9588c35](https://github.com/argonprotocol/mainchain/commit/9588c35661e7372fd5c30be1e84cf06831dd6daf))

### [v1.0.11](https://github.com/argonprotocol/mainchain/compare/v1.0.10...v1.0.11) (2025-02-10)

#### Fixes

* separate runtimes
([5c5df56](https://github.com/argonprotocol/mainchain/commit/5c5df562356a7f2143e6e2fd0f99c35f4f00bbe4))

### [v1.0.10](https://github.com/argonprotocol/mainchain/compare/v1.0.9...v1.0.10) (2025-02-07)

#### Features

* **rewards:** increment rewards on ticks
([74418b1](https://github.com/argonprotocol/mainchain/commit/74418b13591069ad4141913643ef8f03ab4be435))

#### Fixes

* migration broken for clearing bonds
([7e5455e](https://github.com/argonprotocol/mainchain/commit/7e5455e8482f76ce19929ddad0fc53e32aebdfa8))
* attempt fix for windows release assets
([4e26676](https://github.com/argonprotocol/mainchain/commit/4e2667655de818c3c7cf903c5869d0300a423da8))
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

#### Fixes

* **runtime:** didn’t increment spec version
([d3a9dc9](https://github.com/argonprotocol/mainchain/commit/d3a9dc9cb08d5d8216d9ee4b8942fbe13b45233e))

### [v1.0.7](https://github.com/argonprotocol/mainchain/compare/v1.0.6...v1.0.7) (2025-01-27)

#### Features

* add sudo to update bid start
([1e0a492](https://github.com/argonprotocol/mainchain/commit/1e0a492e810e343305e286e9c49396f2c22474df))

#### Fixes

* **notary:** lock around best block
([8556cd8](https://github.com/argonprotocol/mainchain/commit/8556cd80fb44a92fdb59b41f6cc3810ef79d93af))
* **node:** don’t store bad sync for notary client
([43c3a66](https://github.com/argonprotocol/mainchain/commit/43c3a662145c7a3096649f22fda68220a56c1919))

### [v1.0.6](https://github.com/argonprotocol/mainchain/compare/v1.0.5...v1.0.6) (2025-01-24)

#### Fixes

* **node:** grandpa justification import
([a6482fa](https://github.com/argonprotocol/mainchain/commit/a6482fad883749bcf7512346a7fc952d956b36e9))
* **notary:** don’t fail audit for wrong tick
([d6d2975](https://github.com/argonprotocol/mainchain/commit/d6d29753c08333f20d0d32f5ab3139ccb5e2f735))

### [v1.0.5](https://github.com/argonprotocol/mainchain/compare/v1.0.4...v1.0.5) (2025-01-23)

#### Features

* **mining_slot:** correctly extend bids
([6ece2a1](https://github.com/argonprotocol/mainchain/commit/6ece2a148d4a987a6064bc8cfc2bb45f3cdadd2a))

#### Fixes

* **vaults:** time delay for funding changes
([4281d4f](https://github.com/argonprotocol/mainchain/commit/4281d4f57d971519012e2a44d075a1fed198857f))
* **node:** don’t save a failed audit for missing
([94f0a9d](https://github.com/argonprotocol/mainchain/commit/94f0a9dd2b278ce960c9d55ba5192a8265bb7597))

### [v1.0.4](https://github.com/argonprotocol/mainchain/compare/v1.0.3...v1.0.4) (2025-01-21)

#### Fixes

* needed to update spec_version
([bcc326f](https://github.com/argonprotocol/mainchain/commit/bcc326f9682691a3a0d56b093a3dc1e3a272d481))

### [v1.0.3](https://github.com/argonprotocol/mainchain/compare/v1.0.2...v1.0.3) (2025-01-21)

#### Fixes

* **block_seal:** don’t allow compute on vote
([c375b5b](https://github.com/argonprotocol/mainchain/commit/c375b5bde2c8d83a3ba165c64728a417f8c859f7))
* **vaults:** account for pending bitcoin
([733071b](https://github.com/argonprotocol/mainchain/commit/733071be1a1cf4ad39c2323473b6d329838c0e64))
* payload size should apply to all rpc
([b29c79a](https://github.com/argonprotocol/mainchain/commit/b29c79a2d1c79b51e980b13f082d2c9530febfb6))
* ensure grandpa rotation generates log
([881b8ad](https://github.com/argonprotocol/mainchain/commit/881b8ad0e5136be6b7b28fa4a3854494010f224c))
* only change grandpa once
([b3ec468](https://github.com/argonprotocol/mainchain/commit/b3ec468ba21d054a8f29842ecd651111099e9178))

### [v1.0.2](https://github.com/argonprotocol/mainchain/compare/v1.0.1...v1.0.2) (2025-01-18)

#### Features

* change token symbol
([6249c57](https://github.com/argonprotocol/mainchain/commit/6249c5765f6e546bbc587c6e7b990effb448fd14))

#### Fixes

* **node:** grandpa can’t prove finality
([63b86fd](https://github.com/argonprotocol/mainchain/commit/63b86fd4ab0690987e5e619b7e64b5a0810ab909))

### [v1.0.1](https://github.com/argonprotocol/mainchain/compare/v1.0.0...v1.0.1) (2025-01-16)

#### Features

* updated docs + chain spec for mainnet
([247c153](https://github.com/argonprotocol/mainchain/commit/247c1536782adaa0d0f875bf1e931cef6c7c220b))

#### Fixes

* lint issue
([76530bb](https://github.com/argonprotocol/mainchain/commit/76530bbf27227a1bde154a99b6df255d6a1b1382))
* **oracle:** dont adjust target price by usdc
([9904f7e](https://github.com/argonprotocol/mainchain/commit/9904f7edb98efc53b1eb7f9c95a6de1052360379))
* **block_seal_spec:** remove clamp
([8c1a0b2](https://github.com/argonprotocol/mainchain/commit/8c1a0b25d1e8c582543d3fcca82bbe8fc01f2afa))

## [v1.0.0](https://github.com/argonprotocol/mainchain/compare/v0.0.27...v1.0.0) (2025-01-15)

### Features

* hardcode cpi
([934a85a](https://github.com/argonprotocol/mainchain/commit/934a85ae4418aaa58b1df9adff6e71065948e22c))

### Fixes

* **oracle:** handle us cpi resp annual in latest
([0597b56](https://github.com/argonprotocol/mainchain/commit/0597b56c8f5dca6b18c32021ea5a263fa507e260))

### [v0.0.27](https://github.com/argonprotocol/mainchain/compare/v0.0.26...v0.0.27) (2025-01-14)

#### Fixes

* **node:** prom metrics wrong
([dd40341](https://github.com/argonprotocol/mainchain/commit/dd40341290d2ac1fd546fb9227a2138c57adb271))
* **seal_spec:** trim to 80th pctl of block times
([4c3458d](https://github.com/argonprotocol/mainchain/commit/4c3458da6ab4b402892507639be246206e6f5d8b))

### [v0.0.26](https://github.com/argonprotocol/mainchain/compare/v0.0.25...v0.0.26) (2025-01-13)

#### Features

* **mint:** spread out new mint over hour
([31d3a94](https://github.com/argonprotocol/mainchain/commit/31d3a9466278e491445c0aab515fab2cfab88e50))

#### Fixes

* **oracle:** default to target price if not found
([a0678fb](https://github.com/argonprotocol/mainchain/commit/a0678fba4fc9626d08f8bb98f06c007bb7fe4c2d))
* update metadata
([c5273ad](https://github.com/argonprotocol/mainchain/commit/c5273ad9bf1c623c8be770774d68186a0dac7fbf))
* **node:** memory leak for non-authority
([07729f8](https://github.com/argonprotocol/mainchain/commit/07729f82f7509fc8e5449aebebaa1e4360d39014))
* **consensus:** retain audits until finalized
([0ff4621](https://github.com/argonprotocol/mainchain/commit/0ff462170ca1bbe12e7df740195b298256c3f2d9))
* **node:** back off solving when max blocks
([2d4d167](https://github.com/argonprotocol/mainchain/commit/2d4d167d0d5c0b742533765374dd3a3c4dd3f5e2))
* **mining_slot:** cap ownership max amount at 80%
([15387e1](https://github.com/argonprotocol/mainchain/commit/15387e1e20e3ce2c42caacffcf32d7a3cabd2045))
* **node:** prometheus metrics for own blocks
([0528f5b](https://github.com/argonprotocol/mainchain/commit/0528f5be391046c130b3fec23ac24296e5770ade))

### [v0.0.25](https://github.com/argonprotocol/mainchain/compare/v0.0.24...v0.0.25) (2025-01-06)

#### Features

* **runtime:** reduce bond amount to 100 milligons
([6d041bb](https://github.com/argonprotocol/mainchain/commit/6d041bbb8eb83ea778d5bcf384d4bbf602da44ec))
* **oracle:** move cpi to env var
([68828c6](https://github.com/argonprotocol/mainchain/commit/68828c66f71bd5d873272109c893a63f8d306680))
* restore metrics
([7775622](https://github.com/argonprotocol/mainchain/commit/77756220d153a8fb1701014a804a384e6a3d6321))
* **node:** add earnings metrics
([7f7dc1e](https://github.com/argonprotocol/mainchain/commit/7f7dc1e4f3faab0b3ef7881bc912a4628b14b3f5))

#### Fixes

* **node:** reduce cpu spike for node
([c8f0322](https://github.com/argonprotocol/mainchain/commit/c8f03225f1269b5dcba0f8e5a95ddb87fd5b4737))
* **ticks:** max 5 blocks per tick
([0e43dbb](https://github.com/argonprotocol/mainchain/commit/0e43dbbed467d1978f4aba969c4b859b60377aae))
* **oracle:** lint for us cpi
([5f77b8a](https://github.com/argonprotocol/mainchain/commit/5f77b8ac887464c35a7de72e9d307f2a584b7cfe))
* naming tweak
([68d79fc](https://github.com/argonprotocol/mainchain/commit/68d79fc0e477d71d97aec4349bdc131fa13e4953))
* **bitcoin:** cli outputting hex xpub
([c5deaa9](https://github.com/argonprotocol/mainchain/commit/c5deaa933213b13b323e83f2d595e108fdf8b515))
* **node:** smarter wait for imported blocks
([0cbf2ba](https://github.com/argonprotocol/mainchain/commit/0cbf2ba45620212dc59d5900b782d321d8a45bcc))
* **mining:** starts slots after ticks vs blocks
([ff4428f](https://github.com/argonprotocol/mainchain/commit/ff4428f53acdf0735121492cd2a6a810d75db8e6))

### [v0.0.24](https://github.com/argonprotocol/mainchain/compare/v0.0.23...v0.0.24) (2024-12-19)

#### Fixes

* **node:** don’t download all notebooks on bootup
([014adc7](https://github.com/argonprotocol/mainchain/commit/014adc734e6bd7013dbe13acb5ee7de9029290f4))

### [v0.0.23](https://github.com/argonprotocol/mainchain/compare/v0.0.22...v0.0.23) (2024-12-19)

#### Features

* **node:** add prometheus metrics
([2d0d701](https://github.com/argonprotocol/mainchain/commit/2d0d7017c485a7dd8c1b3f0bb7b234323b9d4074))

#### Fixes

* **node:** reduce looping for notary_client
([b34f734](https://github.com/argonprotocol/mainchain/commit/b34f73417ddafbcd314f1669c843ed370addb3a6))
* **node:** notaries not dialed
([825965c](https://github.com/argonprotocol/mainchain/commit/825965c57ec58e730dea56a2ad833f3733a6121b))

### [v0.0.22](https://github.com/argonprotocol/mainchain/compare/v0.0.21...v0.0.22) (2024-12-16)

#### Features

* **notary:** archive hosts
([5df12d0](https://github.com/argonprotocol/mainchain/commit/5df12d0d31a8944c8be51db67e772c4ff299b143))

#### Fixes

* **localchain:** gh actions openssl build issues
([ea1186d](https://github.com/argonprotocol/mainchain/commit/ea1186d2f5d2e34963000bc1a88a09073e4d8468))
* **runtime:** reduce compute block time target
([27d6b69](https://github.com/argonprotocol/mainchain/commit/27d6b698ead28894376929d550a84b24be278cd2))
* **notary:** handle disconnecting rpc node
([9175116](https://github.com/argonprotocol/mainchain/commit/91751162b80446eaad544c2c52993588529c0e77))
* **node:** reconnect to notary to verify blocks
([a8f2383](https://github.com/argonprotocol/mainchain/commit/a8f23836ec947d7b4af46b236e8443bb8d2e0d93))

### [v0.0.21](https://github.com/argonprotocol/mainchain/compare/v0.0.20...v0.0.21) (2024-12-07)

#### Fixes

* **notary:** handle blocks re-downloaded
([359cbbb](https://github.com/argonprotocol/mainchain/commit/359cbbbdcfe9ff74f39852348cb6b43364f21a0f))

### [v0.0.20](https://github.com/argonprotocol/mainchain/compare/v0.0.19...v0.0.20) (2024-12-06)

#### Fixes

* **localchain:** improve lock hold durations
([025cbe4](https://github.com/argonprotocol/mainchain/commit/025cbe4aa6aa3606ad9e181c5da3879e0455bded))

### [v0.0.19](https://github.com/argonprotocol/mainchain/compare/v0.0.18...v0.0.19) (2024-12-05)

#### Fixes

* notary public key wrong in testnet
([8f20c4d](https://github.com/argonprotocol/mainchain/commit/8f20c4d2209d1ef7fc2ef10cdbc10ba23b2bb5ea))

### [v0.0.18](https://github.com/argonprotocol/mainchain/compare/v0.0.17...v0.0.18) (2024-12-05)

#### Features

* **oracle:** register keys
([958f3e1](https://github.com/argonprotocol/mainchain/commit/958f3e1332ceb6126796ebe5959002d4e8c595e0))
* **client:** add a wage protector
([c2bba70](https://github.com/argonprotocol/mainchain/commit/c2bba7038005251280a15f21829577359853d955))
* **mint:** allow bitcoin mint at cpi=0
([a4d7105](https://github.com/argonprotocol/mainchain/commit/a4d71058edae0a51ec358593a317b932de28216c))
* **node:** activate compute sooner in bootstrap
([828f283](https://github.com/argonprotocol/mainchain/commit/828f283a09570f62e34836bc35a55e58675dc3d1))
* **runtime:** temporarily disable grandpa w slots
([b01d5a0](https://github.com/argonprotocol/mainchain/commit/b01d5a0ba53394b5bc3da7fe3d663b6ced3a314d))
* **mint:** disable blocking mint if no reg miners
([27b3049](https://github.com/argonprotocol/mainchain/commit/27b3049bf6ee777f5a7c2da18616a3730430834a))
* **node:** change finalization to match voting
([aad495a](https://github.com/argonprotocol/mainchain/commit/aad495aae91f25b82eb10ff154a8e55e4fe6a5ac))
* **node:** remove compute notebook block sort
([e087392](https://github.com/argonprotocol/mainchain/commit/e08739228cad43b071b1d2181de0cb3197ae12c5))
* **mint:** return early if no registered miners
([02f259a](https://github.com/argonprotocol/mainchain/commit/02f259abcb0f34d0eea0698de18c57e91b795c12))
* **chain_transfer:** bridge scripts
([de5f351](https://github.com/argonprotocol/mainchain/commit/de5f351c9253de09c5be939f5ca6d830089d72a1))
* uniswap oracle for usdc prices
([a5e24e6](https://github.com/argonprotocol/mainchain/commit/a5e24e611ce45d874d017c0f038eb3d426ac02dc))
* **chain_transfer:** add ability to pause bridge
([3cfd210](https://github.com/argonprotocol/mainchain/commit/3cfd21014038a476fc2b610d187445cd6e643252))
* **runtime:** add a canary runtime
([1eb7a61](https://github.com/argonprotocol/mainchain/commit/1eb7a61e25183d29bef294d3fab99c8d842ff66c))
* **node:** add grandpa rpc
([c56c427](https://github.com/argonprotocol/mainchain/commit/c56c4272ec8253dafa2d0c2355c1c671fdf82bdd))
* change decimals to 6
([f8277eb](https://github.com/argonprotocol/mainchain/commit/f8277ebe93451b523eea93b688f00a1a160a6654))
* convert ticks to use unix epoch
([36d230e](https://github.com/argonprotocol/mainchain/commit/36d230e0f18e631a92da0e9b1b466028f02cde13))
* **runtime:** integrate hyperbridge to evm
([e5b8d35](https://github.com/argonprotocol/mainchain/commit/e5b8d3587b5ba285c96470a628f16fc1b1fde5f5))
* **node:** get vote block author from runtime
([ffee3b6](https://github.com/argonprotocol/mainchain/commit/ffee3b6584da349e72f2b9c99d17528f7bcefb01))
* **node:** add typing to genesis specs
([12fbef5](https://github.com/argonprotocol/mainchain/commit/12fbef5d007c692e25a6ff702fc7c091cc17fb4b))
* **runtime:** lower minimum vote start
([d7bfbab](https://github.com/argonprotocol/mainchain/commit/d7bfbab847742bf55db866fca01b2329f3e8c1f0))

#### Fixes

* build
([7628e02](https://github.com/argonprotocol/mainchain/commit/7628e02d9566eb03e019bd23d897fe7fdd1d5a31))
* tests timing out
([2801c78](https://github.com/argonprotocol/mainchain/commit/2801c78db1e6b34469c985757a34adfd64f2ea81))
* **node:** set initial miners to 100
([7153407](https://github.com/argonprotocol/mainchain/commit/71534073af4b7e7a2be7560303babda19e1706b9))
* **node:** pin blocks before broadcasting
([c29939f](https://github.com/argonprotocol/mainchain/commit/c29939faf83b8b4546a959d1a22486a3163e12d8))
* **block_rewards:** start with smaller rewards
([237971a](https://github.com/argonprotocol/mainchain/commit/237971a211fac9e770a7e11b1d1cabb4ad789554))
* **mint:** remove unlocked bitcoin from total
([2bcd738](https://github.com/argonprotocol/mainchain/commit/2bcd7380447bfa55f0da28181a3b465974bfa803))
* **node:** default block votes
([4c5f52d](https://github.com/argonprotocol/mainchain/commit/4c5f52d9a73d5de4d3b53a93b9d5d672c1933582))
* **e2e:** fix with minting now only to slots
([938efff](https://github.com/argonprotocol/mainchain/commit/938efff12b97fd7469cd8705016b3f94f30ed335))
* **node:** must audit notebooks in full client
([0560091](https://github.com/argonprotocol/mainchain/commit/056009137b219e71d85b61711eda4bb1caf3758f))
* **utxos:** check parent block for inherent reqt
([c7dd39a](https://github.com/argonprotocol/mainchain/commit/c7dd39a4ed3a933755082690e078909822f85a62))
* **price_index:** default argon ration to 1 if na
([a4a59b3](https://github.com/argonprotocol/mainchain/commit/a4a59b333bf03e24fb0a8808cb17e81c388b2996))
* **mining_slot:** remove miner zero
([52f33f1](https://github.com/argonprotocol/mainchain/commit/52f33f10b04b2314e49257e749aebf4ac2096de5))
* **mining_slot:** floor bids at min account bal
([ea6dd33](https://github.com/argonprotocol/mainchain/commit/ea6dd3384bbc1e768dca0ff703039b1c57c81fdb))
* **localchain:** vote with minimum amount
([1c3e371](https://github.com/argonprotocol/mainchain/commit/1c3e371e7a87cdd112d79192e973df6c44cfcf90))
* **node:** bug in import logic
([39f819f](https://github.com/argonprotocol/mainchain/commit/39f819f277bc03d465725b743571add01bcaffff))
* **node:** use full spectrum of u256 for nonce
([61dd7da](https://github.com/argonprotocol/mainchain/commit/61dd7da694ba10889aa8b1cd6c6bb48963b380f2))
* **block_seal:** sign full block
([e73cfc9](https://github.com/argonprotocol/mainchain/commit/e73cfc965b91a161bdf67b79e872294bafdb5d00))

### [v0.0.17](https://github.com/argonprotocol/mainchain/compare/v0.0.16...v0.0.17) (2024-10-25)

#### Fixes

* **node:** notary can’t catch up
([130990f](https://github.com/argonprotocol/mainchain/commit/130990f1c550cff872644fa38cf4c03352109ef3))

### [v0.0.16](https://github.com/argonprotocol/mainchain/compare/v0.0.15...v0.0.16) (2024-10-25)

#### Fixes

* rewards should be for notebook tick
([60a5b63](https://github.com/argonprotocol/mainchain/commit/60a5b63b1a28a750f49e43e16b889ee57174eced))

### [v0.0.15](https://github.com/argonprotocol/mainchain/compare/v0.0.14...v0.0.15) (2024-10-24)

#### Features

* **node:** check for blocks when importing
([0a4e567](https://github.com/argonprotocol/mainchain/commit/0a4e567bc8800b564660862fc513356f27f7aaf1))
* **notary:** stop apis if audit fails
([5787461](https://github.com/argonprotocol/mainchain/commit/57874612671dc6f4f178438a86653592d6fa0bee))
* **node:** async notebook processing
([b0482e1](https://github.com/argonprotocol/mainchain/commit/b0482e10bff8dea01e3257d7f686095f036a977e))
* **notebook:** allow a notary to recover
([e1246d5](https://github.com/argonprotocol/mainchain/commit/e1246d5c61fd4e1397bd65b4b5e173455098acd0))
* **localchain:** improve backtrace logging
([9f60056](https://github.com/argonprotocol/mainchain/commit/9f60056de03823a9a88ccb542021cbd883e55b77))

#### Fixes

* release overwrite protector
([3c2a037](https://github.com/argonprotocol/mainchain/commit/3c2a037071ce90cd69be8cecacdd07e65b0a9798))
* llvm 19.1.2 broke build on mac
([5f22086](https://github.com/argonprotocol/mainchain/commit/5f22086ffa71902ec243d030597a9c6377a91f3f))
* **ticks:** only allow a single block per tick
([cdf295a](https://github.com/argonprotocol/mainchain/commit/cdf295aae082adae7f72deb4ddc9517b48e9ccbd))

### [v0.0.14](https://github.com/argonprotocol/mainchain/compare/v0.0.13...v0.0.14) (2024-10-10)

#### Fixes

* missing unwrap
([7183915](https://github.com/argonprotocol/mainchain/commit/71839151e4f9969f2b9c0e2e32d417a79941f2e1))
* **localchain:** holding mainchain locks too long
([7d0eb9d](https://github.com/argonprotocol/mainchain/commit/7d0eb9d07e3489fc694933c567bd780c6e08d1b0))
* **localchain:** updating wrong mainchain transfer
([4d9bef3](https://github.com/argonprotocol/mainchain/commit/4d9bef34bc847ccc0739ad854ecc1eeebd4f86b6))

### [v0.0.13](https://github.com/argonprotocol/mainchain/compare/v0.0.12...v0.0.13) (2024-10-09)

#### Fixes

* **localchain:** holding mainchain locks too long
([c07cbbb](https://github.com/argonprotocol/mainchain/commit/c07cbbb5a9c0f7774370cfa6e0adc5fbf29e7e28))
* **localchain:** updating wrong mainchain transfer
([7a7e31c](https://github.com/argonprotocol/mainchain/commit/7a7e31c6726aaecbc8a9dee459efd219dee648de))

### [v0.0.12](https://github.com/argonprotocol/mainchain/compare/v0.0.11...v0.0.12) (2024-10-08)

#### Fixes

* **node:** import missing notebooks on verify
([ba7f86f](https://github.com/argonprotocol/mainchain/commit/ba7f86fdeb646c6db350c60cd57e6a3bc0ff3cb9))
* publish task
([67d60f6](https://github.com/argonprotocol/mainchain/commit/67d60f6ff1787a982c475d7d815657b8bce3312f))

### [v0.0.11](https://github.com/argonprotocol/mainchain/compare/v0.0.10...v0.0.11) (2024-10-07)

#### Fixes

* change format of releasing
([0e0bdcd](https://github.com/argonprotocol/mainchain/commit/0e0bdcdd2528985ce65f3ea69c212368f72e4021))

### [v0.0.10](https://github.com/argonprotocol/mainchain/compare/v0.0.9...v0.0.10) (2024-10-07)

#### Features

* **localchain:** retry votes
([393fd80](https://github.com/argonprotocol/mainchain/commit/393fd804d2d033a212251f1111bf6bdf1d2dde1d))

#### Fixes

* **localchain:** require a vote to include a tick
([996d153](https://github.com/argonprotocol/mainchain/commit/996d153e147ffa50ec151c79fe1ffd3ed6451b2e))
* **node:** fix stalling of notebook auditing
([95e3f37](https://github.com/argonprotocol/mainchain/commit/95e3f3778de256ef79d4eb652b6b3b0265f4f0d2))
* **localchain:** simplify balance_sync
([8b337ab](https://github.com/argonprotocol/mainchain/commit/8b337ab1ed774a970936bcc17e1a6b54e9dd15c4))

### [v0.0.9](https://github.com/argonprotocol/mainchain/compare/v0.0.8...v0.0.9) (2024-10-01)

#### Features

* integrate keys into mining slots
([662bdd6](https://github.com/argonprotocol/mainchain/commit/662bdd61963c87147ec6f1de6dc3d8662c980dd7))

#### Fixes

* **localchain:** always create block votes now
([c746a55](https://github.com/argonprotocol/mainchain/commit/c746a55be8a0db6d3132ec48d0642cf59e62e457))
* don’t log 0 argon rewards
([3a4bfab](https://github.com/argonprotocol/mainchain/commit/3a4bfab8cb296b85da0543d577a2a33e85b83b54))

### [v0.0.8](https://github.com/argonprotocol/mainchain/compare/v0.0.7...v0.0.8) (2024-09-23)

#### Fixes

* **notary:** sqlx error
([02848ff](https://github.com/argonprotocol/mainchain/commit/02848ff4f088345cb0d46b349ee1fdeff9be6399))

### [v0.0.7](https://github.com/argonprotocol/mainchain/compare/v0.0.6...v0.0.7) (2024-09-23)

#### Features

* lock localchain and mainchain to chainId/gen
([2647511](https://github.com/argonprotocol/mainchain/commit/2647511598583e17d6c61b1ad5d515341d017caa))

### [v0.0.6](https://github.com/argonprotocol/mainchain/compare/v0.0.5...v0.0.6) (2024-09-22)

#### Fixes

* broken transaction order from refactor
([c05160f](https://github.com/argonprotocol/mainchain/commit/c05160f3b2f4e07348d789750050183f4cee33be))

### [v0.0.5](https://github.com/argonprotocol/mainchain/compare/v0.0.4...v0.0.5) (2024-09-21)

#### Fixes

* don’t require data domain for votes
([714e3b0](https://github.com/argonprotocol/mainchain/commit/714e3b045c3e2bbe448f88d0ceaa976a54016094))

### [v0.0.4](https://github.com/argonprotocol/mainchain/compare/v0.0.3...v0.0.4) (2024-09-06)

#### Features

* **bitcoin:** cli commands to store vault xpriv
([fd1694b](https://github.com/argonprotocol/mainchain/commit/fd1694b3db0e5ecbbb7c427054b6e964bca8ea17))
* generate changelogs
([5139ca0](https://github.com/argonprotocol/mainchain/commit/5139ca0c62f2f18772c78c39d24a828d4052c827))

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
* check in a testnet.json for stable genesis
([a1fb7b9](https://github.com/argonprotocol/mainchain/commit/a1fb7b9969c01f2fcc50ed59211791708ae7bcc7))
* force node to correct bitcoin network
([82c9c26](https://github.com/argonprotocol/mainchain/commit/82c9c2690ebf7308fb8bc4fc50ecacefc4ab99cb))
* **bitcoin:** allow anyone to pay fee
([7d81e9a](https://github.com/argonprotocol/mainchain/commit/7d81e9a741d23983325aef36a99fac36aac6b337))
* **localchain:** add a cli for transactions
([2e4360c](https://github.com/argonprotocol/mainchain/commit/2e4360cf5b347b31eb55f05a8b27cceb1d2afa30))
* **bitcoin/cli:** cli for managing bitcoin
([a582fae](https://github.com/argonprotocol/mainchain/commit/a582fae78e3b2f7a4df1cb21cb51048d8233d358))
* **bitcoin:** restrict addresses to network
([fa5f2ac](https://github.com/argonprotocol/mainchain/commit/fa5f2ac53fe1909eef7dbe6b31bc6710731c7475))
* **vault:** convert to xpub keys
([5e7c06c](https://github.com/argonprotocol/mainchain/commit/5e7c06cb62fe5296af64bcbe7bba11aafe2969ac))
* **vaults:** check bitcoin cosign sig
([508b517](https://github.com/argonprotocol/mainchain/commit/508b517ee97510477f17d43bffd1c6307b6c180a))
* **vaults:** allow changing vault terms
([ad42e55](https://github.com/argonprotocol/mainchain/commit/ad42e55f8e43b7910bd750e17e52f1e32bfeec5e))
* **oracle:** add ability to run oracles
([8b6dab8](https://github.com/argonprotocol/mainchain/commit/8b6dab81cbcaaf0909aa224c97f3317573fe6325))
* **vaults:** allow vault to issue profit sharing
([6905a7f](https://github.com/argonprotocol/mainchain/commit/6905a7f02968cbae9889f278b026919f4c4c7b9f))
* **mining_slot:** adjust shares by target bids
([9df3acb](https://github.com/argonprotocol/mainchain/commit/9df3acb6139abc784531c86dc5c895670911a2bf))
* **mining_slot:** allow bidding to start at block
([c352e62](https://github.com/argonprotocol/mainchain/commit/c352e62e35e5f1445796bbea249aeaca3e2487c6))
* **mining_slot:** close bidding with seal as vrf
([54adbea](https://github.com/argonprotocol/mainchain/commit/54adbea308d71d2ecfea3bc7c72a6348aba37557))
* **notary:** allow notaries to have names
([06e5abd](https://github.com/argonprotocol/mainchain/commit/06e5abd59b1932bce1735429fbbe5a6c7b40e60d))
* **localchain:** add delegated escrow signing
([7602274](https://github.com/argonprotocol/mainchain/commit/7602274555708cfca10ee839a5690677a66ab4f3))
* add multisig pallet
([bb29ded](https://github.com/argonprotocol/mainchain/commit/bb29ded5d4ce51c2e33894debd36b972e5df0bdd))
* asic resistent mining using randomx
([945a48b](https://github.com/argonprotocol/mainchain/commit/945a48b824405fafe366e39695186d4029e4bcbc))
* mining and bitcoin bonds
([9a2e67b](https://github.com/argonprotocol/mainchain/commit/9a2e67bb2416761f6fe1b867c78e027b81b9ecf6))
* bitcoin minting
([8444d04](https://github.com/argonprotocol/mainchain/commit/8444d046b2527b61dfbf0dfa0f41d3499ceceac8))
* bitcoin minting
([8d7bee7](https://github.com/argonprotocol/mainchain/commit/8d7bee7f95a2a0da69635169eab97c409b3a80da))
* **github:** add sccache and mold
([b9b97ba](https://github.com/argonprotocol/mainchain/commit/b9b97ba1df413f380f85f9e819551ca19d85bd77))
* **localchain:** current buying power - 2020 cpi
([0ebd5c2](https://github.com/argonprotocol/mainchain/commit/0ebd5c2f94b33b638f4454ad82ce97c4905a8168))
* **localchain:** add uniffi bindings for ios
([cd156ec](https://github.com/argonprotocol/mainchain/commit/cd156ecd746e06bcefcd54033992a058fa8d59fd))
* ability to set genesis notaries
([f3279a8](https://github.com/argonprotocol/mainchain/commit/f3279a8232d32d97610c8492e9ca212d3ca4a26f))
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
* remove signature from votes
([945b00e](https://github.com/argonprotocol/mainchain/commit/945b00e67ea80009666c41558bd86583be121c40))
* data domains as strings + parsing
([2da520c](https://github.com/argonprotocol/mainchain/commit/2da520c4e02184c0d5e9e85dccf7dc56658f0660))
* add preferred notary id to zone record
([1d0a483](https://github.com/argonprotocol/mainchain/commit/1d0a483d51fdfefbd6d0d5f8ecadb3e31586928c))
* localchain
([3793d5c](https://github.com/argonprotocol/mainchain/commit/3793d5c8d80fe1cc5535e0d55d52615e3b19d71e))
* add tracking for ulixee transfers
([699b2df](https://github.com/argonprotocol/mainchain/commit/699b2dfdaea219ab0e15710ac016b7143b585235))
* data domains
([ae806de](https://github.com/argonprotocol/mainchain/commit/ae806de7b1ce3a4af847ebb65cbe879a9b528cca))
* merge primitives libraries
([03d3152](https://github.com/argonprotocol/mainchain/commit/03d3152076a089294f537d4842bbed32b4d70677))
* **node:** change how votes are collected
([354a796](https://github.com/argonprotocol/mainchain/commit/354a796d86e30d8be4b088a48570b4aac19fc9f7))
* **node:** version 2 of compute
([12d80fc](https://github.com/argonprotocol/mainchain/commit/12d80fc371262d0d6ceef4f1d0c99f09e2f79721))
* **notary:** notebook best nonces flow v2
([101e3a6](https://github.com/argonprotocol/mainchain/commit/101e3a6b85dcc652c986c9df74b6633f5a694e53))
* **localchain:** burn tax amount from mainchain
([2cb5e17](https://github.com/argonprotocol/mainchain/commit/2cb5e178eecf826a0d4b8e0e2e11e077eb747651))
* **notary:** add channel locks and tax
([fdeee4f](https://github.com/argonprotocol/mainchain/commit/fdeee4fdb436c76bf84195d80c11a42b955965d2))
* integration test for notary
([1430df9](https://github.com/argonprotocol/mainchain/commit/1430df90e06fbdbc1f89d62713d2e50f3a25a002))
* **notary:** add mainchain audit
([ec020bd](https://github.com/argonprotocol/mainchain/commit/ec020bd19eed2435a00db36f7df03dbe88b08854))
* **localchain_relay:** store notary hash+changes
([e6157a7](https://github.com/argonprotocol/mainchain/commit/e6157a7bed7561f80cb13bb726c97136e36a0e78))
* **notary:** transfers between chains
([c9cb14b](https://github.com/argonprotocol/mainchain/commit/c9cb14b086a281051a19139fdf86e249e099ee6c))
* **runtime:** add tx-pause feature
([acecec8](https://github.com/argonprotocol/mainchain/commit/acecec830f6d7907e8830aed51093684eeb8ac5d))
* **cohorts:** add a zero miner for fallback
([e2bce57](https://github.com/argonprotocol/mainchain/commit/e2bce57c6e80a0265c436d27637ed072580bf323))
* **block_seal:** allow sudo config of block seal
([7b38c59](https://github.com/argonprotocol/mainchain/commit/7b38c5929b4a405babf9b080b24669f7251f93de))
* **runtime:** add fast block closing option
([11a11d3](https://github.com/argonprotocol/mainchain/commit/11a11d3568313ba364f9801573555ae5b2809c3e))
* allow multiple rpc and notary hosts
([a6b49a5](https://github.com/argonprotocol/mainchain/commit/a6b49a5a2b5399d412d91b0b29f082761c0e164b))
* **node:** configurable miner threads
([c561480](https://github.com/argonprotocol/mainchain/commit/c5614809a8149f717e81edbb389544f3f7282517))
* **pallet:** localchain relay
([a6e5572](https://github.com/argonprotocol/mainchain/commit/a6e5572a328d80e87663d2572d9c7dcf998a1371))
* bond pallet
([d31e621](https://github.com/argonprotocol/mainchain/commit/d31e6215d777ccc597ad0a6c744a050c4b8c1e4f))
* add tax block seal
([6e29972](https://github.com/argonprotocol/mainchain/commit/6e29972602b386902c6a411b2425baf135537e43))
* add block author and give fees to author
([4977c93](https://github.com/argonprotocol/mainchain/commit/4977c931156a0e1e701da77a30606fd58f8c45ab))
* ulixee balances separate from argons
([c19fe03](https://github.com/argonprotocol/mainchain/commit/c19fe0334c02aa5403bde98909e719cf7ca36c47))
* initial replacement of consesnsus with pow
([25b2abd](https://github.com/argonprotocol/mainchain/commit/25b2abda82529e2c9728c7f3fd31e18f6425299f))

#### Fixes

* save cpi state for reboots
([d87307d](https://github.com/argonprotocol/mainchain/commit/d87307db00df9ae48f1b9c45161c0fb78119be11))
* adjust testnet difficulty down
([6654749](https://github.com/argonprotocol/mainchain/commit/6654749b3dd9d53eb777ce4ba7f993a878f25c79))
* **ghactions:** clear space on check linux
([7d318a9](https://github.com/argonprotocol/mainchain/commit/7d318a9aff9dc2d19749333002114dfd6b052c4b))
* **napi:** do anything to fix napi build
([ca3b16f](https://github.com/argonprotocol/mainchain/commit/ca3b16fd2989412ea782374dc4299158c8c73c85))
* **notary:** add typed errors
([e0ce8e7](https://github.com/argonprotocol/mainchain/commit/e0ce8e7761ffb202de71a9b07d5497c297809fd0))
* docker builds
([b49faf3](https://github.com/argonprotocol/mainchain/commit/b49faf36e0a8b969a469552d83333c7a5368792e))
* github actions build
([c8b2b88](https://github.com/argonprotocol/mainchain/commit/c8b2b884f9dfa90c1171dd3325d0cb60d4ea0eb8))
* github builds
([ea6e6d8](https://github.com/argonprotocol/mainchain/commit/ea6e6d829a369d81f6d9997d68e778aeef81a603))
* **vault:** require hardened xpub
([52d11ad](https://github.com/argonprotocol/mainchain/commit/52d11ad98f3a1c318aa59b2c6fc9822155271d73))
* **oracle:** nonces overlapping
([d0ddfdd](https://github.com/argonprotocol/mainchain/commit/d0ddfddd791cdffde77814a4d0dc9df87fee3018))
* **napi:** strip linux bindings
([33d824f](https://github.com/argonprotocol/mainchain/commit/33d824f8a125217c250162211b179a979e04df21))
* **e2e:** end to end test fixes
([e013a2d](https://github.com/argonprotocol/mainchain/commit/e013a2ddfb94cbd16733607f683d7c4dbb830d53))
* **github:** make run id configurable
([1bf35ae](https://github.com/argonprotocol/mainchain/commit/1bf35aec8ff0ee757f87aca7bd8eeea46cf612ae))
* **github:** test adding a new job for e2e
([28514a0](https://github.com/argonprotocol/mainchain/commit/28514a0a9e3c53fb3ee8fd51a8bddced38f95242))
* **github:** try to run tests in band
([5c208c2](https://github.com/argonprotocol/mainchain/commit/5c208c2865b23429c4250e0c79541fec2080b344))
* **ci:** try running js tests in band
([f8edca6](https://github.com/argonprotocol/mainchain/commit/f8edca68984bd46bea11b794f9515e8884ad98b4))
* js test ports
([c28c242](https://github.com/argonprotocol/mainchain/commit/c28c242e40a3a686e49f600f751c8897b1cc0fd6))
* **docker:** docker image needs python + security
([3931bea](https://github.com/argonprotocol/mainchain/commit/3931bead00cbb896ac749f957154638f823bea7f))
* **notebook:** do not halt if bad notebook data
([633b503](https://github.com/argonprotocol/mainchain/commit/633b503a36a4a613758f5ee460b711431ce3c40a))
* **vaults:** convert min fees to base + prorata
([a77dc87](https://github.com/argonprotocol/mainchain/commit/a77dc8717a589201d4ada599f66c24bbaf781b59))
* **node:** submit any stronger seals
([9459bd2](https://github.com/argonprotocol/mainchain/commit/9459bd28230c39fdf28ecb9c0c9045da23b6d750))
* **notary:** add signature message prefixes
([87a84d5](https://github.com/argonprotocol/mainchain/commit/87a84d5522b9cc6a2af0f4a7455f01758a0a0e38))
* use fixed u128 for prices and rates
([4708dbe](https://github.com/argonprotocol/mainchain/commit/4708dbe2e370788314e1c630cdceabe942958bea))
* build napi actions
([97ff17a](https://github.com/argonprotocol/mainchain/commit/97ff17a1fdcd944553b09eb781f35324394b11b3))
* use transfer ids for tx -> localchain
([6982aaf](https://github.com/argonprotocol/mainchain/commit/6982aaf9934c9a40c607ba3f1bfbb38d627a9873))
* allow js tests to run in docker
([653761e](https://github.com/argonprotocol/mainchain/commit/653761e96770087d1d3a86c91afdae89130a5e45))
* revert napi 3
([2320cf0](https://github.com/argonprotocol/mainchain/commit/2320cf097945fe126512169757f797d6ba173415))
* build docker
([0d7bdcb](https://github.com/argonprotocol/mainchain/commit/0d7bdcb66c16a5b8bd6aa95a2653b2968edf4ed1))
* github actions
([f674c6b](https://github.com/argonprotocol/mainchain/commit/f674c6b464f6abf621d2841e2cf6d2478fae4549))
* **node:** retrieve missing notebooks
([c8a094e](https://github.com/argonprotocol/mainchain/commit/c8a094e953df3896df5151d605eb0b0f66b10d95))
* **localchain:** js test broken
([fc5d979](https://github.com/argonprotocol/mainchain/commit/fc5d979f7694f9d9a57ca2321b429a5a5adf4217))
* convert data domain to hash in network
([94417a5](https://github.com/argonprotocol/mainchain/commit/94417a5df5cabcefda1a1e8e2d55afc9f89f5984))
* **localchain_relay:** convert to shared notary pr
([c37b549](https://github.com/argonprotocol/mainchain/commit/c37b54951d2f11105ee7377a48bb589cd55d993d))
* **notary:** preserve old notary keys
([4ba062c](https://github.com/argonprotocol/mainchain/commit/4ba062c6d3fa19009bb650ae47991512c10e2332))

import {
  type ArgonClient,
  buildGatewayActivityStorageProofs,
  captureGatewayActivityStorageProofs,
  discoverMissingGatewayActivityLocators,
  decodeAddress,
  dispatchErrorToString,
  EvmContracts,
  FIXED_U128_DECIMALS,
  getLatestArgonFinalizedExecutionHeader,
  getEthereumBeaconSyncBootstrapTx,
  hexToU8a,
  Keyring,
  type KeyringPair,
  PERMILL_DECIMALS,
  type SubmittableExtrinsic,
  toFixedNumber,
  U8aFixed,
  Vec,
} from '@argonprotocol/mainchain';
import { privateKeyToAccount } from 'viem/accounts';
import {
  createPublicClient,
  createWalletClient,
  defineChain,
  encodeFunctionData,
  type Hex,
  http,
  toHex,
} from 'viem';
import { getReadyEthereumGatewayUpdates } from './EthereumGatewayQueue';
import {
  mineLaterExecutionAnchorReceipt,
  signGatewayPermit,
  syncEthereumVerifierUntilAnchorCovers,
  toArgonKeccakSignature,
  waitForExecutionReceipt,
  waitForFinalizedBeaconExecutionAtOrAbove,
} from './EthereumE2eUtils';
import TestEthereum from './TestEthereum';
import TestMainchain from './TestMainchain';
import { submitTx } from './submitTx';

const { argonTokenAbi, mintingGatewayAbi, MINTING_GATEWAY_RUNTIME_TO_ERC20_SCALE } = EvmContracts;
const MINIMAL_BOOTSTRAP_FINALIZED_SLOT = 64n;

type DeployerAccount = ReturnType<typeof privateKeyToAccount>;
type EthereumChain = ReturnType<typeof defineChain>;
type EthereumPublicClient = Pick<
  ReturnType<typeof createPublicClient>,
  'getBalance' | 'getBlock' | 'getBlockNumber' | 'readContract' | 'estimateGas'
>;
type EthereumWalletClient = {
  sendTransaction: (...args: any[]) => Promise<Hex>;
  writeContract: (...args: any[]) => Promise<Hex>;
};
type GatewayDeployment = Awaited<ReturnType<TestEthereum['deployMintingGatewayFixture']>>;
type RuntimeSetupMode =
  | {
      kind: 'inbound-only';
    }
  | {
      kind: 'outbound';
      activationPricing: {
        activationGasCost: bigint | number;
        signatureGasCost: bigint | number;
        estimatedWeiPerGas: bigint | number;
        estimatedMicrogonsPerEth: bigint | number;
      };
      minimumMintingAuthorityValue?: bigint;
    };

export class EthereumProofE2eHarness {
  public readonly sudoSigner = new Keyring({ type: 'sr25519' }).createFromUri('//Alice');
  public readonly deployer: DeployerAccount;
  public readonly chain: EthereumChain;
  public readonly publicClient: EthereumPublicClient;
  public readonly walletClient: EthereumWalletClient;
  public readonly mainchainClient: ArgonClient;
  public readonly proofRelayer: KeyringPair;

  private constructor(
    public readonly ethereum: TestEthereum,
    public readonly endpoints: Awaited<ReturnType<TestEthereum['launch']>>,
    public readonly mainchain: TestMainchain,
    mainchainClient: ArgonClient,
    deployerPrivateKey: Hex,
    proofRelayerUri: string,
  ) {
    this.mainchainClient = mainchainClient;
    this.deployer = privateKeyToAccount(deployerPrivateKey);
    this.chain = defineChain({
      id: Number.parseInt(endpoints.chainId, 16),
      name: 'argon-test-ethereum',
      nativeCurrency: {
        name: 'Ether',
        symbol: 'ETH',
        decimals: 18,
      },
      rpcUrls: {
        default: {
          http: [endpoints.executionRpcUrl],
        },
      },
    });
    this.publicClient = createPublicClient({
      transport: http(endpoints.executionRpcUrl),
    });
    this.walletClient = createWalletClient({
      account: this.deployer,
      chain: this.chain,
      transport: http(endpoints.executionRpcUrl),
    });
    this.proofRelayer = new Keyring({ type: 'sr25519' }).createFromUri(proofRelayerUri);
  }

  static async launch(args: {
    testAccount: { address: Hex; balance: string; privateKey: Hex };
    proofRelayerUri: string;
  }) {
    const ethereum = new TestEthereum();
    const endpoints = await ethereum.launch({
      consensusClient: 'lodestar',
      preset: 'minimal',
      secondsPerSlot: 1,
      prefundedAccounts: {
        [args.testAccount.address]: {
          balance: args.testAccount.balance,
        },
      },
    });

    const mainchain = new TestMainchain();
    await mainchain.launch();
    const mainchainClient = await mainchain.client();

    return new EthereumProofE2eHarness(
      ethereum,
      endpoints,
      mainchain,
      mainchainClient,
      args.testAccount.privateKey,
      args.proofRelayerUri,
    );
  }

  async submit(tx: SubmittableExtrinsic, signer: KeyringPair) {
    return submitTx(this.mainchainClient, tx, signer);
  }

  async sudoSubmit(tx: SubmittableExtrinsic) {
    const result = await this.submit(this.mainchainClient.tx.sudo.sudo(tx.method), this.sudoSigner);
    const sudoEvent = result.events.find(event => this.mainchainClient.events.sudo.Sudid.is(event));
    if (!sudoEvent || !this.mainchainClient.events.sudo.Sudid.is(sudoEvent)) {
      throw new Error('sudo did not emit sudo.Sudid');
    }

    const sudoResult = sudoEvent.data[0] as unknown as {
      isErr: boolean;
      asErr: Parameters<typeof dispatchErrorToString>[1];
    };
    if (sudoResult.isErr) {
      throw new Error(
        `sudo failed: ${dispatchErrorToString(this.mainchainClient, sudoResult.asErr)}`,
      );
    }

    return result;
  }

  async syncVerifierThrough(minimumExecutionBlockNumber: bigint) {
    await syncEthereumVerifierUntilAnchorCovers(
      this.mainchainClient,
      this.sudoSigner,
      this.endpoints.beaconApiUrl,
      minimumExecutionBlockNumber,
      { executionRpcUrl: this.endpoints.executionRpcUrl },
    );
  }

  async proveGatewayActivities(gatewayAddress: Hex, throughExecutionBlockNumber: bigint) {
    const argonFinalizedExecutionHeader = await getLatestArgonFinalizedExecutionHeader(
      this.mainchainClient,
    );
    const currentGatewayState =
      await this.mainchainClient.query.crosschainTransfer.gatewayStateBySourceChain('Ethereum');
    const minimumGatewayActivityNonce = currentGatewayState.isSome
      ? currentGatewayState.unwrap().gatewayActivityNonce.toBigInt() + 1n
      : 1n;
    const collectedLocators = await discoverMissingGatewayActivityLocators({
      finalizedExecutionBlockNumber: argonFinalizedExecutionHeader.blockNumber,
      executionRpcUrl: this.endpoints.executionRpcUrl,
      gatewayAddress,
      minimumGatewayActivityNonce,
    });
    const locators = collectedLocators.filter(
      locator => locator.blockNumber <= throughExecutionBlockNumber,
    );
    if (locators.length === 0) {
      throw new Error('Expected uncovered gateway activity to prove');
    }

    const executionBlock = await this.publicClient.getBlock({
      blockNumber: argonFinalizedExecutionHeader.blockNumber,
    });
    const captures = await captureGatewayActivityStorageProofs({
      executionRpcUrl: this.endpoints.executionRpcUrl,
      executionBlock,
      gatewayAddress,
      locators,
    });
    const { payloads } = await buildGatewayActivityStorageProofs(this.mainchainClient, {
      executionRpcUrl: this.endpoints.executionRpcUrl,
      gatewayAddress,
      locators: captures,
    });
    if (payloads.length === 0) {
      throw new Error('Expected uncovered gateway activity to prove');
    }

    const results = [];
    for (const payload of payloads) {
      const result = await this.submit(
        this.mainchainClient.tx.crosschainTransfer.proveGatewayActivityStorage(
          'Ethereum',
          payload.previousGatewayActivityNonce,
          payload.proof,
        ),
        this.proofRelayer,
      );
      results.push(result);
    }

    return { payloads, results };
  }

  async configureEthereumRuntime(gateway: TestMintingGateway, mode: RuntimeSetupMode) {
    const calls = [
      this.mainchainClient.tx.crosschainTransfer.setChainConfig('Ethereum', {
        Evm: {
          chainId: BigInt(this.chain.id).toString(),
          gateway: gateway.gatewayAddress,
          argonToken: gateway.argonTokenAddress,
          argonotToken: gateway.argonotTokenAddress,
        },
      }),
    ];

    if (mode.kind === 'outbound') {
      const activationPricing = {
        activationGasCost: BigInt(mode.activationPricing.activationGasCost),
        signatureGasCost: BigInt(mode.activationPricing.signatureGasCost),
        estimatedWeiPerGas: BigInt(mode.activationPricing.estimatedWeiPerGas),
        estimatedMicrogonsPerEth: BigInt(mode.activationPricing.estimatedMicrogonsPerEth),
      };

      calls.push(
        this.mainchainClient.tx.crosschainTransfer.setMintingAuthorityActivationRepaymentPricing(
          'Ethereum',
          {
            activationGasCost: activationPricing.activationGasCost.toString(),
            signatureGasCost: activationPricing.signatureGasCost.toString(),
            estimatedWeiPerGas: activationPricing.estimatedWeiPerGas.toString(),
            estimatedMicrogonsPerEth: activationPricing.estimatedMicrogonsPerEth.toString(),
          },
        ),
      );

      if (mode.minimumMintingAuthorityValue !== undefined) {
        calls.push(
          this.mainchainClient.tx.crosschainTransfer.setMinimumMintingAuthorityValue(
            'Ethereum',
            mode.minimumMintingAuthorityValue.toString(),
          ),
        );
      }
    }

    // Period zero can retain an update proving the empty genesis checkpoint, rather than a
    // finalized beacon header. Start where full finality proofs are available for catch-up.
    await waitForFinalizedBeaconExecutionAtOrAbove(this.ethereum, 0n, {
      minimumFinalizedSlot: MINIMAL_BOOTSTRAP_FINALIZED_SLOT,
    });

    calls.push(
      await getEthereumBeaconSyncBootstrapTx(this.mainchainClient, this.endpoints.beaconApiUrl, {
        executionRpcUrl: this.endpoints.executionRpcUrl,
      }),
    );

    const result = await this.sudoSubmit(this.mainchainClient.tx.utility.batchAll(calls as never));
    return { result };
  }

  async fundBurnAccount(amount: bigint) {
    const burnAccount =
      this.mainchainClient.consts.crosschainTransfer.ethereumBurnAccount.toString();

    // For the seeded-gateway tests we need the local burn account to mirror the Ethereum-side
    // migrated circulation exactly, without an extra existential-deposit cushion skewing the
    // gateway circulation check.
    return this.forceSetBalance(burnAccount, amount);
  }

  // Failed proof attempts pay fees; successful proofs also need the fee available upfront.
  async fundProofRelayer(
    amount = this.mainchainClient.consts.balances.existentialDeposit.toBigInt() + 1_000_000_000n,
  ) {
    return this.submit(
      this.mainchainClient.tx.balances.transferAllowDeath(this.proofRelayer.address, amount),
      this.sudoSigner,
    );
  }

  async forceSetBalance(address: string, amount: bigint) {
    return this.sudoSubmit(this.mainchainClient.tx.balances.forceSetBalance(address, amount));
  }

  async forceSetOwnership(address: string, amount: bigint) {
    return this.sudoSubmit(this.mainchainClient.tx.ownership.forceSetBalance(address, amount));
  }

  async waitForExecutionFinalizedAfter(minimumExecutionBlockNumber: bigint) {
    const laterReceipt = await mineLaterExecutionAnchorReceipt(
      this.walletClient,
      this.chain,
      this.ethereum,
      this.deployer,
      minimumExecutionBlockNumber,
    );
    await waitForFinalizedBeaconExecutionAtOrAbove(
      this.ethereum,
      BigInt(laterReceipt.blockNumber),
      {
        // Matches the apps/pr/gateway-proof bootstrap guard for minimal devnets.
        minimumFinalizedSlot: MINIMAL_BOOTSTRAP_FINALIZED_SLOT,
      },
    );
    return laterReceipt;
  }
}

export class TestMintingGateway {
  private constructor(
    public readonly harness: EthereumProofE2eHarness,
    public readonly deployment: GatewayDeployment,
  ) {}

  static async deploy(
    harness: EthereumProofE2eHarness,
    options: Parameters<TestEthereum['deployMintingGatewayFixture']>[0],
  ) {
    const deployment = await harness.ethereum.deployMintingGatewayFixture(options);
    return new TestMintingGateway(harness, deployment);
  }

  get gatewayAddress() {
    return this.deployment.gatewayAddress;
  }

  get argonTokenAddress() {
    return this.deployment.argonTokenAddress;
  }

  get argonotTokenAddress() {
    return this.deployment.argonotTokenAddress;
  }

  async startTransferToArgon(args: {
    account: DeployerAccount;
    amountRuntimeUnits: bigint;
    recipientArgonAddress: Hex;
  }) {
    const permitDeadline = (await this.harness.publicClient.getBlock()).timestamp + 3600n;
    const permitNonce = await this.harness.publicClient.readContract({
      address: this.argonTokenAddress,
      abi: argonTokenAbi,
      functionName: 'nonces',
      args: [args.account.address],
    });
    const permitSignature = await signGatewayPermit({
      account: args.account,
      chainId: this.harness.chain.id,
      tokenAddress: this.argonTokenAddress,
      gatewayAddress: this.gatewayAddress,
      owner: args.account.address,
      value: args.amountRuntimeUnits * MINTING_GATEWAY_RUNTIME_TO_ERC20_SCALE,
      nonce: permitNonce,
      deadline: permitDeadline,
    });
    const data = encodeFunctionData({
      abi: mintingGatewayAbi,
      functionName: 'startTransferToArgon',
      args: [
        this.argonTokenAddress,
        args.amountRuntimeUnits,
        args.recipientArgonAddress,
        permitDeadline,
        permitSignature.v,
        permitSignature.r,
        permitSignature.s,
      ],
    });
    const estimatedGas = await this.harness.publicClient.estimateGas({
      account: args.account,
      to: this.gatewayAddress,
      data,
    });
    const transactionHash = await createWalletClient({
      account: args.account,
      chain: this.harness.chain,
      transport: http(this.harness.endpoints.executionRpcUrl),
    }).sendTransaction({
      account: args.account,
      chain: this.harness.chain,
      to: this.gatewayAddress,
      data,
      // Estimation may append to this block's locator; mining in a new block creates storage slots.
      gas: estimatedGas * 2n,
    });

    const receipt = await waitForExecutionReceipt(this.harness.ethereum, transactionHash);
    if (receipt.status !== 'success') {
      throw new Error(`Transfer to Argon reverted: ${transactionHash}`);
    }
    return receipt;
  }

  async forceUpdateActiveCouncil(
    replacementCouncil: EvmContracts.MintingGatewayCouncilSnapshot,
    nextMicrogonsPerArgonot: bigint,
    inflationPercentSinceLaunch: bigint,
  ) {
    return waitForExecutionReceipt(
      this.harness.ethereum,
      await this.harness.walletClient.writeContract({
        account: this.harness.deployer,
        chain: this.harness.chain,
        address: this.gatewayAddress,
        abi: mintingGatewayAbi,
        functionName: 'forceUpdateActiveCouncil',
        args: [replacementCouncil, nextMicrogonsPerArgonot, inflationPercentSinceLaunch],
      }),
    );
  }

  async relayReadyApprovals(
    batch: Awaited<ReturnType<typeof getReadyEthereumGatewayUpdates>>,
    operatorAddress: string,
  ) {
    return waitForExecutionReceipt(
      this.harness.ethereum,
      await this.harness.walletClient.writeContract({
        account: this.harness.deployer,
        chain: this.harness.chain,
        address: this.gatewayAddress,
        abi: mintingGatewayAbi,
        functionName: 'applyGatewayUpdates',
        args: [
          batch.currentCouncil,
          batch.updates,
          toHex(decodeAddress(operatorAddress), { size: 32 }),
        ],
      }),
    );
  }

  async argonApprovalsNonce(): Promise<bigint> {
    return this.harness.publicClient.readContract({
      address: this.gatewayAddress,
      abi: mintingGatewayAbi,
      functionName: 'argonApprovalsNonce',
    });
  }

  async globalIssuanceCouncil() {
    return this.harness.publicClient.readContract({
      address: this.gatewayAddress,
      abi: mintingGatewayAbi,
      functionName: 'globalIssuanceCouncil',
    });
  }

  async authorityCollateral(signingKey: Hex): Promise<[bigint, bigint]> {
    return (await this.harness.publicClient.readContract({
      address: this.gatewayAddress,
      abi: mintingGatewayAbi,
      functionName: 'mintingAuthorityCollateralRemaining',
      args: [signingKey],
    })) as [bigint, bigint];
  }

  async finalizeTransferOut(args: {
    transferRequest: {
      argonAccountId: Hex;
      argonTransferNonce: bigint;
      chainId: bigint;
      microgonsPerArgonot: bigint;
      recipient: Hex;
      validUntilBlock: bigint;
      token: Hex;
      amount: bigint;
      mintingAuthorityTip: bigint;
    };
    collateralizationSignature: Hex;
    micronotCollateral: bigint;
  }) {
    return waitForExecutionReceipt(
      this.harness.ethereum,
      await this.harness.walletClient.writeContract({
        account: this.harness.deployer,
        chain: this.harness.chain,
        address: this.gatewayAddress,
        abi: mintingGatewayAbi,
        functionName: 'finalizeTransferOutOfArgon',
        args: [
          args.transferRequest,
          {
            authorizations: [
              {
                microgonCollateral: 0n,
                micronotCollateral: args.micronotCollateral,
                signature: args.collateralizationSignature,
              },
            ],
          },
        ],
      }),
    );
  }

  async isFinalizedTransferOut(
    transferRequest: Parameters<typeof EvmContracts.hashMintingGatewayTransferOutOfArgonRequest>[0],
  ): Promise<boolean> {
    return this.harness.publicClient.readContract({
      address: this.gatewayAddress,
      abi: mintingGatewayAbi,
      functionName: 'finalizedTransferOutOfArgonIds',
      args: [EvmContracts.hashMintingGatewayTransferOutOfArgonRequest(transferRequest)],
    });
  }

  async argonBalance(address: Hex): Promise<bigint> {
    return this.harness.publicClient.readContract({
      address: this.argonTokenAddress,
      abi: argonTokenAbi,
      functionName: 'balanceOf',
      args: [address],
    });
  }

  async fundExecutionAccount(address: Hex, value: bigint) {
    return waitForExecutionReceipt(
      this.harness.ethereum,
      await this.harness.walletClient.sendTransaction({
        account: this.harness.deployer,
        chain: this.harness.chain,
        to: address,
        value,
      }),
    );
  }
}

export class TestMintingAuthorityActor {
  public readonly operator: KeyringPair;
  public readonly councilSigner: DeployerAccount;
  public readonly authoritySigner: DeployerAccount;
  private gateway?: TestMintingGateway;

  constructor(
    public readonly harness: EthereumProofE2eHarness,
    args: {
      operatorUri: string;
      councilPrivateKey: Hex;
      authorityPrivateKey: Hex;
    },
  ) {
    this.operator = new Keyring({ type: 'sr25519' }).createFromUri(args.operatorUri);
    this.councilSigner = privateKeyToAccount(args.councilPrivateKey);
    this.authoritySigner = privateKeyToAccount(args.authorityPrivateKey);
  }

  attachGateway(gateway: TestMintingGateway) {
    this.gateway = gateway;
  }

  async prepareOperator(args: {
    freeBalance: bigint;
    ownershipBalance: bigint;
    committedArgonots: bigint;
    bitcoinXpubBytesHex: string;
  }) {
    await this.harness.forceSetBalance(this.operator.address, args.freeBalance);
    await this.harness.forceSetOwnership(this.operator.address, args.ownershipBalance);

    await this.harness.submit(
      this.harness.mainchainClient.tx.vaults.create({
        terms: {
          bitcoinAnnualPercentRate: toFixedNumber(0.05, FIXED_U128_DECIMALS),
          bitcoinBaseFee: 0n,
          treasuryProfitSharing: toFixedNumber(0, PERMILL_DECIMALS),
          treasuryBonusProfitSharing: toFixedNumber(0, PERMILL_DECIMALS),
        },
        securitization: 1_000_000_000n,
        bitcoinXpubkey: hexToU8a(args.bitcoinXpubBytesHex),
        delegateAccountId: null,
      }),
      this.operator,
    );

    await this.harness.sudoSubmit(
      this.harness.mainchainClient.tx.priceIndex.setOperator(this.operator.address),
    );

    const currentTick = await this.harness.mainchainClient.query.ticks.currentTick();
    await this.harness.submit(
      this.harness.mainchainClient.tx.priceIndex.submit(
        {
          usdcUsdPrice: null,
          btcUsdPrice: toFixedNumber(60_000, 18),
          argonotUsdPrice: toFixedNumber(1, 18),
          argonUsdPrice: toFixedNumber(1, 18),
          argonUsdTargetPrice: toFixedNumber(1, 18),
          argonTimeWeightedAverageLiquidity: toFixedNumber(1_000_000, 18),
          tick: currentTick.toBigInt(),
        },
        null,
        null,
      ),
      this.operator,
    );

    await this.harness.submit(
      this.harness.mainchainClient.tx.vaults.setArgonotSecuritization(args.committedArgonots),
      this.operator,
    );
  }

  async registerCouncilSigner() {
    return this.harness.submit(
      this.harness.mainchainClient.tx.crosschainTransfer.registerCouncilSigner(
        'Ethereum',
        this.councilSigner.address,
        toArgonKeccakSignature(
          await this.councilSigner.signMessage({
            message: { raw: toHex(this.registrationMessage('argon/council-signer/v2')) },
          }),
        ),
      ),
      this.operator,
    );
  }

  async forceSingleMemberCouncil() {
    await this.harness.sudoSubmit(
      this.harness.mainchainClient.tx.crosschainTransfer.forceSetGlobalIssuanceCouncil(
        'Ethereum',
        0,
        [this.operator.address],
      ),
    );

    const activeCouncilHashOption =
      await this.harness.mainchainClient.query.crosschainTransfer.activeGlobalIssuanceCouncilByDestinationChain(
        'Ethereum',
      );
    if (activeCouncilHashOption.isNone) {
      throw new Error('Expected active Ethereum council hash');
    }

    const activeCouncilOption =
      await this.harness.mainchainClient.query.crosschainTransfer.globalIssuanceCouncilByHash(
        activeCouncilHashOption.unwrap(),
      );
    if (activeCouncilOption.isNone) {
      throw new Error('Expected active Ethereum council');
    }

    const activeCouncil = activeCouncilOption.unwrap();
    const currentCouncil = [...activeCouncil.members.entries()]
      .map(([signer, member]) => ({
        signer: signer.toHex(),
        weight: member.weight.toBigInt(),
      }))
      .sort((left, right) => left.signer.localeCompare(right.signer));

    return {
      activeCouncilHash: activeCouncilHashOption.unwrap().toHex(),
      activeCouncil,
      currentCouncil: {
        version: activeCouncil.version?.toNumber() ?? 0,
        signers: currentCouncil.map(member => member.signer),
        weights: currentCouncil.map(member => member.weight),
      },
    };
  }

  async registerMintingAuthority(micronotCollateral: bigint) {
    return this.harness.submit(
      this.harness.mainchainClient.tx.crosschainTransfer.registerMintingAuthority(
        'Ethereum',
        this.authoritySigner.address,
        toArgonKeccakSignature(
          await this.authoritySigner.signMessage({
            message: {
              raw: toHex(this.registrationMessage('argon/minting-authority-signer/v2')),
            },
          }),
        ),
        0n,
        micronotCollateral,
        null,
      ),
      this.operator,
    );
  }

  async approveActivationQueueEntry(queueNonce = 1n) {
    const approvalQueueEntry =
      await this.harness.mainchainClient.query.crosschainTransfer.councilApprovalQueueByDestinationChainAndNonce(
        'Ethereum',
        queueNonce,
      );
    if (approvalQueueEntry.isNone) {
      throw new Error(`Expected queue nonce ${queueNonce} to exist`);
    }

    const councilApprovalSignature = await this.councilSigner.signMessage({
      message: {
        raw: approvalQueueEntry.unwrap().approvalHash.toHex(),
      },
    });
    await this.harness.submit(
      this.harness.mainchainClient.tx.crosschainTransfer.approveQueueEntries(
        'Ethereum',
        new Vec(this.harness.mainchainClient.registry, U8aFixed.with(520), [
          new U8aFixed(
            this.harness.mainchainClient.registry,
            toArgonKeccakSignature(councilApprovalSignature),
            520,
          ),
        ]),
      ),
      this.operator,
    );

    const batch = await getReadyEthereumGatewayUpdates(
      this.harness.mainchainClient,
      this.harness.publicClient,
    );

    return {
      approvalQueueEntry,
      councilApprovalSignature,
      batch,
    };
  }

  async collateralizeFirstPendingTransferOut() {
    const gateway = this.requireGateway();
    const pendingRequests =
      await this.harness.mainchainClient.query.crosschainTransfer.pendingCollateralizationRequestsByChain(
        'Ethereum',
      );
    if (pendingRequests.length === 0) {
      throw new Error('Expected a pending collateralization request');
    }

    const pendingRequest = pendingRequests[0];
    const transferId = pendingRequest.transferId.toHex();
    const transferOption =
      await this.harness.mainchainClient.query.crosschainTransfer.transferOutById(transferId);
    if (transferOption.isNone) {
      throw new Error(`Expected transfer out ${transferId} to exist`);
    }

    const transfer = transferOption.unwrap();
    const transferRequest = {
      argonAccountId: transfer.argonAccountId.toHex(),
      argonTransferNonce: transfer.argonTransferNonce.toBigInt(),
      chainId: BigInt(this.harness.chain.id),
      microgonsPerArgonot: transfer.microgonsPerArgonot.toBigInt(),
      recipient: transfer.destinationAccount.toHex(),
      validUntilBlock: transfer.validUntilEthereumBlock.toBigInt(),
      token: gateway.argonTokenAddress,
      amount: transfer.amount.toBigInt(),
      mintingAuthorityTip: transfer.mintingAuthorityTip.toBigInt(),
    };
    const micronotCollateral = transfer.amount.toBigInt();
    const collateralizationHash = EvmContracts.hashMintingGatewayMintingAuthorization(
      { chainId: BigInt(this.harness.chain.id), gatewayAddress: gateway.gatewayAddress },
      {
        request: transferRequest,
        microgonCollateral: 0n,
        micronotCollateral,
      },
    );
    const collateralizationSignature = await this.authoritySigner.signMessage({
      message: {
        raw: collateralizationHash,
      },
    });

    const result = await this.harness.submit(
      this.harness.mainchainClient.tx.crosschainTransfer.collateralizeTransfer(
        transferId,
        toArgonKeccakSignature(collateralizationSignature),
        0n,
        micronotCollateral,
      ),
      this.operator,
    );

    return {
      pendingRequest,
      transferId,
      transferRequest,
      micronotCollateral,
      collateralizationSignature,
      result,
    };
  }

  private registrationMessage(prefix: string) {
    const prefixBytes = this.harness.mainchainClient.registry.createType('Bytes', prefix).toU8a();
    const destinationChainBytes = this.harness.mainchainClient.registry
      .createType('ArgonPrimitivesGatewaySourceChain', 'Ethereum')
      .toU8a();
    const operatorAccountIdBytes = this.harness.mainchainClient.registry
      .createType('AccountId32', this.operator.address)
      .toU8a();

    return concatBytes(prefixBytes, destinationChainBytes, operatorAccountIdBytes);
  }

  private requireGateway() {
    if (!this.gateway) {
      throw new Error('Minting authority actor requires an attached TestMintingGateway');
    }

    return this.gateway;
  }
}

function concatBytes(...parts: Uint8Array[]) {
  const totalLength = parts.reduce((sum, part) => sum + part.length, 0);
  const bytes = new Uint8Array(totalLength);
  let offset = 0;

  for (const part of parts) {
    bytes.set(part, offset);
    offset += part.length;
  }

  return bytes;
}

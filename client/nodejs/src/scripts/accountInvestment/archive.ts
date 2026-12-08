import type {} from '../../interfaces/augment-api.js';
import type { ApiPromise } from '@polkadot/api';
import type { SignedBlock } from '@polkadot/types/interfaces/runtime';
import type { Option, Vec } from '@polkadot/types-codec';
import type { AccountId32 } from '@polkadot/types/interfaces/runtime';
import type { ArgonPrimitivesVault, PalletProxyProxyDefinition } from '@polkadot/types/lookup';
import type { Codec } from '@polkadot/types-codec/types';
import type { ActivityIndex, AccountInvestmentDb, Cursor } from './db.js';
import type { AuxiliaryWallet } from './auxiliaryWallets.js';

type ArchiveState = Awaited<ReturnType<ApiPromise['at']>>;
type Extrinsics = SignedBlock['block']['extrinsics'];

/** Shared archive reads for this run. Full blocks are bounded; frame prices are small and reused. */
export class ReplayArchive {
  private readonly states = new Map<string, Promise<ArchiveState>>();
  private readonly blocks = new Map<string, Promise<Extrinsics>>();
  private readonly completedFrames = new Map<string, number | undefined>();
  private readonly argonotPrices = new Map<number, bigint | undefined>();
  private readonly oraclePricesByBlock = new Map<string, bigint | undefined>();

  constructor(
    private readonly api: ApiPromise,
    private readonly index: ActivityIndex,
    private readonly database?: AccountInvestmentDb,
    private readonly snapshot?: Cursor,
  ) {
    database?.initializeArchiveCalls();
  }

  state(hash: string): Promise<ArchiveState> {
    let read = this.states.get(hash);
    if (!read) {
      read = this.api.at(hash).catch(error => {
        this.states.delete(hash);
        throw error;
      });
      if (this.states.size >= 64) this.states.delete(this.states.keys().next().value!);
      this.states.set(hash, read);
    }
    return read;
  }

  calls(hash: string): Promise<Extrinsics> {
    let read = this.blocks.get(hash);
    if (!read) {
      read = this.readCalls(hash).catch(error => {
        this.blocks.delete(hash);
        throw error;
      });
      if (this.blocks.size >= 64) this.blocks.delete(this.blocks.keys().next().value!);
      this.blocks.set(hash, read);
    }
    return read;
  }

  /** Read all service roles once at the historical cutoff, without loading full blocks. */
  async auxiliaryWallets(hash: string, owners?: readonly string[]): Promise<AuxiliaryWallet[]> {
    const state = await this.state(hash);
    const wallets: AuxiliaryWallet[] = [];
    const vaults: Option<ArgonPrimitivesVault>[] = [];
    const proxies: [string, Vec<PalletProxyProxyDefinition>][] = [];
    if (owners) {
      const vaultIds = (await state.query.vaults?.vaultIdByOperator?.multi([...owners])) ?? [];
      const ids = vaultIds.filter(id => id.isSome).map(id => id.unwrap());
      if (ids.length) vaults.push(...(await state.query.vaults.vaultsById.multi(ids)));

      const definitions = (await state.query.proxy?.proxies.multi([...owners])) ?? [];
      for (const [index, [delegates]] of definitions.entries())
        proxies.push([owners[index], delegates]);
    } else {
      const [vaultEntries, proxyEntries] = await Promise.all([
        state.query.vaults?.vaultsById.entries() ?? [],
        state.query.proxy?.proxies.entries() ?? [],
      ]);
      vaults.push(...vaultEntries.map(([, stored]) => stored));
      for (const [key, [definitions]] of proxyEntries)
        proxies.push([key.args[0].toHex(), definitions]);
    }

    for (const stored of vaults) {
      if (stored.isNone) continue;

      const vault = stored.unwrap();
      // The role was renamed when the delegate also began relaying Ethereum proofs.
      const delegate = (vault.get('delegateAccountId') ??
        vault.get('bitcoinLockDelegateAccount')) as Option<AccountId32> | undefined;
      if (!delegate?.isSome) continue;

      wallets.push({
        wallet: delegate.unwrap().toHex(),
        owner: vault.operatorAccountId.toHex(),
        role: 'vaultDelegate',
        observedAt: hash,
      });
    }

    for (const [owner, definitions] of proxies) {
      for (const definition of definitions) {
        if (definition.proxyType.toString() !== 'MiningBidRealPaysFee') continue;

        wallets.push({
          wallet: definition.delegate.toHex(),
          owner,
          role: 'miningBidProxy',
          observedAt: hash,
        });
      }
    }
    return wallets;
  }

  async price(height: number, hash: string) {
    // Extrinsics precede the mining rotation in on_finalize. Use the prior completed frame.
    const parent =
      height === 1 ? this.api.genesisHash.toString() : this.index.blockHash(height - 1);
    let frame = this.completedFrames.get(parent);

    if (!this.completedFrames.has(parent)) {
      const state = await this.state(parent);
      const nextFrame = state.query.miningSlot?.nextFrameId;
      if (nextFrame) frame = Math.max(0, (await nextFrame()).toNumber() - 2);

      this.completedFrames.set(parent, frame);
    }

    let price = frame === undefined ? undefined : this.argonotPrices.get(frame);
    if (frame !== undefined && !this.argonotPrices.has(frame)) {
      const state = await this.state(hash);
      const readPrices = state.query.priceIndex?.historicArgonotAverageByFrame;
      if (readPrices) {
        const prices = await readPrices();
        for (const [id, average] of prices) {
          if (id.toNumber() !== frame) continue;

          price = average.toBigInt();
          break;
        }
      }

      this.argonotPrices.set(frame, price);
    }

    if (price) return { frame, price };

    // Older runtimes predate completed-frame averages. Their contemporaneous oracle is still
    // historical evidence: use the parent state so a later update in this block cannot leak in.
    const oraclePrice = await this.oraclePrice(parent);
    if (oraclePrice) return { frame, price: oraclePrice, source: 'historical-oracle' as const };
    return { frame, price: undefined };
  }

  /** Pending transfers use the oracle quote at the same cutoff as historical replay. */
  async snapshotArgonotPrice() {
    if (!this.snapshot) throw Error('Pending ARGONOT valuation needs a historical snapshot');

    const price = await this.oraclePrice(this.snapshot.hash);
    if (!price) throw Error('No fresh ARGONOT price at the historical snapshot');

    return { ...this.snapshot, price };
  }

  async localchainClosingBlock(id: string, first: number, last: number) {
    const pending = async (height: number) => {
      const { query } = await this.state(this.index.blockHash(height));
      if (query.localchainTransfer) {
        const transfer = await query.localchainTransfer.pendingTransfersOut(id);
        return transfer.isSome;
      }

      // ChainTransfer is absent from current generated types. Only the historical Option matters.
      const transfer = (await query.chainTransfer.pendingTransfersOut(id)) as Option<Codec>;
      return transfer.isSome;
    };

    if (await pending(last)) return;

    while (first < last) {
      const mid = first + Math.floor((last - first) / 2);
      if (await pending(mid)) first = mid + 1;
      else last = mid;
    }

    return first;
  }

  private async oraclePrice(hash: string) {
    if (!this.oraclePricesByBlock.has(hash)) {
      const state = await this.state(hash);
      const current = await state.query.priceIndex?.current?.();
      const downtime = state.consts?.priceIndex?.maxDowntimeTicksBeforeReset;
      const readTick = state.query.ticks?.currentTick;
      let quote: bigint | undefined;
      if (current?.isSome && downtime && readTick) {
        const index = current.unwrap();
        const ownership = index.get('argonotUsdPrice');
        const argon = index.get('argonUsdPrice');
        if (ownership && argon) {
          const now = (await readTick()).toBigInt();
          const tick = index.tick.toBigInt();
          const argonPrice = BigInt(argon.toString());
          const isFresh = tick <= now && now - tick <= downtime.toBigInt();

          if (isFresh) {
            if (argonPrice > 0n) quote = (BigInt(ownership.toString()) * 1_000_000n) / argonPrice;
          }
        }
      }
      this.oraclePricesByBlock.set(hash, quote);
    }
    return this.oraclePricesByBlock.get(hash);
  }

  private async readCalls(hash: string): Promise<Extrinsics> {
    const saved = this.database?.cachedCalls(hash);
    if (saved) {
      // api.at selects the block's execution metadata using its parent runtime internally.
      const state = await this.state(hash);
      return state.registry.createType<Extrinsics>('Vec<Extrinsic>', saved);
    }

    const block = (await this.api.rpc.chain.getBlock(hash)).block;
    this.database?.cacheCalls(
      hash,
      block.extrinsics.map(call => call.toHex()),
    );
    return block.extrinsics;
  }
}

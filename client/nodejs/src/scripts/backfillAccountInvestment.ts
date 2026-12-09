import type {} from '../interfaces/augment-api.js';
import { ApiPromise, WsProvider } from '@polkadot/api';
import { decorateExtrinsics } from '@polkadot/types/metadata';
import type { Option, Struct, u32 } from '@polkadot/types-codec';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import { commitmentPallet, scanEvents } from './accountInvestment/events.js';
import {
  type AccountInvestmentDb,
  type ActivityIndex,
  openBackfillDatabases,
  type GenesisBalance,
  type ImportBatch,
} from './accountInvestment/db.js';
import { replayAccount } from './accountInvestment/replay.js';
import { InvestmentLedger, isPalletAccount, maxBalance } from './accountInvestment/ledger.js';
import { ReplayArchive } from './accountInvestment/archive.js';
import { inferMiningWallets } from './accountInvestment/miningWallets.js';
import { inferAuxiliaryWallets } from './accountInvestment/auxiliaryWallets.js';

async function main() {
  const { values: options } = parseArgs({
    options: {
      index: { type: 'string' },
      database: { type: 'string' },
      rpc: { type: 'string' },
      help: { type: 'boolean' },
    },
  });

  if (options.help) {
    console.log(`Build or resume an account-investment backfill database.

--index       Existing Apps activity database, opened read-only
--database    Separate SQLite database for results, exceptions and progress
--rpc         Argon archive RPC for the same network

The job chooses the finalized history automatically. Before the upgrade,
results include provisional pending transfers. After the upgrade, history ends
at the last block before live accounting starts, including transfer status and
pending ARGONOT prices. Unsigned calls are generated in ImportBatches.`);
    return;
  }

  if (!options.index || !options.database || !options.rpc)
    throw Error(
      'Supply --index <Apps activity database> --database <backfill database> --rpc <Argon archive URL>',
    );

  const { index, database } = openBackfillDatabases(options.index, options.database);
  let api: ApiPromise | undefined;
  try {
    api = await ApiPromise.create({ provider: new WsProvider(options.rpc), noInitWarn: true });
    await index.withReadSnapshot(() => buildBackfillDatabase(index, database, api!));
    console.log('Backfill database:', resolve(options.database));
  } finally {
    await api?.disconnect();
    database.close();
    index.close();
  }
}

/** Build durable account records and unsigned batches. Rerun the same job to resume. */
export async function buildBackfillDatabase(
  index: ActivityIndex,
  database: AccountInvestmentDb,
  api: ApiPromise,
) {
  database.initialize();

  const genesisHash = api.genesisHash.toHex();
  const savedNetwork = database.network();
  if (savedNetwork !== undefined && savedNetwork !== genesisHash)
    throw Error('This backfill database belongs to a different network');

  const finalized = await api.rpc.chain.getHeader(await api.rpc.chain.getFinalizedHead());
  const indexedHeight = index.latestBlockNumber();
  const lastBlock = Math.min(indexedHeight, finalized.number.toNumber());
  if ((await api.rpc.chain.getBlockHash(lastBlock)).toHex() !== index.blockHash(lastBlock))
    throw Error(`The Apps index and archive disagree at block ${lastBlock}`);

  // Exports are rebuilt only after this run has reconciled all account statuses.
  database.clearImportBatches();

  console.log('Building event history to finalized indexed block', lastBlock);
  const cursor = scanEvents(index, database, lastBlock);
  database.recordObservation(genesisHash, cursor);

  const live = await api.at(finalized.hash);
  const commitments = live.query[commitmentPallet];
  const boundary = commitments?.investmentHistoryBackfilledToBlock
    ? ((await commitments.investmentHistoryBackfilledToBlock()) as Option<u32>)
    : undefined;
  const historyFromBlock = boundary?.isSome ? boundary.unwrap().toNumber() : cursor.height + 1;

  if (historyFromBlock === 0) {
    console.log(
      'The chain reports the one-time backfill complete. Existing database records are retained.',
    );
    return;
  }

  await loadGenesisBalances(database, api);
  if (cursor.height < historyFromBlock - 1)
    throw Error('The Apps index has not reached the start of live accounting');

  const historicalCutoff = historyFromBlock - 1;
  const historicalHash =
    historicalCutoff === 0 ? api.genesisHash.toHex() : index.blockHash(historicalCutoff);
  const archive = new ReplayArchive(api, index, database, {
    height: historicalCutoff,
    hash: historicalHash,
  });
  const importedAccounts = new Set<string>();
  await database.withGroupRebuild(async () => {
    database.discoverAccounts(index, cursor.height, historyFromBlock);

    // Batches are submitted outside this job. Reconcile chain authority before any wallet can
    // move to a different historical account, including when rebuilding a fresh database.
    if (commitments?.commitmentsByDefaultAccount) {
      const wallets = database.walletGroups().filter(row => !isPalletAccount(row.address));
      for (let offset = 0; offset < wallets.length; offset += 100) {
        const batch = wallets.slice(offset, offset + 100);
        const records = await commitments.commitmentsByDefaultAccount.multi(
          batch.map(row => row.address),
        );
        for (const [index, record] of records.entries()) {
          const backfilled = (record as Struct).getT<Option<u32>>(
            'investmentHistoryBackfilledToBlock',
          );
          if (backfilled.isSome && backfilled.unwrap().isZero()) {
            const account = batch[index].address;
            importedAccounts.add(account);
            database.setAccountStatus(account, 'imported');
          }
        }
      }
    }

    const inferred = inferMiningWallets(index, database, historyFromBlock - 1);
    database.applyMiningWalletGroups(inferred);
    const auxiliaries = await inferAuxiliaryWallets(
      database,
      archive,
      historyFromBlock - 1,
      historicalHash,
    );
    database.applyAuxiliaryWalletGroups(auxiliaries);
    return [...importedAccounts];
  });
  const accounts = database.accounts();
  const reviews = database.reviews();

  for (const defaultAccount of accounts) {
    if (importedAccounts.has(defaultAccount)) continue;

    try {
      const ledger = new InvestmentLedger(database, defaultAccount);
      const linked = await linkedGroup(live, defaultAccount, archive, finalized.hash.toHex());
      if (linked.defaultAccount !== defaultAccount)
        throw Error('Use the current vault wallet as defaultAccount');

      if (linked.wallets.some(wallet => !ledger.wallets.has(wallet)))
        throw Error('Historical registration does not cover the current linked wallets');

      const historicalWallets = [...ledger.wallets].filter(
        wallet => !linked.wallets.includes(wallet),
      );
      if (historicalWallets.length) {
        for (const wallet of historicalWallets) {
          const movement = database.historicalWalletActivity(
            wallet,
            historyFromBlock,
            cursor.height,
          );
          if (movement)
            throw Error(
              `Historical wallet has post-activation activity at ${movement.height}:${movement.idx}: ${
                wallet
              }`,
            );
        }
      }

      const evidence = await replayAccount(
        database,
        archive,
        ledger,
        cursor.height,
        historyFromBlock,
        reviews,
      );

      const totals = ledger.totals;
      if (Object.values(totals).some(value => value > maxBalance))
        throw Error('Totals exceed runtime Balance');

      database.storeAccount(
        defaultAccount,
        boundary?.isSome ? 'ready' : 'calculated',
        totals,
        evidence,
      );
    } catch (error) {
      database.setAccountStatus(defaultAccount, 'needs_review', error);
    }
  }

  if (!boundary?.isSome) {
    console.table(database.statusSummary());
    console.log(
      'Historical values are calculated, including provisional pending transfers. Rerun before the upgrade; import batches await runtime activation.',
    );
    return;
  }

  const metadata = await api.rpc.state.getMetadata(finalized.hash);
  const calls = decorateExtrinsics(live.registry, metadata.asLatest, metadata.version);
  const maxImports = (live.consts[commitmentPallet].maxInvestmentImports as u32).toNumber();
  const ready = database.readyImports();
  const batches: ImportBatch[] = [];
  for (let offset = 0; offset < ready.length; offset += maxImports) {
    const entries = ready.slice(offset, offset + maxImports);
    const call = calls.accountCommitments.importInvestment(historyFromBlock, entries, false);
    batches.push({
      kind: 'accounts',
      accounts: entries.map(entry => String(entry.account)),
      callData: call.toHex(),
    });
  }

  if (!database.unfinishedAccounts() && accounts.length) {
    const call = calls.accountCommitments.importInvestment(historyFromBlock, [], true);
    batches.push({ kind: 'completion', accounts: [], callData: call.toHex() });
  }
  database.storeImportBatches(batches);

  console.table(database.statusSummary());

  console.log(
    'Inspect Accounts for values and errors, Wallets for ownership, and ImportBatches for unsigned sudo payloads.',
  );
}

async function loadGenesisBalances(database: AccountInvestmentDb, api: ApiPromise) {
  if (database.hasGenesisBalances()) return;

  const genesis = await api.at(api.genesisHash);
  const balances = new Map<string, GenesisBalance>();

  for (const [key, value] of await genesis.query.system.account.entries()) {
    const data = value.data;
    const microgons = data.free.toBigInt() + data.reserved.toBigInt();
    if (microgons) balances.set(key.args[0].toHex(), { microgons, micronots: 0n });
  }

  if (genesis.query.ownership?.account) {
    for (const [key, value] of await genesis.query.ownership.account.entries()) {
      const data = value;
      const micronots = data.free.toBigInt() + data.reserved.toBigInt();
      if (!micronots) continue;
      const address = key.args[0].toHex();
      balances.set(address, { microgons: balances.get(address)?.microgons ?? 0n, micronots });
    }
  }

  database.storeGenesisBalances(balances);
}

async function linkedGroup(
  at: Awaited<ReturnType<ApiPromise['at']>>,
  wallet: string,
  archive: ReplayArchive,
  blockHash: string,
) {
  const walletOwners = at.query.accountSecurity?.managedWalletOwnerByAccount;
  const managedOwner = await walletOwners?.(wallet);
  let owner = managedOwner?.unwrapOr(undefined)?.toHex() ?? wallet;
  const operational = at.query.operationalAccounts;
  let profile = await operational?.operationalAccounts(owner);

  if (profile?.isNone) {
    const linked = await operational.operationalAccountBySubAccount(owner);
    if (linked.isSome) {
      owner = linked.unwrap().toHex();
      profile = await operational.operationalAccounts(owner);
    }
  }

  let defaultAccount = owner;
  let wallets = [owner];
  if (profile?.isSome) {
    const { vaultAccount, miningAccount } = profile.unwrap();
    defaultAccount = vaultAccount.toHex();
    wallets = [...new Set([owner, defaultAccount, miningAccount.toHex()])];
  }

  if (walletOwners) {
    const roles = await archive.auxiliaryWallets(blockHash, wallets);
    const owners = await walletOwners.multi(roles.map(role => role.wallet));
    const linked = roles.filter((_, index) => {
      const owner = owners[index].unwrapOr(undefined);
      return owner !== undefined && wallets.includes(owner.toHex());
    });
    wallets.push(...linked.map(role => role.wallet));
  }

  return { defaultAccount, wallets: [...new Set(wallets)] };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch(error => {
    console.error(error.message);
    process.exitCode = 1;
  });
}

import { AccountInvestmentDb, ActivityIndex } from '../scripts/accountInvestment/db.js';
import { it } from 'vitest';
import assert from 'node:assert/strict';
import { DatabaseSync } from 'node:sqlite';
import { readFileSync } from 'node:fs';
import { GenericCall, Metadata, TypeRegistry } from '@polkadot/types';
import { decorateExtrinsics } from '@polkadot/types/metadata';
import { Option, Struct, type Vec } from '@polkadot/types-codec';
import type { Event, EventRecord } from '@polkadot/types/interfaces/system';
import type { ApiPromise } from '@polkadot/api';
import type { RuntimeVersion } from '@polkadot/types/interfaces/state';
import {
  decodeMovement,
  scanEvents,
  vaultFeeTransfers,
} from '../scripts/accountInvestment/events.js';
import { replayAccount, type Review } from '../scripts/accountInvestment/replay.js';
import { InvestmentLedger } from '../scripts/accountInvestment/ledger.js';
import { ReplayArchive } from '../scripts/accountInvestment/archive.js';
import {
  tokenGatewayMovements,
  tokenGatewayEscrow as escrow,
} from '../scripts/accountInvestment/tokenGateway.js';
import { buildBackfillDatabase } from '../scripts/backfillAccountInvestment.js';
import { inferMiningWallets } from '../scripts/accountInvestment/miningWallets.js';
import { inferAuxiliaryWallets } from '../scripts/accountInvestment/auxiliaryWallets.js';

const wallet = `0x${'01'.repeat(32)}`;
const miner = `0x${'02'.repeat(32)}`;
const outside = `0x${'03'.repeat(32)}`;

it('keeps current and retired service wallets internal while retaining unrelated payments', async () => {
  const db = replayDatabase();
  const source = new DatabaseSync(':memory:');
  const database = new AccountInvestmentDb(db);
  const index = new ActivityIndex(source);
  const registry = new TypeRegistry();
  const retiredDelegate = `0x${'04'.repeat(32)}`;
  const proxy = `0x${'05'.repeat(32)}`;
  const anyProxy = `0x${'06'.repeat(32)}`;
  const delegate = `0x${'07'.repeat(32)}`;
  const unfundedProxy = `0x${'08'.repeat(32)}`;
  const firstHash = registry.createType('H256', `0x${'11'.repeat(32)}`).toHex();
  const cutoffHash = registry.createType('H256', `0x${'22'.repeat(32)}`).toHex();
  let sharedProxy = false;
  source.exec('CREATE TABLE AccountBlocks(accountId TEXT,blockNumber INTEGER)');
  for (const address of [
    wallet,
    retiredDelegate,
    delegate,
    proxy,
    unfundedProxy,
    anyProxy,
    outside,
  ]) {
    source.prepare('INSERT INTO AccountBlocks VALUES(?,1)').run(address);
    seedAccount(db, address, { [address]: '0' });
    db.prepare('INSERT INTO Accounts(default_account) VALUES(?)').run(address);
  }
  const transfers = [
    [outside, wallet, '10000000'],
    [wallet, retiredDelegate, '1500000'],
    [wallet, proxy, '1000000'],
    [retiredDelegate, wallet, '250000'],
    [wallet, outside, '250000'],
    [wallet, anyProxy, '100000'],
  ];
  for (const [idx, [from, to, amount]] of transfers.entries())
    db.prepare("INSERT INTO Movements VALUES(1,?,?,0,'balances.Transfer',?)").run(
      firstHash,
      idx,
      JSON.stringify({ kind: 'walletTransfer', asset: 'Argon', from, to, amount }),
    );
  db.prepare("INSERT INTO Movements VALUES(2,?,0,0,'balances.Transfer',?)").run(
    cutoffHash,
    JSON.stringify({
      kind: 'walletTransfer',
      asset: 'Argon',
      from: wallet,
      to: delegate,
      amount: '1500000',
    }),
  );

  // Only archived storage is supplied. Struct/Option codecs, membership, replay and SQLite are real.
  const api = {
    at: async (hash: string) => {
      const old = hash === firstHash;
      const delegateField = old ? 'bitcoinLockDelegateAccount' : 'delegateAccountId';
      const Vault = Struct.with({
        operatorAccountId: 'AccountId32',
        [delegateField]: 'Option<AccountId32>',
      });
      const vault = new Option(registry, Vault, {
        operatorAccountId: wallet,
        [delegateField]: old ? retiredDelegate : delegate,
      });
      const definitions = [
        { delegate: registry.createType('AccountId32', anyProxy), proxyType: 'Any' },
        {
          delegate: registry.createType('AccountId32', unfundedProxy),
          proxyType: 'MiningBidRealPaysFee',
        },
      ];
      if (old)
        definitions.push({
          delegate: registry.createType('AccountId32', proxy),
          proxyType: 'MiningBidRealPaysFee',
        });
      const proxies = [[{ args: [registry.createType('AccountId32', wallet)] }, [definitions, 0]]];
      if (sharedProxy)
        proxies.push([{ args: [registry.createType('AccountId32', outside)] }, [definitions, 0]]);

      return {
        query: {
          vaults: {
            vaultIdByOperator: {
              multi: async (owners: string[]) =>
                owners.map(owner =>
                  registry.createType('Option<u32>', owner === wallet ? 1 : null),
                ),
            },
            vaultsById: { entries: async () => [[{}, vault]], multi: async () => [vault] },
          },
          proxy: {
            proxies: {
              entries: async () => proxies,
              multi: async (owners: string[]) =>
                owners.map(owner => [owner === wallet ? definitions : [], 0]),
            },
          },
        },
      };
    },
  } as unknown as ApiPromise;
  const archive = new ReplayArchive(api, index);

  try {
    await database.withGroupRebuild(async () => {
      database.applyAuxiliaryWalletGroups(
        await inferAuxiliaryWallets(database, archive, 2, cutoffHash),
      );
    });
    const { ledger, evidence } = await runReplay(db, api, wallet, 2, 3, archive);
    assert.deepEqual(ledger.totals, { incoming: 10000000n, outgoing: 350000n });
    assert.deepEqual(
      [...ledger.wallets].sort(),
      [wallet, retiredDelegate, delegate, proxy, unfundedProxy].sort(),
    );
    assert.equal(database.wallets(anyProxy).length, 1);
    database.storeAccount(wallet, 'calculated', ledger.totals, evidence);
    const retired = JSON.parse(
      String(
        db
          .prepare('SELECT evidence_json FROM AuxiliaryWalletInferences WHERE wallet=?')
          .get(retiredDelegate)!.evidence_json,
      ),
    );
    assert.equal(retired.relationships[0].observedAt, firstHash);

    await database.withGroupRebuild(async () => {
      database.discoverAccounts(index, 2, 3);
      database.applyAuxiliaryWalletGroups(
        await inferAuxiliaryWallets(database, archive, 2, cutoffHash),
      );
    });
    assert.equal(
      db.prepare('SELECT status FROM Accounts WHERE default_account=?').get(wallet)!.status,
      'calculated',
    );

    // An unrelated payment defeats the inference and invalidates the old owner's totals.
    db.prepare("INSERT INTO Movements VALUES(1,?,6,0,'balances.Transfer',?)").run(
      firstHash,
      JSON.stringify({
        kind: 'walletTransfer',
        asset: 'Argon',
        from: retiredDelegate,
        to: outside,
        amount: '1',
      }),
    );
    await database.withGroupRebuild(async () => {
      database.discoverAccounts(index, 2, 3);
      database.applyAuxiliaryWalletGroups(
        await inferAuxiliaryWallets(database, archive, 2, cutoffHash),
      );
    });
    assert.equal(database.wallets(retiredDelegate).length, 1);
    assert.ok(database.wallets(wallet).some(row => row.address === unfundedProxy));
    const recalculated = await runReplay(db, api, wallet, 2, 3, archive);
    assert.deepEqual(recalculated.ledger.totals, { incoming: 10250000n, outgoing: 1850000n });
    assert.equal(
      db
        .prepare('SELECT net_investment_in_microgons FROM Accounts WHERE default_account=?')
        .get(wallet)!.net_investment_in_microgons,
      null,
    );

    database.discoverAccounts(index, 2, 3);
    sharedProxy = true;
    // In an alternative history the retired proxy was shared, despite only this owner funding it.
    const sharedArchive = new ReplayArchive(api, index);
    const shared = await inferAuxiliaryWallets(database, sharedArchive, 2, cutoffHash);
    assert.equal(shared.find(row => row.wallet === proxy)!.grouped, false);
  } finally {
    db.close();
    source.close();
  }
});

it('normalizes both historical operational-owner field names', () => {
  const registry = new TypeRegistry();
  const holding = `0x${'04'.repeat(32)}`;

  for (const ownerField of ['account', 'operational_account']) {
    // Spec147 used account; spec148 renamed it. The historical funding role remains owned.
    const names = [ownerField, 'vault_account', 'mining_funding_account', 'mining_bot_account'];
    const event = {
      section: 'operationalAccounts',
      method: 'OperationalAccountRegistered',
      meta: { fields: names.map(name => ({ name: registry.createType('Option<Text>', name) })) },
      data: [wallet, wallet, holding, miner].map(address =>
        registry.createType('AccountId32', address),
      ),
    } as unknown as Event;

    assert.deepEqual(decodeMovement(event), {
      kind: 'operationalAccountRegistered',
      owner: wallet,
      defaultAccount: wallet,
      wallets: [wallet, miner, holding],
    });
  }
});

it('builds and resumes account records from the index without a hand-written group file', async () => {
  const index = new DatabaseSync(':memory:');
  const database = new DatabaseSync(':memory:');
  try {
    index.exec(
      `CREATE TABLE Blocks(blockNumber INTEGER PRIMARY KEY,blockHash BLOB,specVersion INTEGER,systemEvents BLOB);
       CREATE TABLE RuntimeMetadata(specVersion INTEGER,metadata BLOB);
       CREATE TABLE AccountBlocks(accountId TEXT,blockNumber INTEGER,activityMask INTEGER DEFAULT 0);
       CREATE TABLE ActivityKinds(bit INTEGER,name TEXT);
       INSERT INTO ActivityKinds VALUES(2,'mining_bid'),(4,'mining_seat')`,
    );
    const registry = new TypeRegistry();
    const bytes = readFileSync(new URL('../../../metadata.scale', import.meta.url));
    const metadata = new Metadata(registry, bytes);
    registry.setMetadata(metadata);
    index.prepare('INSERT INTO RuntimeMetadata VALUES(163,?)').run(bytes);

    const value = '9007199254740993';
    const pallet = metadata.asLatest.pallets.find(p => p.name.toString() === 'Balances')!;
    const transfer = registry.lookup
      .getSiType(pallet.events.unwrap().type)
      .def.asVariant.variants.find(v => v.name.toString() === 'Transfer')!;
    const args = [outside, wallet, value].map((v, i) =>
      registry.createType(registry.createLookupType(transfer.fields[i].type), v).toU8a(),
    );
    const burned = registry.lookup
      .getSiType(pallet.events.unwrap().type)
      .def.asVariant.variants.find(v => v.name.toString() === 'Burned')!;
    const burnArgs = [wallet, '11'].map((v, i) =>
      registry.createType(registry.createLookupType(burned.fields[i].type), v).toU8a(),
    );
    const events = Buffer.concat([
      Buffer.from([8, 0, 0, 0, 0, 0, pallet.index.toNumber(), transfer.index.toNumber()]),
      ...args,
      Buffer.from([0, 0, 1, 0, 0, 0, pallet.index.toNumber(), burned.index.toNumber()]),
      ...burnArgs,
      Buffer.from([0]),
    ]);
    const hash = registry.createType('H256', `0x${'aa'.repeat(32)}`);
    const genesis = registry.createType('H256', `0x${'bb'.repeat(32)}`);
    index.prepare('INSERT INTO Blocks VALUES(1,?,163,?)').run(hash.toU8a(), events);
    index.prepare('INSERT INTO AccountBlocks(accountId,blockNumber) VALUES(?,1)').run(
      JSON.stringify({
        gatewayActivityNonce: 100,
        from: `0x${'ee'.repeat(20)}`,
        asset: 'Argon',
        to: registry.createType('AccountId32', wallet).toString(),
        amount: 10,
      }),
    );
    index
      .prepare('INSERT INTO AccountBlocks(accountId,blockNumber) VALUES(?,1)')
      .run(registry.createType('AccountId32', miner).toString());

    const calls = decorateExtrinsics(registry, metadata.asLatest, metadata.version);
    const extrinsic = registry.createType(
      'Extrinsic',
      calls.balances.transferKeepAlive(wallet, value),
    );
    const burn = registry.createType('Extrinsic', calls.balances.burn('11', false));
    for (const [i, call] of [extrinsic, burn].entries()) {
      call.signFake(i === 0 ? outside : wallet, {
        blockHash: hash.toHex(),
        genesisHash: genesis.toHex(),
        nonce: 0,
        runtimeVersion: registry.createType<RuntimeVersion>('RuntimeVersion', {
          specVersion: 163,
          transactionVersion: 1,
        }),
      });
    }
    let blockLoads = 0;
    let genesisReads = 0;
    let activated = false;
    const upgradedHash = registry.createType('H256', `0x${'cc'.repeat(32)}`);
    const proxyDefinitions = [
      [{ delegate: registry.createType('AccountId32', miner), proxyType: 'MiningBidRealPaysFee' }],
      0,
    ];
    const api = {
      genesisHash: genesis,
      at: async (blockHash: string) => ({
        registry,
        consts: {
          accountCommitments: { maxInvestmentImports: registry.createType('u32', 100) },
          priceIndex: { maxDowntimeTicksBeforeReset: registry.createType('u64', 60) },
        },
        query: {
          accountSecurity: {
            managedWalletOwnerByAccount: Object.assign(
              async () => registry.createType('Option<AccountId32>'),
              {
                multi: async (accounts: string[]) =>
                  accounts.map(() => registry.createType('Option<AccountId32>')),
              },
            ),
          },
          proxy: {
            proxies: {
              entries: async () =>
                [wallet, outside].map(owner => [
                  { args: [registry.createType('AccountId32', owner)] },
                  proxyDefinitions,
                ]),
              multi: async (owners: string[]) =>
                owners.map(owner =>
                  [wallet, outside].includes(owner) ? proxyDefinitions : [[], 0],
                ),
            },
          },
          ticks: { currentTick: async () => registry.createType('u64', 10) },
          priceIndex: {
            current: async () =>
              registry.createType('Option<ArgonPrimitivesPriceIndex>', {
                argonotUsdPrice: (blockHash.toString() === hash.toHex() ? 2n : 9n) * 10n ** 18n,
                argonUsdPrice: '1000000000000000000',
                tick: 8,
              }),
          },
          accountCommitments: {
            investmentHistoryBackfilledToBlock: async () =>
              registry.createType('Option<u32>', activated ? 2 : null),
            commitmentsByDefaultAccount: {
              multi: async (accounts: string[]) =>
                accounts.map(
                  () => new Struct(registry, { investmentHistoryBackfilledToBlock: 'Option<u32>' }),
                ),
            },
          },
          system: {
            account: {
              entries: async () => {
                genesisReads += 1;
                return [];
              },
            },
          },
        },
      }),
      rpc: {
        state: { getMetadata: async () => metadata },
        chain: {
          getFinalizedHead: async () => (activated ? upgradedHash : hash),
          getHeader: async () => ({
            hash: activated ? upgradedHash : hash,
            number: registry.createType('u32', activated ? 2 : 1),
          }),
          getBlockHash: async (height: number) => (height === 2 ? upgradedHash : hash),
          getBlock: async () => {
            blockLoads += 1;
            return { block: { header: { parentHash: genesis }, extrinsics: [extrinsic, burn] } };
          },
        },
      },
    } as unknown as ApiPromise;

    await buildBackfillDatabase(new ActivityIndex(index), new AccountInvestmentDb(database), api);
    const accounts = database.prepare('SELECT * FROM Accounts WHERE default_account=?');
    const first = accounts.get(wallet)!;
    assert.equal(first.status, 'calculated');
    assert.equal(first.net_investment_in_microgons, value);
    assert.equal(first.transfer_out_value_in_microgons, '0');
    assert.equal(first.transfer_in_value_in_microgons, value);
    // Shared permission does not merge the proxy's finances or block either owner.
    assert.equal(accounts.get(outside)!.status, 'calculated');
    assert.equal(accounts.get(miner)!.status, 'calculated');
    assert.equal(
      database.prepare('SELECT default_account FROM Wallets WHERE address=?').get(miner)!
        .default_account,
      miner,
    );
    assert.equal(database.prepare('SELECT COUNT(*) AS count FROM Wallets').get()!.count, 3);
    assert.equal(blockLoads, 0);

    database
      .prepare("INSERT INTO Movements VALUES(1,?,3,0,'crosschainTransfer.TransferOutStarted',?)")
      .run(
        hash.toHex(),
        JSON.stringify({
          kind: 'transferRequested',
          route: 'Gateway',
          id: hash.toHex(),
          from: wallet,
          asset: 'Argonot',
          amount: '7',
          principal: '7',
          tip: '0',
        }),
      );
    await buildBackfillDatabase(new ActivityIndex(index), new AccountInvestmentDb(database), api);
    assert.equal(accounts.get(wallet)!.status, 'calculated');
    assert.equal(accounts.get(wallet)!.transfer_out_value_in_microgons, '14');
    const provisional = JSON.parse(String(accounts.get(wallet)!.evidence_json));
    assert.equal(provisional.at(-1).pending, true);

    activated = true;
    await buildBackfillDatabase(new ActivityIndex(index), new AccountInvestmentDb(database), api);
    assert.equal(accounts.get(wallet)!.status, 'ready');
    assert.equal(accounts.get(wallet)!.transfer_out_value_in_microgons, '14');
    const frozenEvidence = JSON.parse(String(accounts.get(wallet)!.evidence_json));
    assert.equal(frozenEvidence.at(-1).priceBlockHash, hash.toHex());
    assert.equal(frozenEvidence.at(-1).pending, true);
    const pendingBatch = new GenericCall(
      registry,
      String(database.prepare('SELECT call_data FROM ImportBatches').get()!.call_data),
    );
    const pendingImport = (pendingBatch.args[1] as Vec<Struct>).find(
      entry => entry.getT('account').toHex() === wallet,
    )!;
    assert.equal(pendingImport.getT('transferOutValueInMicrogons').toString(), '14');
    activated = false;

    database
      .prepare('INSERT INTO EventReviews VALUES(?,?)')
      .run(`${hash.toHex()}:0`, JSON.stringify({ reason: '', treatment: 'capital' }));
    await buildBackfillDatabase(new ActivityIndex(index), new AccountInvestmentDb(database), api);
    assert.equal(accounts.get(wallet)!.status, 'needs_review');
    assert.equal(accounts.get(miner)!.status, 'calculated');
    assert.equal(blockLoads, 0);
    database.exec('DELETE FROM EventReviews');

    database
      .prepare('UPDATE Wallets SET opening_value_in_microgons=? WHERE address=?')
      .run('-1', outside);
    await buildBackfillDatabase(new ActivityIndex(index), new AccountInvestmentDb(database), api);
    assert.equal(accounts.get(outside)!.status, 'needs_review');
    assert.equal(accounts.get(wallet)!.net_investment_in_microgons, String(BigInt(value) - 14n));
    assert.equal(blockLoads, 0);
    assert.equal(genesisReads, 1);

    database
      .prepare('UPDATE Wallets SET opening_value_in_microgons=? WHERE address=?')
      .run('0', outside);
    await buildBackfillDatabase(new ActivityIndex(index), new AccountInvestmentDb(database), api);
    assert.equal(accounts.get(outside)!.status, 'calculated');
    assert.equal(database.prepare('SELECT COUNT(*) AS count FROM ImportBatches').get()!.count, 0);
    assert.equal(blockLoads, 0);

    // Real runtime metadata encodes both u128 totals, including a deficit. No precision-losing
    // Number or nonnegative principal field may replace that history in the unsigned payload.
    activated = true;
    await buildBackfillDatabase(new ActivityIndex(index), new AccountInvestmentDb(database), api);
    const batches = database.prepare('SELECT call_data FROM ImportBatches').all();
    assert.equal(batches.length, 1);
    const decoded = new GenericCall(registry, String(batches[0].call_data));
    const entries = decoded.args[1] as Vec<Struct>;
    assert.equal(entries.length, 2);
    const deficit = entries.find(entry => entry.getT('account').toHex() === outside)!;
    assert.equal(deficit.getT('transferInValueInMicrogons').toString(), '0');
    assert.equal(deficit.getT('transferOutValueInMicrogons').toString(), value);
    assert.equal(accounts.get(outside)!.net_investment_in_microgons, `-${value}`);
    assert.equal(accounts.get(wallet)!.status, 'ready');

    // A newly indexed live refund must not also remove the historical debit from the command.
    const gateway = metadata.asLatest.pallets.find(
      p => p.name.toString() === 'CrosschainTransfer',
    )!;
    const canceled = registry.lookup
      .getSiType(gateway.events.unwrap().type)
      .def.asVariant.variants.find(v => v.name.toString() === 'TransferOutCanceled')!;
    const refundArgs = ['Ethereum', hash.toHex()].map((v, i) =>
      registry.createType(registry.createLookupType(canceled.fields[i].type), v).toU8a(),
    );
    const refundEvents = Buffer.concat([
      Buffer.from([4, 0, 0, 0, 0, 0, gateway.index.toNumber(), canceled.index.toNumber()]),
      ...refundArgs,
      Buffer.from([0]),
    ]);
    index.prepare('INSERT INTO RuntimeMetadata VALUES(164,?)').run(bytes);
    index.prepare('INSERT INTO Blocks VALUES(2,?,164,?)').run(upgradedHash.toU8a(), refundEvents);
    await buildBackfillDatabase(new ActivityIndex(index), new AccountInvestmentDb(database), api);

    const refreshedPayload = String(
      database.prepare('SELECT call_data FROM ImportBatches').get()!.call_data,
    );
    assert.equal(refreshedPayload, String(batches[0].call_data));
    const refreshedCall = new GenericCall(registry, refreshedPayload);
    const refreshedImport = (refreshedCall.args[1] as Vec<Struct>).find(
      entry => entry.getT('account').toHex() === wallet,
    )!;
    assert.equal(refreshedImport.getT('transferOutValueInMicrogons').toString(), '14');
    assert.equal(refreshedImport.getT('transferInValueInMicrogons').toString(), value);
    assert.equal(accounts.get(wallet)!.status, 'ready');
    assert.deepEqual(JSON.parse(String(accounts.get(wallet)!.evidence_json)), frozenEvidence);
  } finally {
    database.close();
    index.close();
  }
});

it('reuses cached calls with the execution metadata at an upgrade boundary', async () => {
  const index = new DatabaseSync(':memory:');
  const database = new DatabaseSync(':memory:');
  try {
    const registry = new TypeRegistry();
    const metadata = new Metadata(
      registry,
      readFileSync(new URL('../../../metadata.scale', import.meta.url)),
    );
    registry.setMetadata(metadata);

    const calls = decorateExtrinsics(registry, metadata.asLatest, metadata.version);
    const value = '9007199254740993';
    const extrinsic = registry.createType(
      'Extrinsic',
      calls.balances.transferKeepAlive(wallet, value),
    );
    const parent = registry.createType('H256', `0x${'aa'.repeat(32)}`);
    const hash = `0x${'bb'.repeat(32)}`;
    const previousRuntime = new TypeRegistry();
    let downloads = 0;
    const api = {
      // api.at(hash) already chooses the execution runtime. Looking up parent again would use
      // an earlier runtime, which need not contain the current call definitions.
      at: async (block: string) => ({ registry: block === hash ? registry : previousRuntime }),
      rpc: {
        chain: {
          getBlock: async () => {
            downloads += 1;
            return { block: { header: { parentHash: parent }, extrinsics: [extrinsic] } };
          },
        },
      },
    } as unknown as ApiPromise;

    await new ReplayArchive(api, new ActivityIndex(index), new AccountInvestmentDb(database)).calls(
      hash,
    );
    const resumed = await new ReplayArchive(
      api,
      new ActivityIndex(index),
      new AccountInvestmentDb(database),
    ).calls(hash);
    assert.equal(downloads, 1);
    assert.equal(resumed[0].method.section, 'balances');
    assert.equal(resumed[0].method.method, 'transferKeepAlive');
    assert.equal(resumed[0].method.args[1].toString(), value);
    assert.equal(resumed[0].toHex(), extrinsic.toHex());
  } finally {
    database.close();
    index.close();
  }
});

it('consolidates provisional account rows when later registration establishes ownership', () => {
  const index = new DatabaseSync(':memory:');
  const database = new DatabaseSync(':memory:');
  const holding = `0x${'04'.repeat(32)}`;
  try {
    index.exec('CREATE TABLE AccountBlocks(accountId TEXT,blockNumber INTEGER)');
    for (const address of [wallet, miner, holding])
      index.prepare('INSERT INTO AccountBlocks VALUES(?,1)').run(address);
    new AccountInvestmentDb(database).initialize();
    new AccountInvestmentDb(database).discoverAccounts(new ActivityIndex(index), 1, 3);
    database
      .prepare('UPDATE Accounts SET net_investment_in_microgons=? WHERE default_account=?')
      .run('100', holding);
    assert.equal(database.prepare('SELECT COUNT(*) AS count FROM Accounts').get()!.count, 3);

    database
      .prepare(
        "INSERT INTO Movements VALUES(2,'registration',0,0,'OperationalAccountRegistered',?)",
      )
      .run(
        JSON.stringify({
          kind: 'operationalAccountRegistered',
          owner: wallet,
          defaultAccount: outside,
          wallets: [wallet, outside, miner, holding],
        }),
      );
    new AccountInvestmentDb(database).discoverAccounts(new ActivityIndex(index), 2, 3);
    assert.equal(
      database.prepare("SELECT COUNT(*) AS count FROM Accounts WHERE status='merged'").get()!.count,
      3,
    );
    assert.equal(
      database.prepare('SELECT status FROM Accounts WHERE default_account=?').get(outside)!.status,
      'pending',
    );
    assert.equal(
      database
        .prepare('SELECT net_investment_in_microgons FROM Accounts WHERE default_account=?')
        .get(holding)!.net_investment_in_microgons,
      '100',
    );
    assert.equal(
      database.prepare('SELECT default_account FROM Wallets WHERE address=?').get(holding)!
        .default_account,
      outside,
    );
  } finally {
    database.close();
    index.close();
  }
});

it('scan resumes the decoded index at the last complete range after a gap', async () => {
  const source = new DatabaseSync(':memory:');
  const cache = new DatabaseSync(':memory:');
  try {
    source.exec(
      'CREATE TABLE Blocks(blockNumber INTEGER PRIMARY KEY, blockHash BLOB, specVersion INTEGER, systemEvents BLOB); CREATE TABLE RuntimeMetadata(specVersion INTEGER, metadata BLOB)',
    );
    const registry = new TypeRegistry();
    const bytes = readFileSync(new URL('../../../metadata.scale', import.meta.url));
    const metadata = new Metadata(registry, bytes);
    registry.setMetadata(metadata);
    source.prepare('INSERT INTO RuntimeMetadata VALUES(163,?)').run(bytes);
    const pallet = metadata.asLatest.pallets.find(p => p.name.toString() === 'Balances')!;
    const transfer = registry.lookup
      .getSiType(pallet.events.unwrap().type)
      .def.asVariant.variants.find(v => v.name.toString() === 'Transfer')!;
    const args = [wallet, outside, 200n].map((v, i) =>
      registry.createType(registry.createLookupType(transfer.fields[i].type), v).toU8a(),
    );
    const encoded = Buffer.concat([
      Buffer.from([4, 0, 0, 0, 0, 0, pallet.index.toNumber(), transfer.index.toNumber()]),
      ...args,
      Buffer.from([0]),
    ]);
    const add = source.prepare('INSERT INTO Blocks VALUES(?,?,163,?)');
    add.run(1, Buffer.alloc(32, 1), encoded);
    add.run(3, Buffer.alloc(32, 3), encoded);
    const index = new ActivityIndex(source);
    const database = new AccountInvestmentDb(cache);
    const scan = (last: number) =>
      index.withReadSnapshot(async () => scanEvents(index, database, last));
    assert.equal((await scan(1)).height, 1);
    await assert.rejects(scan(3), /Missing indexed block/);
    assert.equal(cache.prepare('SELECT height FROM Cursor').get()!.height, 1);
    add.run(2, Buffer.alloc(32, 2), Buffer.from([0]));
    await assert.rejects(scan(3), /Empty system events/);
    source.prepare('UPDATE Blocks SET systemEvents=? WHERE blockNumber=2').run(encoded);
    assert.equal((await scan(3)).height, 3);
    assert.equal((await scan(3)).height, 3);
    const rows = cache.prepare('SELECT body FROM Movements ORDER BY height').all();
    assert.equal(rows.length, 3);
    assert.deepEqual(JSON.parse(String(rows[1].body)), {
      kind: 'walletTransfer',
      asset: 'Argon',
      from: wallet,
      to: outside,
      amount: '200',
    });
    source.prepare('INSERT INTO Blocks VALUES(4,?,165,?)').run(Buffer.alloc(32, 4), encoded);
    await assert.rejects(scan(4), /Unreviewed runtime spec 165/);
    assert.equal(cache.prepare('SELECT height FROM Cursor').get()!.height, 3);

    source.prepare('UPDATE Blocks SET blockHash=? WHERE blockNumber=3').run(Buffer.alloc(32, 9));
    await assert.rejects(scan(3), /differs from index/);

    cache.exec('PRAGMA user_version=6');
    await assert.rejects(scan(3), /format changed/);
    assert.equal(cache.prepare('PRAGMA user_version').get()!.user_version, 6);
    assert.equal(cache.prepare('SELECT COUNT(*) AS count FROM Movements').get()!.count, 3);
  } finally {
    cache.close();
    source.close();
  }
});

it('replay preserves historical ownership, signed net flows, gateway prices and refunds', async () => {
  const cache = new DatabaseSync(':memory:');
  try {
    cache.exec(
      'CREATE TABLE Movements(height INTEGER,hash TEXT,idx INTEGER,phase INTEGER,event TEXT,body TEXT)',
    );
    const add = cache.prepare('INSERT INTO Movements VALUES(1,?, ?,0,?,?)');
    const events = [
      { kind: 'walletTransfer', asset: 'Argon', from: wallet, to: miner, amount: '20' },
      {
        kind: 'operationalAccountRegistered',
        owner: wallet,
        defaultAccount: wallet,
        wallets: [wallet, miner],
      },
      { kind: 'walletTransfer', asset: 'Argon', from: wallet, to: miner, amount: '99' },
      {
        kind: 'transferRequested',
        route: 'Gateway',
        id: 'first',
        from: miner,
        asset: 'Argon',
        amount: '21',
        principal: '20',
      },
      { kind: 'transferRefunded', route: 'Gateway', id: 'first' },
      {
        kind: 'transferRequested',
        route: 'Gateway',
        id: 'second',
        from: wallet,
        asset: 'Argonot',
        amount: '101',
        principal: '100',
      },
      { kind: 'transferFinalized', route: 'Gateway', id: 'second' },
      { kind: 'gatewayDepositReceived', to: miner, asset: 'Argon', amount: '25' },
    ];
    const hash = `0x${'aa'.repeat(32)}`;
    events.forEach((m, i) =>
      add.run(
        hash,
        i,
        m.kind === 'walletTransfer' ? 'balances.Transfer' : m.kind,
        JSON.stringify(m),
      ),
    );
    // Gateway callbacks do not name a wallet and can run outside the request's extrinsic.
    cache.exec('UPDATE Movements SET phase=NULL WHERE idx=4');
    cache.exec('UPDATE Movements SET phase=1 WHERE idx=6');

    const api = {
      genesisHash: hash,
      at: async () => ({ query: {} }),
      rpc: {
        chain: {
          getBlock: async () => ({
            block: {
              extrinsics: [
                {
                  isSigned: true,
                  signer: { toHex: () => wallet },
                  method: { section: 'balances', method: 'transferKeepAlive' },
                },
              ],
            },
          }),
        },
      },
    };
    const accountAddress = seedAccount(cache, wallet, { [wallet]: '40', [miner]: '0' }, {});
    await assert.rejects(
      runReplay(cache, api as unknown as ApiPromise, accountAddress, 1),
      /verified historical microgonsPerArgonot/,
    );
    saveReview(cache, `${hash}:5`, {
      reason: 'Archived completed-frame average',
      microgonsPerArgonot: '500000',
    });
    const { ledger } = await runReplay(cache, api as unknown as ApiPromise, accountAddress, 1);
    assert.deepEqual(ledger.totals, { incoming: 65n, outgoing: 51n });
    assert.equal(ledger.netInvestmentInMicrogons, 14n);
    assert.equal(ledger.pending.size, 0);
  } finally {
    cache.close();
  }
});

it('retired mining hold transfers preserve investment without loading their blocks', async () => {
  const db = replayDatabase();
  const holding = `0x${'04'.repeat(32)}`;
  try {
    const add = db.prepare("INSERT INTO Movements VALUES(?,'block',?,0,?,?)");
    add.run(
      1,
      0,
      'tokenGateway.AssetReceived',
      JSON.stringify({
        kind: 'tokenGatewayDepositReceived',
        to: holding,
        asset: 'Argonot',
        amount: '5',
      }),
    );
    // Ownership is established by the later registration, even for an earlier internal move.
    add.run(
      1,
      1,
      'ownership.Transfer',
      JSON.stringify({
        kind: 'walletTransfer',
        from: holding,
        to: wallet,
        asset: 'Argonot',
        amount: '2',
      }),
    );
    add.run(
      1,
      2,
      'operationalAccounts.OperationalAccountRegistered',
      JSON.stringify({
        kind: 'operationalAccountRegistered',
        owner: wallet,
        defaultAccount: wallet,
        wallets: [wallet, miner, holding],
      }),
    );
    add.run(
      2,
      0,
      'TransferToArgonSettled',
      JSON.stringify({ kind: 'gatewayDepositReceived', to: holding, asset: 'Argon', amount: '30' }),
    );
    add.run(
      2,
      1,
      'balances.Transfer',
      JSON.stringify({
        kind: 'walletTransfer',
        from: holding,
        to: wallet,
        asset: 'Argon',
        amount: '20',
      }),
    );
    // The role was retired at v156. This later cleanup is still an owned-wallet movement.
    add.run(
      3,
      0,
      'ownership.Transfer',
      JSON.stringify({
        kind: 'walletTransfer',
        from: holding,
        to: wallet,
        asset: 'Argonot',
        amount: '3',
      }),
    );
    let blockLoads = 0;
    const api = {
      genesisHash: wallet,
      at: async () => ({ query: {} }),
      rpc: {
        chain: {
          getBlock: async () => {
            blockLoads += 1;
            throw Error('Indexed transfers must not load full blocks');
          },
        },
      },
    } as unknown as ApiPromise;
    const accountAddress = seedAccount(
      db,
      wallet,
      { [wallet]: '0', [miner]: '0', [holding]: '0' },
      {
        'block:0': { reason: 'Archived completed-frame price', microgonsPerArgonot: '2000000' },
      },
    );
    const archive = new ReplayArchive(api, new ActivityIndex(db));
    db.exec('CREATE TABLE AccountBlocks(accountId TEXT,blockNumber INTEGER)');
    new AccountInvestmentDb(db).discoverAccounts(new ActivityIndex(db), 3, 5);
    assert.equal(db.prepare('SELECT COUNT(*) AS count FROM Accounts').get()!.count, 1);
    assert.equal(
      db.prepare('SELECT default_account FROM Wallets WHERE address=?').get(holding)!
        .default_account,
      wallet,
    );
    const { ledger } = await runReplay(db, api, accountAddress, 3, 5, archive);
    assert.deepEqual(ledger.totals, { incoming: 40n, outgoing: 0n });
    assert.equal(blockLoads, 0);

    add.run(
      4,
      0,
      'balances.Transfer',
      JSON.stringify({
        kind: 'walletTransfer',
        from: holding,
        to: outside,
        asset: 'Argon',
        amount: '4',
      }),
    );
    const paid = await runReplay(db, api, accountAddress, 4, 5, archive);
    assert.deepEqual(paid.ledger.totals, {
      incoming: 40n,
      outgoing: 4n,
    });
    assert.equal(blockLoads, 0);
    await runReplay(db, api, accountAddress, 4, 5, archive);
    assert.equal(blockLoads, 0);

    add.run(
      4,
      1,
      'operationalAccounts.OperationalAccountRegistered',
      JSON.stringify({
        kind: 'operationalAccountRegistered',
        owner: outside,
        defaultAccount: outside,
        wallets: [outside, holding],
      }),
    );
    new AccountInvestmentDb(db).discoverAccounts(new ActivityIndex(db), 4, 5);
    await assert.rejects(
      runReplay(db, api, accountAddress, 4, 5, archive),
      /another operational owner/,
    );
  } finally {
    db.close();
  }
});

it('uses boundary transfers without decoding batches or Proxy calls', async () => {
  const db = replayDatabase();
  const pool = `0x${Buffer.from('modllqdPools').toString('hex').padEnd(64, '0')}`;
  try {
    const movements = [
      { kind: 'walletTransfer', asset: 'Argon', from: wallet, to: pool, amount: '100' },
      { kind: 'walletTransfer', asset: 'Argon', from: pool, to: wallet, amount: '20' },
      { kind: 'walletTransfer', asset: 'Argon', from: outside, to: wallet, amount: '50' },
      { kind: 'walletTransfer', asset: 'Argon', from: wallet, to: outside, amount: '7' },
      {
        kind: 'transferRequested',
        route: 'Gateway',
        id: 'sent',
        from: wallet,
        asset: 'Argon',
        principal: '23',
        tip: '2',
        amount: '25',
      },
      { kind: 'transferFinalized', route: 'Gateway', id: 'sent' },
    ];
    const insert = db.prepare("INSERT INTO Movements VALUES(1,'block',?,0,?,?)");
    movements.forEach((movement, index) =>
      insert.run(index, movement.kind, JSON.stringify(movement)),
    );
    const api = {
      rpc: {
        chain: {
          getBlock: async () => {
            throw Error('No full block is needed');
          },
        },
      },
    } as unknown as ApiPromise;
    const { ledger } = await runReplay(db, api, seedAccount(db, wallet, { [wallet]: '100' }), 1);

    assert.deepEqual(ledger.totals, { incoming: 150n, outgoing: 32n });
    assert.equal(ledger.pending.size, 0);
  } finally {
    db.close();
  }
});

it.each([
  { section: 'bonds', method: 'BondCreated', payerField: 'bonded_account_id', includesFee: false },
  { section: 'bonds', method: 'BondModified', includesFee: false },
  { section: 'vaults', method: 'BondCreated', payerField: 'bonded_account_id', includesFee: false },
  { section: 'vaults', method: 'BondModified', includesFee: false },
  { section: 'vaults', method: 'ObligationCreated', payerField: 'beneficiary', includesFee: false },
  { section: 'vaults', method: 'ObligationModified', includesFee: false },
  { section: 'vaults', method: 'FundsLocked', payerField: 'locker', includesFee: false },
  { section: 'vaults', method: 'FundsLocked', payerField: 'locker', includesFee: true },
  {
    section: 'vaults',
    method: 'FundsLocked',
    payerField: 'locker',
    includesFee: false,
    paysFee: false,
  },
])(
  'keeps a historical vault fee out of capital ($section.$method, amount included: $includesFee, payment: $paysFee)',
  async ({ section, method, payerField, includesFee, paysFee }) => {
    const registry = new TypeRegistry();
    const phase = registry.createType('u32', 0);
    const account = registry.createType('AccountId32', wallet);
    const operator = registry.createType('AccountId32', miner);
    const amount = registry.createType('u128', 15);
    const fields = [];
    const data = [];
    if (payerField) {
      fields.push(payerField);
      data.push(account);
    }
    if (includesFee) {
      fields.push('fee_revenue');
      data.push(amount);
    }

    const records = [
      {
        phase,
        event: { section: 'balances', method: 'Transfer', data: [account, operator, amount] },
      },
      { phase, event: { section: 'utility', method: 'ItemCompleted', data: [] } },
      {
        phase,
        event: { section: 'balances', method: 'Transfer', data: [account, operator, amount] },
      },
      { phase, event: { section: 'balances', method: 'Held', data: [account, amount] } },
      {
        phase,
        event: {
          section,
          method,
          data,
          meta: {
            fields: fields.map(name => ({
              name: registry.createType('Option<Text>', name),
            })),
          },
        },
      },
    ] as unknown as EventRecord[];
    if (paysFee === false) records.splice(2, 1);

    const fees = vaultFeeTransfers(records);
    const db = replayDatabase();
    try {
      const insert = db.prepare("INSERT INTO Movements VALUES(1,'block',?,0,?,?)");
      for (const [index, { event }] of records.entries()) {
        if (fees.has(index)) continue;
        const movement = decodeMovement(event);
        if (movement)
          insert.run(index, `${event.section}.${event.method}`, JSON.stringify(movement));
      }

      const api = {} as ApiPromise;
      const { ledger } = await runReplay(db, api, seedAccount(db, miner, { [miner]: '100' }), 1);
      assert.deepEqual(ledger.totals, { incoming: 115n, outgoing: 0n });
    } finally {
      db.close();
    }
  },
);

it('keeps mining funding and returns internal regardless of residual balances or holds', async () => {
  const source = new DatabaseSync(':memory:');
  const db = replayDatabase();
  const registry = new TypeRegistry();
  source.exec(`
    CREATE TABLE Blocks(blockNumber INTEGER PRIMARY KEY,blockHash BLOB,specVersion INTEGER,systemEvents BLOB);
    CREATE TABLE AccountBlocks(accountId TEXT,blockNumber INTEGER,activityMask INTEGER);
    CREATE TABLE ActivityKinds(bit INTEGER,name TEXT);
    INSERT INTO ActivityKinds VALUES(1,'transfer'),(2,'mining_bid'),(4,'mining_seat'),(2048,'fee'),(4096,'account_balance');
  `);
  for (const height of [1, 2, 3])
    source
      .prepare('INSERT INTO Blocks VALUES(?,?,163,?)')
      .run(height, Buffer.alloc(32, height), Buffer.from([0]));
  source.prepare('INSERT INTO AccountBlocks VALUES(?,2,6)').run(miner);
  source.prepare('INSERT INTO AccountBlocks VALUES(?,3,2048)').run(miner);
  source.prepare('INSERT INTO AccountBlocks VALUES(?,1,4)').run(wallet);

  // The funder's ARGONOT came from mining, so moving it to this miner and back is not capital.
  const amounts = [
    [1, 0, outside, wallet, 'Argon', '100'],
    [1, 1, wallet, miner, 'Argonot', '10'],
    [1, 2, wallet, miner, 'Argon', '1'],
    [3, 0, miner, wallet, 'Argonot', '15'],
    [3, 1, miner, wallet, 'Argon', '21'],
  ] as const;
  for (const [height, idx, from, to, asset, amount] of amounts)
    db.prepare('INSERT INTO Movements VALUES(?,?,?,0,?,?)').run(
      height,
      `0x${Buffer.alloc(32, height).toString('hex')}`,
      idx,
      'currency.Transfer',
      JSON.stringify({ kind: 'walletTransfer', from, to, asset, amount }),
    );

  const importedOnChain = new Set<string>();
  const historicalHash = registry.createType('H256', `0x${Buffer.alloc(32, 3).toString('hex')}`);
  const finalizedHash = registry.createType('H256', `0x${Buffer.alloc(32, 4).toString('hex')}`);
  const api = {
    genesisHash: registry.createType('H256'),
    rpc: {
      chain: {
        getFinalizedHead: async () => finalizedHash,
        getHeader: async () => ({ hash: finalizedHash, number: registry.createType('u32', 4) }),
        getBlockHash: async () => historicalHash,
      },
    },
    at: async (hash: string) => {
      const earlierHashes = [1, 2].map(height => `0x${Buffer.alloc(32, height).toString('hex')}`);
      const hashes = [historicalHash.toHex(), finalizedHash.toHex(), ...earlierHashes];
      assert.ok(hashes.includes(hash.toString()));
      return {
        consts: {
          balances: { existentialDeposit: registry.createType('u128', 1) },
          ownership: { existentialDeposit: registry.createType('u128', 1) },
        },
        query: {
          accountCommitments: {
            investmentHistoryBackfilledToBlock: async () => registry.createType('Option<u32>', 4),
            commitmentsByDefaultAccount: {
              multi: async (accounts: string[]) =>
                accounts.map(
                  account =>
                    new Struct(
                      registry,
                      { investmentHistoryBackfilledToBlock: 'Option<u32>' },
                      { investmentHistoryBackfilledToBlock: importedOnChain.has(account) ? 0 : 4 },
                    ),
                ),
            },
          },
          system: {
            account: async () =>
              registry.createType('AccountInfo', { data: { free: 500, reserved: 1 } }),
          },
          ownership: {
            account: async () => {
              return registry.createType('AccountData', { free: 10, reserved: 1 });
            },
          },
          miningSlot: {
            bidsForNextSlotCohort: async () => [],
            accountIndexLookup: async () => registry.createType('Option<u32>', null),
          },
        },
      };
    },
  } as unknown as ApiPromise;
  const index = new ActivityIndex(source);
  const database = new AccountInvestmentDb(db);

  // Source data, grouping, ledger and SQLite transactions are real; only archive state is supplied.
  async function regroup() {
    const archive = new ReplayArchive(api, index);
    await database.withGroupRebuild(async () => {
      database.discoverAccounts(index, 3, 4);
      database.applyMiningWalletGroups(inferMiningWallets(index, database, 3));
    });
    return archive;
  }

  try {
    const archive = await regroup();
    assert.deepEqual(
      database.wallets(wallet).map(row => row.address),
      [wallet, miner],
    );
    assert.equal(
      db.prepare('SELECT status FROM Accounts WHERE default_account=?').get(miner)!.status,
      'merged',
    );
    const result = await runReplay(db, api, wallet, 3, 4, archive);
    assert.deepEqual(result.ledger.totals, { incoming: 100n, outgoing: 0n });
    database.storeAccount(wallet, 'calculated', result.ledger.totals, result.evidence);

    await regroup();
    assert.equal(
      db
        .prepare('SELECT net_investment_in_microgons FROM Accounts WHERE default_account=?')
        .get(wallet)!.net_investment_in_microgons,
      '100',
    );

    // An unrelated funder changes the ownership evidence; invalidate the previous totals.
    db.prepare("INSERT INTO Movements VALUES(2,'another-funder',0,0,'currency.Transfer',?)").run(
      JSON.stringify({
        kind: 'walletTransfer',
        asset: 'Argon',
        from: outside,
        to: miner,
        amount: '1',
      }),
    );
    await regroup();
    assert.deepEqual(
      database.wallets(miner).map(row => row.address),
      [miner],
    );
    assert.equal(
      db.prepare('SELECT status FROM Accounts WHERE default_account=?').get(wallet)!.status,
      'pending',
    );
    assert.equal(
      db
        .prepare('SELECT net_investment_in_microgons FROM Accounts WHERE default_account=?')
        .get(wallet)!.net_investment_in_microgons,
      null,
    );
    db.exec("DELETE FROM Movements WHERE hash='another-funder'");

    db.prepare("UPDATE Accounts SET status='imported' WHERE default_account=?").run(miner);
    await assert.rejects(regroup(), /already imported history/);
    assert.deepEqual(
      database.wallets(miner).map(row => row.address),
      [miner],
    );
    assert.equal(
      db.prepare('SELECT status FROM Accounts WHERE default_account=?').get(miner)!.status,
      'imported',
    );
    db.prepare("UPDATE Accounts SET status='pending' WHERE default_account=?").run(miner);

    // Generated batches are submitted outside the job. Chain authority must be checked even
    // when the saved database still says ready, and when rebuilding from an empty membership.
    db.prepare('INSERT INTO Cursor VALUES(3,?)').run(historicalHash.toHex());
    database.recordObservation(api.genesisHash.toHex(), {
      height: 3,
      hash: historicalHash.toHex(),
    });
    database.storeGenesisBalances(new Map());
    importedOnChain.add(miner);
    db.prepare("UPDATE Accounts SET status='ready' WHERE default_account=?").run(miner);
    await assert.rejects(buildBackfillDatabase(index, database, api), /already imported history/);
    assert.equal(database.wallets(miner).length, 1);
    assert.equal(
      db.prepare('SELECT status FROM Accounts WHERE default_account=?').get(miner)!.status,
      'ready',
    );

    db.exec('DELETE FROM Wallets; DELETE FROM Accounts');
    await assert.rejects(buildBackfillDatabase(index, database, api), /already imported history/);
    assert.equal(db.prepare('SELECT COUNT(*) AS n FROM Wallets').get()!.n, 0);
    assert.equal(db.prepare('SELECT COUNT(*) AS n FROM ImportBatches').get()!.n, 0);
    importedOnChain.clear();

    // Mining rewards can be swept to the consolidation account without any initial seed.
    db.exec('DELETE FROM Movements WHERE height=1 AND idx IN (1,2)');
    await regroup();
    assert.deepEqual(
      database.wallets(wallet).map(row => row.address),
      [wallet, miner],
    );
    const unseeded = await runReplay(db, api, wallet, 3, 4);
    assert.deepEqual(unseeded.ledger.totals, { incoming: 100n, outgoing: 0n });
    const inference = JSON.parse(
      String(db.prepare('SELECT evidence_json FROM MiningWalletInferences').get()!.evidence_json),
    );
    assert.equal(inference.fundedMicrogons, '0');
    assert.equal(inference.fundedMicronots, '0');
    assert.equal(inference.grouped, true);

    // Funding stays internal even when the miner has not swept anything back yet.
    db.exec('DELETE FROM Movements WHERE height=3');
    db.prepare("INSERT INTO Movements VALUES(1,'mining-funding',1,0,'ownership.Transfer',?)").run(
      JSON.stringify({
        kind: 'walletTransfer',
        asset: 'Argonot',
        from: wallet,
        to: miner,
        amount: '10',
      }),
    );
    await regroup();
    assert.deepEqual(
      database.wallets(wallet).map(row => row.address),
      [wallet, miner],
    );
    const unswept = await runReplay(db, api, wallet, 3, 4);
    assert.deepEqual(unswept.ledger.totals, { incoming: 100n, outgoing: 0n });
  } finally {
    source.close();
    db.close();
  }
});

it('uses a fresh historical oracle before frame averages existed and preserves reviewed prices', async () => {
  const db = replayDatabase();
  const registry = new TypeRegistry();
  registry.setMetadata(
    new Metadata(registry, readFileSync(new URL('../../../metadata.scale', import.meta.url))),
  );
  const hash = registry.createType('H256', `0x${'ab'.repeat(32)}`);
  let now = 10;
  const api = {
    genesisHash: hash,
    at: async (parent: string) => {
      assert.equal(parent, hash.toString());
      return {
        consts: { priceIndex: { maxDowntimeTicksBeforeReset: registry.createType('u64', 60) } },
        query: {
          miningSlot: {},
          ticks: { currentTick: async () => registry.createType('u64', now) },
          priceIndex: {
            current: async () =>
              registry.createType('Option<ArgonPrimitivesPriceIndex>', {
                argonotUsdPrice: '9000000000000000000',
                argonUsdPrice: '2000000000000000000',
                tick: 8,
              }),
          },
        },
      };
    },
  } as unknown as ApiPromise;
  try {
    seedAccount(db, wallet, { [wallet]: '0' });
    db.prepare("INSERT INTO Movements VALUES(1,'block',0,0,'ownership.Transfer',?)").run(
      JSON.stringify({
        kind: 'walletTransfer',
        asset: 'Argonot',
        from: outside,
        to: wallet,
        amount: '9007199254740993',
      }),
    );
    const priced = await runReplay(db, api, wallet, 1);
    assert.equal(priced.ledger.netInvestmentInMicrogons, 40_532_396_646_334_468n);
    assert.equal(priced.evidence[0].priceSource, 'historical-oracle');
    assert.equal(priced.evidence[0].priceFrame, undefined);

    now = 100;
    await assert.rejects(runReplay(db, api, wallet, 1), /verified historical microgonsPerArgonot/);

    now = 10;
    saveReview(db, 'block:0', {
      reason: 'Independently verified boundary quote',
      microgonsPerArgonot: '7000000',
    });
    const reviewed = await runReplay(db, api, wallet, 1);
    assert.equal(reviewed.ledger.netInvestmentInMicrogons, 63_050_394_783_186_951n);
    assert.equal(reviewed.evidence[0].priceSource, 'reviewed');
  } finally {
    db.close();
  }
});

it('pins pending ARGONOT to the historical cutoff while previews advance', async () => {
  const db = replayDatabase();
  const registry = new TypeRegistry();
  registry.setMetadata(
    new Metadata(registry, readFileSync(new URL('../../../metadata.scale', import.meta.url))),
  );
  const units = '9007199254740993';
  const quotes = new Map([
    ['snapshot-1', 2_500_001n],
    ['snapshot-2', 5_000_001n],
  ]);
  let liveReads = 0;
  let historicalReads = 0;
  const api = {
    genesisHash: registry.createType('H256', wallet),
    at: async (hash: string) => ({
      consts: { priceIndex: { maxDowntimeTicksBeforeReset: registry.createType('u64', 60) } },
      query: {
        miningSlot: { nextFrameId: async () => registry.createType('u64', 3) },
        ticks: { currentTick: async () => registry.createType('u64', 10) },
        priceIndex: {
          current: async () => {
            assert.ok(hash.startsWith('snapshot-'));
            liveReads += 1;
            return registry.createType('Option<ArgonPrimitivesPriceIndex>', {
              argonotUsdPrice: String(quotes.get(hash)! * 1_000_000_000_000n),
              argonUsdPrice: '1000000000000000000',
              tick: 8,
            });
          },
          historicArgonotAverageByFrame: async () => {
            historicalReads += 1;
            return registry.createType('BTreeMap<u64,u128>', new Map([[1, '1200000']]));
          },
        },
      },
    }),
  } as unknown as ApiPromise;
  try {
    for (const [idx, address] of [wallet, outside].entries()) {
      seedAccount(db, address, { [address]: '0' });
      db.prepare(
        "INSERT INTO Movements VALUES(1,'block',?,0,'crosschainTransfer.TransferOutStarted',?)",
      ).run(
        idx,
        JSON.stringify({
          kind: 'transferRequested',
          route: 'Gateway',
          id: address,
          from: address,
          asset: 'Argonot',
          amount: units,
          principal: units,
          tip: '0',
        }),
      );
    }
    const index = new ActivityIndex(db);
    const firstArchive = new ReplayArchive(api, index, undefined, {
      height: 1,
      hash: 'snapshot-1',
    });
    for (const address of [wallet, outside]) {
      const { ledger, evidence } = await runReplay(db, api, address, 1, 2, firstArchive);
      assert.equal(
        ledger.netInvestmentInMicrogons,
        -((BigInt(units) * 2_500_001n + 999_999n) / 1_000_000n),
      );
      assert.equal(ledger.pending.size, 1);
      assert.equal(evidence[0].pending, true);
      assert.equal(evidence[0].priceSource, 'snapshot-oracle');
      assert.equal(evidence[0].priceBlockHash, 'snapshot-1');
    }
    assert.equal(liveReads, 1);
    assert.equal(historicalReads, 0);

    // Before activation, a preview can advance to a newer finalized snapshot.
    const refreshedArchive = new ReplayArchive(api, index, undefined, {
      height: 2,
      hash: 'snapshot-2',
    });
    const refreshed = await runReplay(db, api, wallet, 2, 3, refreshedArchive);
    assert.equal(
      refreshed.ledger.totals.outgoing,
      (BigInt(units) * 5_000_001n + 999_999n) / 1_000_000n,
    );
    assert.equal(refreshed.evidence[0].priceBlockHash, 'snapshot-2');
    assert.equal(liveReads, 2);

    // Once live accounting starts at block 2, later outcomes cannot reprice block 1 history.
    db.prepare(
      "INSERT INTO Movements VALUES(2,'settled',0,0,'crosschainTransfer.TransferOutFinalized',?)",
    ).run(JSON.stringify({ kind: 'transferFinalized', route: 'Gateway', id: wallet }));
    const frozen = await runReplay(db, api, wallet, 2, 2, firstArchive);
    assert.equal(
      frozen.ledger.totals.outgoing,
      (BigInt(units) * 2_500_001n + 999_999n) / 1_000_000n,
    );
    assert.equal(frozen.ledger.pending.size, 1);
    assert.equal(frozen.evidence[0].pending, true);
    assert.equal(frozen.evidence[0].priceBlockHash, 'snapshot-1');
    assert.equal(historicalReads, 0);

    const settled = await runReplay(db, api, wallet, 2, 3, refreshedArchive);
    assert.equal(
      settled.ledger.totals.outgoing,
      (BigInt(units) * 1_200_000n + 999_999n) / 1_000_000n,
    );
    assert.equal(settled.ledger.pending.size, 0);
    assert.equal(settled.evidence[0].pending, undefined);
    assert.equal(settled.evidence[0].priceSource, 'completed-frame-average');

    db.prepare('UPDATE Movements SET body=? WHERE height=2').run(
      JSON.stringify({ kind: 'transferRefunded', route: 'Gateway', id: wallet }),
    );
    db.prepare(
      "INSERT INTO Movements VALUES(3,'live',0,0,'crosschainTransfer.TransferOutStarted',?)",
    ).run(
      JSON.stringify({
        kind: 'transferRequested',
        route: 'Gateway',
        id: 'live-exit',
        from: wallet,
        asset: 'Argonot',
        amount: units,
        principal: units,
        tip: '0',
      }),
    );
    const refunded = await runReplay(db, api, wallet, 3, 3, refreshedArchive);
    assert.equal(refunded.ledger.totals.outgoing, 0n);
    assert.equal(refunded.ledger.pending.size, 0);
    assert.equal(liveReads, 2);

    const frozenAfterRefund = await runReplay(db, api, wallet, 3, 2, firstArchive);
    assert.deepEqual(frozenAfterRefund.ledger.totals, frozen.ledger.totals);
    assert.deepEqual(frozenAfterRefund.evidence, frozen.evidence);
  } finally {
    db.close();
  }
});

it('reuses the completed-frame price across account replays without loading full blocks', async () => {
  const registry = new TypeRegistry();
  const db = new DatabaseSync(':memory:');
  try {
    db.exec(
      'CREATE TABLE Movements(height INTEGER,hash TEXT,idx INTEGER,phase INTEGER,event TEXT,body TEXT)',
    );
    const add = db.prepare(
      "INSERT INTO Movements VALUES(1,'block',?,0,'TransferToArgonSettled',?)",
    );
    add.run(
      0,
      JSON.stringify({ kind: 'gatewayDepositReceived', to: wallet, asset: 'Argonot', amount: '1' }),
    );
    add.run(
      1,
      JSON.stringify({
        kind: 'gatewayDepositReceived',
        to: outside,
        asset: 'Argonot',
        amount: '2',
      }),
    );
    let priceReads = 0;
    const api = {
      genesisHash: wallet,
      at: async () => ({
        query: {
          miningSlot: { nextFrameId: async () => registry.createType('u64', 3) },
          priceIndex: {
            historicArgonotAverageByFrame: async () => {
              priceReads += 1;
              return registry.createType('BTreeMap<u64,u128>', new Map([[1, '2000000']]));
            },
          },
        },
      }),
    } as unknown as ApiPromise;
    const archive = new ReplayArchive(api, new ActivityIndex(db));
    for (const [address, expected] of [
      [wallet, 2n],
      [outside, 4n],
    ] as const) {
      const accountAddress = seedAccount(db, address, { [address]: '0' }, {});
      const { ledger } = await runReplay(db, api, accountAddress, 1, 2, archive);
      assert.equal(ledger.netInvestmentInMicrogons, expected);
    }
    assert.equal(priceReads, 1);
  } finally {
    db.close();
  }
});

it('historical replay leaves live inflows, requests and old-request refunds to the runtime', async () => {
  const db = replayDatabase();
  try {
    const add = db.prepare("INSERT INTO Movements VALUES(?,'block',?,0,?,?)");
    add.run(
      1,
      0,
      'TransferOutRequested',
      JSON.stringify({
        kind: 'transferRequested',
        route: 'Gateway',
        id: 'old',
        from: wallet,
        asset: 'Argon',
        amount: '60',
        principal: '55',
        tip: '5',
      }),
    );
    add.run(
      2,
      0,
      'TransferToArgonSettled',
      JSON.stringify({
        kind: 'gatewayDepositReceived',
        to: wallet,
        asset: 'Argon',
        amount: '100',
      }),
    );
    add.run(
      2,
      1,
      'TransferOutRequested',
      JSON.stringify({
        kind: 'transferRequested',
        route: 'Gateway',
        id: 'new',
        from: wallet,
        asset: 'Argon',
        amount: '20',
        principal: '20',
        tip: '0',
      }),
    );
    add.run(
      3,
      0,
      'TransferOutFinalized',
      JSON.stringify({
        kind: 'transferFinalized',
        route: 'Gateway',
        id: 'old',
      }),
    );
    const api = {} as ApiPromise;
    const accountAddress = seedAccount(db, wallet, { [wallet]: '30' }, {});
    const settled = await runReplay(db, api, accountAddress, 3, 2);
    assert.deepEqual(settled.ledger.totals, {
      incoming: 30n,
      outgoing: 60n,
    });
    assert.equal(settled.ledger.pending.size, 1);

    // Live accounting records the return, including when it happens before the import.
    db.prepare('UPDATE Movements SET body=? WHERE height=3').run(
      JSON.stringify({
        kind: 'transferRefunded',
        route: 'Gateway',
        id: 'old',
      }),
    );
    const refunded = await runReplay(db, api, accountAddress, 3, 2);
    assert.deepEqual(refunded.ledger.totals, {
      incoming: 30n,
      outgoing: 60n,
    });
  } finally {
    db.close();
  }
});

it('TokenGateway counts an escrow movement once and matches an ISMP refund to its request', async () => {
  const registry = new TypeRegistry();
  const acct = (hex: string) => registry.createType('AccountId32', hex);
  const escrow = acct('0x6d6f646ca09b1c60e86502450000000000000000000000000000000000000000');
  const sender = acct(wallet);
  const commitment = registry.createType('H256', `0x${'55'.repeat(32)}`);
  const value = registry.createType('u128', 25);
  const chain = registry.createType('Text', 'Ethereum');
  const phase = registry.createType('u32', 1);
  const event = (section: string, method: string, ...data: unknown[]) => ({
    phase,
    event: { section, method, data },
  });
  const records = [
    event('balances', 'Transfer', sender, acct(outside), value),
    event('utility', 'ItemCompleted'),
    event('balances', 'Transfer', sender, escrow, value),
    event('ismp', 'Request', null, null, null, commitment),
    event('tokenGateway', 'AssetTeleported', sender, acct(outside), value, chain, commitment),
    event('utility', 'ItemCompleted'),
    event('balances', 'Transfer', escrow, sender, value),
    event('tokenGateway', 'AssetRefunded', sender, value, chain),
    event(
      'ismp',
      'PostRequestTimeoutHandled',
      new Struct(registry, { commitment: 'H256' }, { commitment }),
    ),
    event('ownership', 'Minted', sender, value),
    event('tokenGateway', 'AssetReceived', sender, value, chain),
  ];
  const detected = tokenGatewayMovements(records as unknown as EventRecord[]);
  assert.equal(detected.has(0), false);
  assert.equal(detected.get(2), null);
  assert.equal(detected.get(6), null);
  assert.equal(detected.get(4)?.asset, 'Argon');
  assert.equal(detected.get(10)?.asset, 'Argonot');

  const cache = replayDatabase();
  try {
    const add = cache.prepare('INSERT INTO Movements VALUES(1,?,?,0,?,?)');
    for (const i of [4, 7, 10])
      add.run('block', i, records[i].event.method, JSON.stringify(detected.get(i)));
    const accountAddress = seedAccount(
      cache,
      wallet,
      { [wallet]: '10' },
      {
        'block:10': { reason: 'Prior frame average', microgonsPerArgonot: '2000000' },
      },
    );
    const api = { genesisHash: wallet, at: async () => ({ query: {} }) };
    const { ledger, evidence } = await runReplay(
      cache,
      api as unknown as ApiPromise,
      accountAddress,
      1,
    );
    assert.deepEqual(ledger.totals, { incoming: 60n, outgoing: 0n });
    assert.equal(evidence[1].refundedCommitment, commitment.toHex());
    const manualRefundId = `0x${'77'.repeat(32)}`;
    add.run(
      'block',
      11,
      'AssetTeleported',
      JSON.stringify({ ...detected.get(4), id: manualRefundId }),
    );
    const exported = await runReplay(cache, api as unknown as ApiPromise, accountAddress, 1);
    assert.deepEqual(exported.ledger.totals, {
      incoming: 60n,
      outgoing: 25n,
    });
    assert.equal(exported.ledger.pending.size, 0);
    // A manual refund returns the same escrowed principal through sudo, with no ISMP timeout.
    const recoveryApi = {
      ...api,
      rpc: {
        chain: {
          getBlock: async () => ({
            block: { extrinsics: [{ method: { section: 'sudo', method: 'sudo' } }] },
          }),
        },
      },
    };
    add.run(
      'block',
      12,
      'balances.Transfer',
      JSON.stringify({
        kind: 'walletTransfer',
        asset: 'Argon',
        from: escrow.toHex(),
        to: wallet,
        amount: '25',
      }),
    );
    saveReview(cache, 'block:12', {
      reason: 'Finalized Root recovery from TokenGateway escrow',
      refundedTokenGatewayCommitment: manualRefundId,
    });
    const recovered = await runReplay(
      cache,
      recoveryApi as unknown as ApiPromise,
      accountAddress,
      1,
    );
    assert.deepEqual(recovered.ledger.totals, ledger.totals);

    cache.prepare('UPDATE Movements SET height=2 WHERE idx IN (7,12)').run();
    const recoveredAfterActivation = await runReplay(
      cache,
      recoveryApi as unknown as ApiPromise,
      accountAddress,
      2,
      2,
    );
    assert.deepEqual(recoveredAfterActivation.ledger.totals, { incoming: 60n, outgoing: 50n });
    assert.equal(
      recoveredAfterActivation.evidence.some(entry => entry.block >= 2),
      false,
    );
  } finally {
    cache.close();
  }
});

it('TokenGateway credits a deposit before the embedded call spends it', async () => {
  const registry = new TypeRegistry();
  const acct = (value: string) => registry.createType('AccountId32', value);
  const value = registry.createType('u128', 37);
  const phase = registry.createType('u32', 3);
  const event = (section: string, method: string, ...data: unknown[]) => ({
    phase,
    event: { section, method, data },
  });
  const records = [
    event('balances', 'Transfer', acct(escrow), acct(wallet), value),
    event('balances', 'Transfer', acct(wallet), acct(outside), value),
    event('tokenGateway', 'AssetReceived', acct(wallet), value, { toJSON: () => ({ evm: 1 }) }),
  ];
  const movements = tokenGatewayMovements(records as unknown as EventRecord[]);
  assert.equal(movements.get(0), null);
  assert.deepEqual(movements.get(2), {
    kind: 'tokenGatewayDepositReceived',
    to: wallet,
    asset: 'Argon',
    amount: '37',
    creditEventIndex: 0,
  });
  const db = replayDatabase();
  try {
    const add = db.prepare("INSERT INTO Movements VALUES(1,'b',?,0,?,?)");
    add.run(
      1,
      'balances.Transfer',
      JSON.stringify({
        kind: 'walletTransfer',
        asset: 'Argon',
        from: wallet,
        to: outside,
        amount: '37',
      }),
    );
    add.run(2, 'tokenGateway.AssetReceived', JSON.stringify(movements.get(2)));
    const api = {
      rpc: {
        chain: {
          getBlock: async () => ({
            block: { extrinsics: [{ method: { section: 'ismp', method: 'handleUnsigned' } }] },
          }),
        },
      },
    };
    const accountAddress = seedAccount(
      db,
      wallet,
      { [wallet]: '0' },
      {
        'b:1': { treatment: 'capital', reason: 'Signed call embedded in the ISMP request' },
      },
    );
    const { ledger } = await runReplay(db, api as unknown as ApiPromise, accountAddress, 1);
    assert.deepEqual(ledger.totals, { incoming: 37n, outgoing: 37n });
  } finally {
    db.close();
  }
});

it('localchain debits at the request and matches later confirmations in notebook order', async () => {
  const db = replayDatabase();
  try {
    db.exec('CREATE TABLE Blocks(blockNumber INTEGER PRIMARY KEY,blockHash BLOB)');
    const blocks = [Buffer.alloc(32, 1), Buffer.alloc(32, 2)];
    const insert = db.prepare('INSERT INTO Blocks VALUES(?,?)');
    blocks.forEach((hash, i) => insert.run(i + 1, hash));
    const add = db.prepare('INSERT INTO Movements VALUES(?,?,?,0,?,?)');
    const [first, last] = blocks.map(b => `0x${b.toString('hex')}`);
    add.run(
      1,
      first,
      0,
      'TransferToLocalchain',
      JSON.stringify({
        kind: 'transferRequested',
        route: 'Localchain',
        id: '13',
        from: wallet,
        asset: 'Argon',
        amount: '50',
      }),
    );
    add.run(
      2,
      last,
      0,
      'TransferFromLocalchain',
      JSON.stringify({ kind: 'localchainDepositReceived', to: wallet, notary: '1', amount: '20' }),
    );
    add.run(
      2,
      last,
      1,
      'NotebookSubmitted',
      JSON.stringify({ kind: 'notebookSubmitted', notary: '1', number: '3' }),
    );
    const chainTransfers = [
      { isToLocalchain: true, asToLocalchain: { transferId: 13 } },
      { isToMainchain: true, asToMainchain: { accountId: { toHex: () => wallet }, amount: 20 } },
    ];
    const args = [[{ header: { notaryId: 1, notebookNumber: 3, chainTransfers } }]];
    const api = {
      at: async (h: string) => ({
        query: { chainTransfer: { pendingTransfersOut: async () => ({ isSome: h === first }) } },
      }),
      rpc: { chain: { getBlock: async () => ({ block: { extrinsics: [{ method: { args } }] } }) } },
    };
    const run = () =>
      runReplay(
        db,
        api as unknown as ApiPromise,
        seedAccount(db, wallet, { [wallet]: '30' }, {}),
        2,
      );
    assert.deepEqual((await run()).ledger.totals, {
      incoming: 50n,
      outgoing: 50n,
    });
    chainTransfers.reverse();
    assert.equal((await run()).ledger.netInvestmentInMicrogons, 0n);

    // The same notebook after activation must not add its inbound deposit to history again.
    const historical = await runReplay(
      db,
      api as unknown as ApiPromise,
      seedAccount(db, wallet, { [wallet]: '30' }, {}),
      2,
      2,
    );
    assert.deepEqual(historical.ledger.totals, {
      incoming: 30n,
      outgoing: 50n,
    });
    assert.equal(historical.ledger.pending.size, 1);
    assert.equal(historical.evidence[0].pending, true);
  } finally {
    db.close();
  }
});

it('debits TokenGateway exports immediately and reverses the original historical value on refund', async () => {
  const db = new DatabaseSync(':memory:');
  try {
    db.exec(
      'CREATE TABLE Movements(height INTEGER,hash TEXT,idx INTEGER,phase INTEGER,event TEXT,body TEXT)',
    );
    const insert = db.prepare("INSERT INTO Movements VALUES(1,'block',?,0,?,?)");
    const accountAddress = seedAccount(
      db,
      wallet,
      { [wallet]: '40' },
      {
        'block:0': { reason: 'Completed frame price at export', microgonsPerArgonot: '1500000' },
      },
    );
    const api = { genesisHash: wallet, at: async () => ({ query: {} }) } as unknown as ApiPromise;
    const run = async () => (await runReplay(db, api, accountAddress, 1)).ledger.totals;
    insert.run(
      0,
      'tokenGateway.AssetTeleported',
      JSON.stringify({
        kind: 'tokenGatewayTransferRequested',
        from: wallet,
        asset: 'Argonot',
        id: 'request',
        amount: '100',
        chain: 'Ethereum',
        fee: '5',
      }),
    );
    insert.run(
      1,
      'crosschainTransfer.TransferToArgonSettled',
      JSON.stringify({ kind: 'gatewayDepositReceived', to: wallet, asset: 'Argon', amount: '20' }),
    );
    assert.deepEqual(await run(), { incoming: 60n, outgoing: 155n });
    insert.run(
      2,
      'tokenGateway.AssetRefunded',
      JSON.stringify({
        kind: 'tokenGatewayTransferRefunded',
        to: wallet,
        asset: 'Argonot',
        timeouts: ['request'],
        amount: '100',
        chain: 'Ethereum',
        refundedFee: '5',
      }),
    );
    assert.deepEqual(await run(), { incoming: 60n, outgoing: 0n });
    insert.run(
      3,
      'tokenGateway.AssetRefunded',
      JSON.stringify({
        kind: 'tokenGatewayTransferRefunded',
        to: wallet,
        amount: '100',
        chain: 'Ethereum',
        timeouts: ['request'],
      }),
    );
    await assert.rejects(run(), /original ISMP commitment/);
  } finally {
    db.close();
  }
});

function seedAccount(
  database: DatabaseSync,
  defaultAccount: string,
  opening: Record<string, string>,
  reviews: Record<string, Review> = {},
) {
  new AccountInvestmentDb(database).initialize();
  const insert = database.prepare(
    'INSERT OR IGNORE INTO Wallets(address,default_account,opening_value_in_microgons) VALUES(?,?,?)',
  );
  for (const [address, value] of Object.entries(opening))
    insert.run(address, defaultAccount, value);
  for (const [key, review] of Object.entries(reviews)) saveReview(database, key, review);
  return defaultAccount;
}

function saveReview(database: DatabaseSync, key: string, review: Review) {
  database
    .prepare('INSERT OR REPLACE INTO EventReviews VALUES(?,?)')
    .run(key, JSON.stringify(review));
}

async function runReplay(
  database: DatabaseSync,
  api: ApiPromise,
  defaultAccount: string,
  cutoff: number,
  historyFromBlock = cutoff + 1,
  archive = new ReplayArchive(api, new ActivityIndex(database)),
) {
  const reviews = Object.fromEntries(
    database
      .prepare('SELECT event_key,details_json FROM EventReviews')
      .all()
      .map(row => [String(row.event_key), JSON.parse(String(row.details_json))]),
  ) as Record<string, Review>;
  const ledger = new InvestmentLedger(new AccountInvestmentDb(database), defaultAccount);
  const evidence = await replayAccount(
    new AccountInvestmentDb(database),
    archive,
    ledger,
    cutoff,
    historyFromBlock,
    reviews,
  );
  return { ledger, evidence };
}

function replayDatabase() {
  const database = new DatabaseSync(':memory:');
  new AccountInvestmentDb(database).initialize();
  return database;
}

it('keeps negative boundary flows through reinvestment and imports deficits but omits empty histories', async () => {
  const db = replayDatabase();
  try {
    const collector = `0x6d6f646c${'11'.repeat(28)}`;
    const movements = [
      { from: outside, to: wallet, amount: '5000' },
      { from: collector, to: wallet, amount: '25000' },
      { from: wallet, to: outside, amount: '26000' },
      { from: outside, to: wallet, amount: '5000' },
      { from: wallet, to: miner, amount: '1000' },
      { from: outside, to: wallet, amount: '20000' },
    ];
    for (const [index, movement] of movements.entries())
      db.prepare("INSERT INTO Movements VALUES(?,'net-flow',0,0,'balances.Transfer',?)").run(
        index + 1,
        JSON.stringify({ kind: 'walletTransfer', asset: 'Argon', ...movement }),
      );
    const api = {} as ApiPromise;
    const address = seedAccount(db, wallet, { [wallet]: '0', [miner]: '0' });
    const database = new AccountInvestmentDb(db);
    db.prepare('INSERT INTO Accounts(default_account) VALUES(?)').run(wallet);
    for (const [lastBlock, expected] of [
      [3, -21000n],
      [5, -16000n],
      [6, 4000n],
    ] as const) {
      const { ledger, evidence } = await runReplay(db, api, address, lastBlock);
      assert.equal(ledger.netInvestmentInMicrogons, expected);
      database.storeAccount(wallet, 'ready', ledger.totals, evidence);
      assert.equal(
        db
          .prepare('SELECT net_investment_in_microgons FROM Accounts WHERE default_account=?')
          .get(wallet)!.net_investment_in_microgons,
        String(expected),
      );
    }
    // A negative historical result is still an import: future funding must offset it.
    const { ledger, evidence } = await runReplay(db, api, address, 3);
    database.storeAccount(wallet, 'ready', ledger.totals, evidence);
    const empty = `0x${'04'.repeat(32)}`;
    seedAccount(db, empty, { [empty]: '0' });
    db.prepare('INSERT INTO Accounts(default_account) VALUES(?)').run(empty);
    database.storeAccount(empty, 'ready', { incoming: 0n, outgoing: 0n }, []);
    const imports = database.readyImports();
    assert.equal(imports.length, 1);
    assert.deepEqual(Object.values(imports[0]), [wallet, '5000', '26000']);
    assert.equal(database.unfinishedAccounts(), 1);
    database.setAccountStatus(wallet, 'imported');
    assert.equal(database.unfinishedAccounts(), 0);
  } finally {
    db.close();
  }
});

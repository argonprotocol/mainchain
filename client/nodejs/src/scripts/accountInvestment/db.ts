import { DatabaseSync } from 'node:sqlite';
import { existsSync, realpathSync } from 'node:fs';
import { u8aToHex } from '@polkadot/util';
import { decodeAddress, isAddress } from '@polkadot/util-crypto';
import type { Movement } from './events.js';
import { account, isPalletAccount, type InvestmentLedger } from './ledger.js';
import type { Evidence, Review } from './replay.js';
import type { MiningWalletInference } from './miningWallets.js';
import type { AuxiliaryWalletInference } from './auxiliaryWallets.js';

export const rulesVersion = 9;
export type Cursor = { height: number; hash: string };
export type MovementRow = {
  height: number;
  hash: string;
  idx: number;
  phase: number | null;
  event: string;
  body: string;
};
type WalletRecord = {
  address: string;
  default_account: string;
  /** Opening investment in microgons; null requires genesis verification. */
  opening_value_in_microgons: string | null;
  error: string | null;
};

export type GenesisBalance = { microgons: bigint; micronots: bigint };
export type ImportBatch = {
  kind: 'accounts' | 'completion';
  accounts: readonly string[];
  callData: string;
};

export function openBackfillDatabases(indexPath: string, databasePath: string) {
  if (existsSync(databasePath) && realpathSync(databasePath) === realpathSync(indexPath))
    throw Error('Use a separate backfill database; the Apps index is read-only');

  const index = new DatabaseSync(indexPath, { readOnly: true });
  try {
    const database = new DatabaseSync(databasePath);
    return { index: new ActivityIndex(index), database: new AccountInvestmentDb(database) };
  } catch (error) {
    index.close();
    throw error;
  }
}

/** Read-only access to the existing Apps activity index. */
export class ActivityIndex {
  constructor(private readonly connection: DatabaseSync) {}

  close() {
    this.connection.close();
  }

  async withReadSnapshot<T>(read: () => Promise<T>): Promise<T> {
    this.connection.exec('BEGIN');
    try {
      const result = await read();
      this.connection.exec('COMMIT');
      return result;
    } catch (error) {
      this.connection.exec('ROLLBACK');
      throw error;
    }
  }

  latestBlockNumber() {
    return Number(
      this.connection.prepare('SELECT MAX(blockNumber) AS height FROM Blocks').get()!.height,
    );
  }

  blockHash(height: number): string {
    const row = this.connection
      .prepare('SELECT blockHash FROM Blocks WHERE blockNumber=?')
      .get(height);
    if (!row) throw Error(`Missing indexed block ${height}`);
    return u8aToHex(row.blockHash as Uint8Array);
  }

  blocks(first: number, last: number) {
    return this.connection
      .prepare(
        'SELECT blockNumber,blockHash,specVersion,systemEvents FROM Blocks WHERE blockNumber BETWEEN ? AND ? ORDER BY blockNumber',
      )
      .iterate(first, last) as Iterable<{
      blockNumber: number;
      blockHash: Uint8Array;
      specVersion: number;
      systemEvents: Uint8Array;
    }>;
  }

  metadata(specVersion: number) {
    return this.connection
      .prepare('SELECT metadata FROM RuntimeMetadata WHERE specVersion=?')
      .get(specVersion)?.metadata as Uint8Array | undefined;
  }

  accounts(lastBlock: number) {
    const rows = this.connection
      .prepare('SELECT DISTINCT accountId FROM AccountBlocks WHERE blockNumber <= ?')
      .all(lastBlock);
    const accounts: string[] = [];

    for (const row of rows) {
      const address = String(row.accountId);
      // Historical indexes also recorded whole structs whose type contains AccountId.
      // Decoded movements supply their actual recipients; the index key is not an address.
      if (!isAddress(address)) continue;

      const decoded = decodeAddress(address);
      if (decoded.length !== 32) continue;

      accounts.push(u8aToHex(decoded));
    }

    return accounts;
  }

  accountActivity(lastBlock: number) {
    return this.connection
      .prepare(
        `SELECT accountId,activityMask,MIN(blockNumber) AS firstBlock,MAX(blockNumber) AS lastBlock
         FROM AccountBlocks WHERE blockNumber <= ? GROUP BY accountId,activityMask`,
      )
      .all(lastBlock) as {
      accountId: string;
      activityMask: number;
      firstBlock: number;
      lastBlock: number;
    }[];
  }

  activityKinds() {
    return this.connection.prepare('SELECT bit,name FROM ActivityKinds').all() as {
      bit: number;
      name: string;
    }[];
  }

  hasOwnedPositions(accounts: readonly string[]) {
    const placeholders = accounts.map(() => '?').join(',');
    return Boolean(
      this.connection
        .prepare(
          `SELECT 1 FROM VaultOwners WHERE accountId IN (${placeholders})
           UNION ALL SELECT 1 FROM BitcoinLockOwners WHERE accountId IN (${placeholders}) LIMIT 1`,
        )
        .get(...accounts, ...accounts),
    );
  }

  accountActivityBlocks(accounts: readonly string[], mask: number, lastBlock: number) {
    const placeholders = accounts.map(() => '?').join(',');
    return this.connection
      .prepare(
        `SELECT DISTINCT blockNumber FROM AccountBlocks WHERE accountId IN (${placeholders})
         AND activityMask & ? != 0 AND blockNumber <= ? ORDER BY blockNumber`,
      )
      .all(...accounts, mask, lastBlock)
      .map(row => Number(row.blockNumber));
  }
}

/** Writable investment records, replay progress and archive-call cache. */
export class AccountInvestmentDb {
  constructor(private readonly connection: DatabaseSync) {}

  close() {
    this.connection.close();
  }

  /** Publish membership and invalidate affected calculations together; a failed proof keeps
   * the previous grouping. Unsigned import batches are cleared by the job before regrouping. */
  async withGroupRebuild(rebuild: () => Promise<readonly string[] | void>) {
    this.connection.exec('BEGIN IMMEDIATE');
    try {
      const previous = new Map(this.walletGroups().map(row => [row.address, row.default_account]));
      const imported = new Set(
        this.connection
          .prepare("SELECT default_account FROM Accounts WHERE status='imported'")
          .all()
          .map(row => String(row.default_account)),
      );
      const importedOnChain = await rebuild();
      for (const account of importedOnChain ?? []) imported.add(account);

      const changed = new Set<string>();
      for (const row of this.walletGroups()) {
        const before = previous.get(row.address) ?? row.address;
        if (before === row.default_account) continue;
        if (before) changed.add(before);
        changed.add(row.default_account);
      }

      for (const account of changed) {
        if (imported.has(account))
          throw Error(`Cannot change already imported history for ${account}`);

        this.connection
          .prepare(
            `UPDATE Accounts SET status='pending',net_investment_in_microgons=NULL,
             transfer_in_value_in_microgons=NULL,transfer_out_value_in_microgons=NULL,
             evidence_json=NULL,error=NULL
             WHERE default_account=? AND status NOT IN ('merged','excluded')`,
          )
          .run(account);
      }
      this.connection.exec('COMMIT');
    } catch (error) {
      this.connection.exec('ROLLBACK');
      throw error;
    }
  }

  walletGroups() {
    return this.connection
      .prepare('SELECT * FROM Wallets ORDER BY address')
      .all() as WalletRecord[];
  }

  walletMovements(wallet: string, lastBlock: number) {
    return this.connection
      .prepare(
        `SELECT * FROM Movements WHERE height <= ? AND
         (json_extract(body,'$.from')=? OR json_extract(body,'$.to')=?) ORDER BY height,idx`,
      )
      .all(lastBlock, wallet, wallet) as MovementRow[];
  }

  registrations(lastBlock: number) {
    return this.connection
      .prepare(
        `SELECT body FROM Movements WHERE json_extract(body,'$.kind')='operationalAccountRegistered'
         AND height <= ? ORDER BY height,idx`,
      )
      .all(lastBlock)
      .map(
        row =>
          JSON.parse(String(row.body)) as Extract<
            Movement,
            { kind: 'operationalAccountRegistered' }
          >,
      );
  }

  applyMiningWalletGroups(inferences: readonly MiningWalletInference[]) {
    this.connection.exec('DELETE FROM MiningWalletInferences');
    for (const inference of inferences) {
      this.connection
        .prepare('INSERT INTO MiningWalletInferences VALUES(?,?,?,?)')
        .run(
          inference.wallet,
          inference.consolidationAccount,
          inference.grouped ? 1 : 0,
          json(inference),
        );
      if (inference.grouped) {
        this.connection
          .prepare('UPDATE Wallets SET default_account=? WHERE address=?')
          .run(inference.consolidationAccount, inference.wallet);
      }
    }
    this.refreshMergedAccounts();
  }

  applyAuxiliaryWalletGroups(inferences: readonly AuxiliaryWalletInference[]) {
    this.connection.exec('DELETE FROM AuxiliaryWalletInferences');
    const insert = this.connection.prepare('INSERT INTO AuxiliaryWalletInferences VALUES(?,?,?,?)');
    const update = this.connection.prepare('UPDATE Wallets SET default_account=? WHERE address=?');
    for (const inference of inferences) {
      insert.run(
        inference.wallet,
        inference.consolidationAccount,
        inference.grouped ? 1 : 0,
        json(inference),
      );
      if (inference.grouped) update.run(inference.consolidationAccount, inference.wallet);
    }
    this.refreshMergedAccounts();
  }

  cursor() {
    return this.connection.prepare('SELECT * FROM Cursor').get() as Cursor | undefined;
  }

  storeMovements(previousHeight: number, cursor: Cursor, rows: readonly MovementRow[]) {
    this.connection.exec('BEGIN IMMEDIATE');
    try {
      if ((this.cursor()?.height ?? 0) !== previousHeight)
        throw Error('Another scanner changed the database. Rerun the job.');

      const insert = this.connection.prepare('INSERT INTO Movements VALUES(?,?,?,?,?,?)');
      for (const row of rows)
        insert.run(row.height, row.hash, row.idx, row.phase, row.event, row.body);

      this.connection.exec('DELETE FROM Cursor');
      this.connection.prepare('INSERT INTO Cursor VALUES(?,?)').run(cursor.height, cursor.hash);
      this.connection.exec('COMMIT');
    } catch (error) {
      this.connection.exec('ROLLBACK');
      throw error;
    }
  }

  discoverAccounts(index: ActivityIndex, observedBlock: number, historyFromBlock: number) {
    const addresses = new Set<string>();

    for (const address of index.accounts(observedBlock)) addresses.add(address);

    for (const row of this.connection.prepare('SELECT address FROM GenesisBalances').all())
      addresses.add(String(row.address));

    for (const row of this.connection
      .prepare(
        "SELECT json_extract(body,'$.from') AS address FROM Movements WHERE json_extract(body,'$.from') IS NOT NULL UNION SELECT json_extract(body,'$.to') AS address FROM Movements WHERE json_extract(body,'$.to') IS NOT NULL",
      )
      .all())
      addresses.add(String(row.address));

    const registrations = this.registrations(historyFromBlock - 1);
    const groups = new Map<string, { defaultAccount: string; wallets: Set<string> }>();
    const owners = new Map<string, Set<string>>();
    for (const registration of registrations) {
      const group = groups.get(registration.owner) ?? {
        defaultAccount: registration.defaultAccount,
        wallets: new Set<string>(),
      };
      group.defaultAccount = registration.defaultAccount;
      for (const wallet of registration.wallets) {
        addresses.add(wallet);
        group.wallets.add(wallet);
        const walletOwners = owners.get(wallet) ?? new Set<string>();
        walletOwners.add(registration.owner);
        owners.set(wallet, walletOwners);
      }

      groups.set(registration.owner, group);
    }

    const insertWallet = this.connection.prepare(
      'INSERT INTO Wallets(address,default_account,opening_value_in_microgons,error) VALUES(?,?,?,?) ON CONFLICT(address) DO UPDATE SET default_account=excluded.default_account,error=excluded.error',
    );
    const insertAccount = this.connection.prepare(
      'INSERT INTO Accounts(default_account,status,error) VALUES(?,?,?) ON CONFLICT(default_account) DO NOTHING',
    );

    for (const sourceAddress of addresses) {
      const address = account(sourceAddress);

      try {
        const walletOwners = owners.get(address);
        if (walletOwners && walletOwners.size > 1)
          throw Error(`Historical wallet belongs to more than one operational owner: ${address}`);

        let defaultAccount = address;
        if (walletOwners) {
          const group = groups.get([...walletOwners][0])!;
          if ([...group.wallets].some(wallet => owners.get(wallet)!.size > 1))
            throw Error('Historical wallet was reused by another operational owner');
          defaultAccount = group.defaultAccount;
        }
        const allocation = this.connection
          .prepare('SELECT microgons,micronots FROM GenesisBalances WHERE address=?')
          .get(address);
        const opening = allocation ? null : '0';
        const excluded = isPalletAccount(address);
        insertWallet.run(address, defaultAccount, opening, null);
        insertAccount.run(
          defaultAccount,
          excluded ? 'excluded' : 'pending',
          excluded ? 'Pallet-owned custody account' : null,
        );
      } catch (error) {
        const reason = error instanceof Error ? error.message : String(error);
        insertWallet.run(address, address, null, reason);
        insertAccount.run(address, 'needs_review', reason);
      }
    }

    // New registration evidence can consolidate provisional standalone rows. Keep their audit
    // values, but only the canonical account may produce an import or block completion.
    this.refreshMergedAccounts();
  }

  network() {
    return this.connection.prepare('SELECT genesis_hash FROM BackfillState WHERE id=1').get()
      ?.genesis_hash;
  }

  recordObservation(genesisHash: string, cursor: Cursor) {
    this.connection
      .prepare(
        'INSERT INTO BackfillState(id,genesis_hash,observed_block,observed_hash) VALUES(1,?,?,?) ON CONFLICT(id) DO UPDATE SET observed_block=excluded.observed_block,observed_hash=excluded.observed_hash',
      )
      .run(genesisHash, cursor.height, cursor.hash);
  }

  hasGenesisBalances() {
    return Boolean(
      this.connection.prepare('SELECT genesis_loaded FROM BackfillState WHERE id=1').get()
        ?.genesis_loaded,
    );
  }

  storeGenesisBalances(balances: ReadonlyMap<string, GenesisBalance>) {
    this.connection.exec('BEGIN IMMEDIATE');
    try {
      const insert = this.connection.prepare(
        'INSERT OR REPLACE INTO GenesisBalances VALUES(?,?,?)',
      );
      for (const [address, values] of balances)
        insert.run(address, String(values.microgons), String(values.micronots));
      this.connection.exec('UPDATE BackfillState SET genesis_loaded=1 WHERE id=1');
      this.connection.exec('COMMIT');
    } catch (error) {
      this.connection.exec('ROLLBACK');
      throw error;
    }
  }

  accounts() {
    return this.connection
      .prepare(
        "SELECT default_account FROM Accounts WHERE status NOT IN ('excluded','merged') ORDER BY default_account",
      )
      .all()
      .map(row => String(row.default_account));
  }

  reviews(): Record<string, Review> {
    return Object.fromEntries(
      this.connection
        .prepare('SELECT event_key,details_json FROM EventReviews ORDER BY event_key')
        .all()
        .map(row => [String(row.event_key), JSON.parse(String(row.details_json))]),
    );
  }

  wallets(defaultAccount: string) {
    return this.connection
      .prepare(
        'SELECT address,opening_value_in_microgons,error FROM Wallets WHERE default_account=? ORDER BY address',
      )
      .all(defaultAccount) as Omit<WalletRecord, 'default_account'>[];
  }

  historicalWalletActivity(wallet: string, first: number, last: number) {
    return this.connection
      .prepare(
        "SELECT height,idx FROM Movements WHERE height >= ? AND height <= ? AND (json_extract(body,'$.from')=? OR json_extract(body,'$.to')=?) LIMIT 1",
      )
      .get(first, last, wallet, wallet) as Pick<MovementRow, 'height' | 'idx'> | undefined;
  }

  setAccountStatus(account: string, status: 'imported' | 'needs_review', error?: unknown) {
    let reason: string | null = null;
    if (status === 'needs_review') reason = error instanceof Error ? error.message : String(error);
    this.connection
      .prepare('UPDATE Accounts SET status=?,error=? WHERE default_account=?')
      .run(status, reason, account);
  }

  storeAccount(
    account: string,
    status: 'ready' | 'calculated',
    totals: InvestmentLedger['totals'],
    evidence: Evidence[],
  ) {
    this.connection
      .prepare(
        'UPDATE Accounts SET status=?,net_investment_in_microgons=?,transfer_in_value_in_microgons=?,transfer_out_value_in_microgons=?,evidence_json=?,error=NULL WHERE default_account=?',
      )
      .run(
        status,
        String(totals.incoming - totals.outgoing),
        String(totals.incoming),
        String(totals.outgoing),
        json(evidence),
        account,
      );
  }

  statusSummary() {
    return this.connection
      .prepare('SELECT status,COUNT(*) AS accounts FROM Accounts GROUP BY status')
      .all();
  }

  readyImports() {
    return this.connection
      .prepare(
        `
      SELECT default_account AS account,
        transfer_in_value_in_microgons AS transferInValueInMicrogons,
        transfer_out_value_in_microgons AS transferOutValueInMicrogons
      FROM Accounts WHERE status='ready' AND (transfer_in_value_in_microgons != '0' OR transfer_out_value_in_microgons != '0') ORDER BY default_account
    `,
      )
      .all();
  }

  unfinishedAccounts() {
    return Number(
      this.connection
        .prepare(
          "SELECT COUNT(*) AS count FROM Accounts WHERE status NOT IN ('imported','excluded','merged') AND (status != 'ready' OR transfer_in_value_in_microgons != '0' OR transfer_out_value_in_microgons != '0')",
        )
        .get()!.count,
    );
  }

  clearImportBatches() {
    this.connection.exec('DELETE FROM ImportBatches');
  }

  storeImportBatches(batches: readonly ImportBatch[]) {
    this.connection.exec('BEGIN IMMEDIATE');
    try {
      this.connection.exec('DELETE FROM ImportBatches');
      const insert = this.connection.prepare(
        'INSERT INTO ImportBatches(kind,accounts_json,call_data) VALUES(?,?,?)',
      );
      for (const batch of batches) insert.run(batch.kind, json(batch.accounts), batch.callData);
      this.connection.exec('COMMIT');
    } catch (error) {
      this.connection.exec('ROLLBACK');
      throw error;
    }
  }

  movements(cutoff: number, wallets: ReadonlySet<string>) {
    const accounts = [...wallets];
    const placeholders = accounts.map(() => '?').join(',');
    const hasLocalchainRequests = this.connection
      .prepare(
        `
      SELECT 1 FROM Movements
      WHERE json_extract(body,'$.from') IN (${placeholders}) AND height <= ?
        AND json_extract(body,'$.kind')='transferRequested'
        AND json_extract(body,'$.route')='Localchain'
      LIMIT 1
    `,
      )
      .get(...accounts, cutoff);

    const outcomes = [
      'transferFinalized',
      'transferRefunded',
      'transferRefundFailed',
      'localchainTransferFlagged',
    ];
    if (hasLocalchainRequests) outcomes.push('notebookSubmitted');

    // Keep related product events and wallet movements from each involved transaction phase.
    return this.connection
      .prepare(
        `
      WITH phases AS (
        SELECT height,phase FROM Movements
        WHERE json_extract(body,'$.from') IN (${placeholders}) AND height <= ?
        UNION
        SELECT height,phase FROM Movements
        WHERE json_extract(body,'$.to') IN (${placeholders}) AND height <= ?
      )
      SELECT m.* FROM phases p JOIN Movements m ON m.height=p.height AND m.phase IS p.phase
      UNION
      SELECT * FROM Movements
      WHERE height <= ? AND json_extract(body,'$.kind') IN (${outcomes.map(() => '?').join(',')})
      ORDER BY height,idx
    `,
      )
      .iterate(
        ...accounts,
        cutoff,
        ...accounts,
        cutoff,
        cutoff,
        ...outcomes,
      ) as Iterable<MovementRow>;
  }

  isGatewayTransferPending(id: string, throughBlock: number) {
    return !this.connection
      .prepare(
        `
        SELECT 1 FROM Movements
        WHERE json_extract(body,'$.route')='Gateway' AND json_extract(body,'$.id')=?
          AND height <= ?
          AND json_extract(body,'$.kind') IN ('transferFinalized','transferRefunded')
        LIMIT 1
      `,
      )
      .get(id, throughBlock);
  }

  cachedCalls(hash: string): string[] | undefined {
    const row = this.connection
      .prepare('SELECT extrinsics_json FROM ArchiveCalls WHERE block_hash=?')
      .get(hash);
    return row ? (JSON.parse(String(row.extrinsics_json)) as string[]) : undefined;
  }

  cacheCalls(hash: string, calls: readonly string[]) {
    this.connection
      .prepare('INSERT INTO ArchiveCalls VALUES(?,?)')
      .run(hash, JSON.stringify(calls));
  }

  initialize() {
    const version = Number(this.connection.prepare('PRAGMA user_version').get()!.user_version);
    if (version !== 0 && version !== rulesVersion)
      throw Error('Backfill database format changed. Rebuild it from the source index.');

    this.connection.exec(`
      PRAGMA busy_timeout=5000;
      PRAGMA user_version=${rulesVersion};

      CREATE TABLE IF NOT EXISTS Cursor(height INTEGER PRIMARY KEY, hash TEXT);
      CREATE TABLE IF NOT EXISTS Movements(
        height INTEGER, hash TEXT, idx INTEGER, phase INTEGER, event TEXT, body TEXT,
        PRIMARY KEY(height,idx)
      );
      CREATE INDEX IF NOT EXISTS MovementsBySender ON Movements(json_extract(body,'$.from'),height);
      CREATE INDEX IF NOT EXISTS MovementsByRecipient ON Movements(json_extract(body,'$.to'),height);
      CREATE INDEX IF NOT EXISTS MovementsByPhase ON Movements(height,phase);
      CREATE INDEX IF NOT EXISTS MovementsByKind ON Movements(json_extract(body,'$.kind'),height);
      CREATE INDEX IF NOT EXISTS GatewayTransferOutcomes ON Movements(
        json_extract(body,'$.route'),json_extract(body,'$.id'),height
      ) WHERE json_extract(body,'$.kind') IN ('transferFinalized','transferRefunded');
      CREATE UNIQUE INDEX IF NOT EXISTS LocalchainRequestId ON Movements(json_extract(body,'$.id'))
        WHERE event IN ('localchainTransfer.TransferToLocalchain','chainTransfer.TransferToLocalchain');

      CREATE TABLE IF NOT EXISTS BackfillState (
        id INTEGER PRIMARY KEY CHECK(id=1),
        genesis_hash TEXT NOT NULL,
        observed_block INTEGER,
        observed_hash TEXT,
        genesis_loaded INTEGER NOT NULL DEFAULT 0
      );

      CREATE TABLE IF NOT EXISTS GenesisBalances (
        address TEXT PRIMARY KEY,
        microgons TEXT NOT NULL,
        micronots TEXT NOT NULL
      );

      CREATE TABLE IF NOT EXISTS Wallets (
        address TEXT PRIMARY KEY,
        default_account TEXT NOT NULL,
        opening_value_in_microgons TEXT,
        error TEXT
      );
      CREATE INDEX IF NOT EXISTS WalletsByAccount ON Wallets(default_account);

      CREATE TABLE IF NOT EXISTS MiningWalletInferences (
        wallet TEXT PRIMARY KEY,
        consolidation_account TEXT NOT NULL,
        grouped INTEGER NOT NULL,
        evidence_json TEXT NOT NULL
      );

      CREATE TABLE IF NOT EXISTS AuxiliaryWalletInferences (
        wallet TEXT PRIMARY KEY,
        consolidation_account TEXT NOT NULL,
        grouped INTEGER NOT NULL,
        evidence_json TEXT NOT NULL
      );

      CREATE TABLE IF NOT EXISTS Accounts (
        default_account TEXT PRIMARY KEY,
        status TEXT NOT NULL DEFAULT 'pending',
        net_investment_in_microgons TEXT,
        transfer_in_value_in_microgons TEXT,
        transfer_out_value_in_microgons TEXT,
        evidence_json TEXT,
        error TEXT
      );

      CREATE TABLE IF NOT EXISTS EventReviews (
        event_key TEXT PRIMARY KEY,
        details_json TEXT NOT NULL CHECK(json_valid(details_json))
      );

      CREATE TABLE IF NOT EXISTS ImportBatches (
        id INTEGER PRIMARY KEY,
        kind TEXT NOT NULL,
        accounts_json TEXT NOT NULL,
        call_data TEXT NOT NULL
      );
    `);
  }

  initializeArchiveCalls() {
    this.connection.exec(`CREATE TABLE IF NOT EXISTS ArchiveCalls(
      block_hash TEXT PRIMARY KEY,
      extrinsics_json TEXT NOT NULL
    )`);
  }
  private refreshMergedAccounts() {
    this.connection.exec(`
      UPDATE Accounts SET status='merged', error=NULL
      WHERE NOT EXISTS (
        SELECT 1 FROM Wallets WHERE Wallets.default_account=Accounts.default_account
      );

      UPDATE Accounts SET status='pending'
      WHERE status='merged' AND EXISTS (
        SELECT 1 FROM Wallets WHERE Wallets.default_account=Accounts.default_account
      );
    `);
  }
}

function json(value: unknown) {
  return JSON.stringify(
    value,
    (_, value: unknown) => (typeof value === 'bigint' ? String(value) : value),
    2,
  );
}

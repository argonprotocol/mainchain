import { Metadata, TypeRegistry } from '@polkadot/types';
import type { EventRecord } from '@polkadot/types/interfaces/system';
import type { Vec } from '@polkadot/types-codec';
import { decodeAddress, isAddress } from '@polkadot/util-crypto';
import { u8aToHex } from '@polkadot/util';
import type { ActivityIndex, AccountInvestmentDb } from './db.js';
import type { Movement } from './events.js';
import { isPalletAccount } from './ledger.js';

/** Historical inference only; it does not give the consolidation account runtime authority. */
export type MiningWalletInference = {
  wallet: string;
  consolidationAccount: string;
  grouped: boolean;
  reason: string;
  lastMiningBlock: number;
  lastSweepBlock: number;
  fundedMicrogons: bigint;
  fundedMicronots: bigint;
  returnedMicrogons: bigint;
  returnedMicronots: bigint;
};

/** Group mining-only wallets with their single funding or consolidation account.
 * Mining transactions are internal regardless of residual funds, holds or seat status. */
export function inferMiningWallets(
  index: ActivityIndex,
  database: AccountInvestmentDb,
  lastBlock: number,
): MiningWalletInference[] {
  const kinds = index.activityKinds();
  const maskFor = (names: readonly string[]) =>
    kinds.filter(kind => names.includes(kind.name)).reduce((mask, kind) => mask | kind.bit, 0);
  const miningMask = maskFor(['mining_bid', 'mining_seat']);
  if (!miningMask) throw Error('The Apps index does not identify mining activity');

  const ordinaryMask = maskFor(['transfer', 'mining_bid', 'mining_seat', 'fee', 'account_balance']);
  const loanMask = maskFor(['vault_position', 'bitcoin_lock']);
  const activity = new Map<string, { aliases: Set<string>; mask: number; lastMining: number }>();
  for (const row of index.accountActivity(lastBlock)) {
    if (!isAddress(row.accountId)) continue;
    const bytes = decodeAddress(row.accountId);
    if (bytes.length !== 32) continue;

    const wallet = u8aToHex(bytes);
    const summary = activity.get(wallet) ?? {
      aliases: new Set<string>(),
      mask: 0,
      lastMining: 0,
    };
    summary.aliases.add(row.accountId);
    summary.mask |= row.activityMask;
    if (row.activityMask & miningMask)
      summary.lastMining = Math.max(summary.lastMining, row.lastBlock);
    activity.set(wallet, summary);
  }

  const memberships = database.walletGroups();
  const registered = new Set(database.registrations(lastBlock).flatMap(row => row.wallets));
  const owners = new Map(memberships.map(row => [row.address, row.default_account]));
  const sizes = new Map<string, number>();
  for (const row of memberships)
    sizes.set(row.default_account, (sizes.get(row.default_account) ?? 0) + 1);

  const inferences: MiningWalletInference[] = [];
  const registries = new Map<number, TypeRegistry>();
  for (const row of memberships) {
    if (row.error || isPalletAccount(row.address)) continue;
    if (registered.has(row.address)) continue;
    if (sizes.get(row.default_account) !== 1) continue;
    const use = activity.get(row.address);
    if (!use || !(use.mask & miningMask)) continue;

    const inference: MiningWalletInference = {
      wallet: row.address,
      consolidationAccount: '',
      grouped: false,
      reason: '',
      lastMiningBlock: use.lastMining,
      lastSweepBlock: 0,
      fundedMicrogons: 0n,
      fundedMicronots: 0n,
      returnedMicrogons: 0n,
      returnedMicronots: 0n,
    };
    const peers = new Set<string>();
    let externalRoute = false;
    for (const event of database.walletMovements(row.address, lastBlock)) {
      const movement = JSON.parse(event.body) as Movement;
      if (movement.kind === 'operationalAccountRegistered') continue;
      if (movement.kind !== 'walletTransfer') {
        externalRoute = true;
        continue;
      }
      if (isPalletAccount(movement.from) || isPalletAccount(movement.to)) continue;

      const incoming = movement.to === row.address;
      const counterparty = incoming ? movement.from : movement.to;
      const owner = owners.get(counterparty) ?? counterparty;
      if (owner === row.default_account) continue;
      peers.add(owner);

      const amount = BigInt(movement.amount);
      if (incoming) {
        if (movement.asset === 'Argon') inference.fundedMicrogons += amount;
        else inference.fundedMicronots += amount;
      } else {
        if (movement.asset === 'Argon') inference.returnedMicrogons += amount;
        else inference.returnedMicronots += amount;
        inference.lastSweepBlock = event.height;
      }
    }
    if (peers.size !== 1) continue;
    inference.consolidationAccount = [...peers][0];

    if (externalRoute)
      inference.reason = 'The wallet also used an external transfer route or balance adjustment';
    else if (use.mask & ~(ordinaryMask | loanMask))
      inference.reason = 'The index records additional product activity';
    else if (use.mask & loanMask) {
      // Old mining loans were indexed alongside Bitcoin/vault activity. Resolve their actual
      // purpose from the emitted obligation, not that broad activity label.
      const tagged = index.accountActivityBlocks([...use.aliases], loanMask, lastBlock);
      if (
        index.hasOwnedPositions([...use.aliases]) ||
        !miningLoansOnly(index, tagged, row.address, registries)
      )
        inference.reason = 'The additional activity is not established as mining financing only';
    }
    if (!inference.reason) {
      inference.grouped = true;
      inference.reason = 'Mining transfers to and from the consolidation account are internal';
    }
    inferences.push(inference);
  }

  // Do not guess the owner of a chain or cycle of temporary wallets.
  const grouped = new Set(inferences.filter(row => row.grouped).map(row => row.wallet));
  for (const row of inferences) {
    if (row.grouped && grouped.has(row.consolidationAccount)) {
      row.grouped = false;
      row.reason = 'The consolidation account is itself a temporary-mining candidate';
    }
  }
  return inferences;
}

function miningLoansOnly(
  index: ActivityIndex,
  heights: readonly number[],
  wallet: string,
  registries: Map<number, TypeRegistry>,
) {
  const loans = new Set<string>();
  for (const height of heights) {
    const block = [...index.blocks(height, height)][0];
    let registry = registries.get(block.specVersion);
    if (!registry) {
      registry = new TypeRegistry();
      registry.setMetadata(new Metadata(registry, index.metadata(block.specVersion)));
      registries.set(block.specVersion, registry);
    }
    let accountedFor = false;
    const events = registry.createType<Vec<EventRecord>>('Vec<EventRecord>', block.systemEvents);
    for (const { event } of events) {
      if (event.section !== 'vaults' && event.section !== 'bonds') continue;
      const fields = Object.fromEntries(
        event.meta.fields.map((field, i) => [field.name.unwrapOr('').toString(), event.data[i]]),
      );
      const id = fields.obligation_id ?? fields.bond_id;
      if (!id) continue;
      const key = `${event.section}/${id.toString()}`;
      const beneficiary = fields.beneficiary ?? fields.bonded_account_id;
      if (beneficiary?.toHex() === wallet) {
        const purpose = fields.fund_type ?? fields.bond_type;
        if (!['BondedArgons', 'Mining'].includes(purpose?.toString())) return false;
        loans.add(key);
      }
      if (loans.has(key)) accountedFor = true;
    }
    if (!accountedFor) return false;
  }
  return true;
}

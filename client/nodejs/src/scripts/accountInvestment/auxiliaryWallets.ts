import type { AccountInvestmentDb } from './db.js';
import type { Movement } from './events.js';
import { isPalletAccount } from './ledger.js';
import type { ReplayArchive } from './archive.js';

/** An on-chain service role is evidence for historical grouping, not proof of ownership. */
export type AuxiliaryWallet = {
  wallet: string;
  owner: string;
  role: 'vaultDelegate' | 'miningBidProxy';
  /** Canonical block whose storage established this role, including retired roles. */
  observedAt: string;
};

export type AuxiliaryWalletInference = {
  wallet: string;
  consolidationAccount: string;
  grouped: boolean;
  reason: string;
  relationships: AuxiliaryWallet[];
};

/** Combine service-role evidence with the wallet's complete boundary history. Small balances
 * alone never establish ownership; shared delegates and unrelated payments remain separate. */
export async function inferAuxiliaryWallets(
  database: AccountInvestmentDb,
  archive: ReplayArchive,
  lastBlock: number,
  cutoffHash: string,
): Promise<AuxiliaryWalletInference[]> {
  const memberships = database.walletGroups();
  const owners = new Map(memberships.map(row => [row.address, row.default_account]));
  const registered = new Set(database.registrations(lastBlock).flatMap(row => row.wallets));
  const relationships = await archive.auxiliaryWallets(cutoffHash);
  const byWallet = new Map<string, AuxiliaryWallet[]>();
  for (const relationship of relationships) {
    const matches = byWallet.get(relationship.wallet) ?? [];
    matches.push(relationship);
    byWallet.set(relationship.wallet, matches);
  }

  // A replaced or removed role is absent from the cutoff snapshot. Apps installs and funds
  // these roles in one batch, so inspect unmatched wallets at their actual transfer blocks.
  // Read only the possible owner's records; never download a block body for role discovery.
  for (const row of memberships) {
    const wallet = row.address;
    if (byWallet.has(wallet)) continue;
    if (registered.has(wallet)) continue;
    if (isPalletAccount(wallet)) continue;
    if (row.default_account !== wallet) continue;
    if (memberships.some(member => member.address !== wallet && member.default_account === wallet))
      continue;

    const transfers = database.walletMovements(wallet, lastBlock);
    const peers = new Set<string>();
    let externalRoute = false;
    for (const row of transfers) {
      const movement = JSON.parse(row.body) as Movement;
      if (movement.kind !== 'walletTransfer') {
        externalRoute = true;
        break;
      }
      if (isPalletAccount(movement.from) || isPalletAccount(movement.to)) continue;

      const peer = movement.from === wallet ? movement.to : movement.from;
      if (peer !== wallet) peers.add(owners.get(peer) ?? peer);
    }
    if (externalRoute) continue;
    if (peers.size !== 1) continue;

    const parent = [...peers][0];
    const possibleOwners = memberships
      .filter(member => member.default_account === parent)
      .map(member => member.address);
    const hashes = new Set(transfers.map(row => row.hash));
    for (const hash of hashes) {
      if (hash === cutoffHash) continue;

      const roles = await archive.auxiliaryWallets(hash, possibleOwners);
      const matches = roles.filter(role => role.wallet === wallet);
      if (!matches.length) continue;

      // A positive owner lookup does not establish exclusivity. Check every granter at this
      // snapshot before accepting a retired role, just as we do for the cutoff snapshot.
      const historicalRoles = await archive.auxiliaryWallets(hash);
      byWallet.set(
        wallet,
        historicalRoles.filter(role => role.wallet === wallet),
      );
      break;
    }
  }

  const inferences: AuxiliaryWalletInference[] = [];
  for (const [wallet, matches] of byWallet) {
    if (!owners.has(wallet)) continue;
    if (isPalletAccount(wallet)) continue;
    if (registered.has(wallet)) continue;
    if (owners.get(wallet) !== wallet) continue;
    if (memberships.some(row => row.address !== wallet && row.default_account === wallet)) continue;

    const parents = new Set(matches.map(row => owners.get(row.owner) ?? row.owner));
    if (parents.size === 1 && parents.has(wallet)) continue;

    const inference: AuxiliaryWalletInference = {
      wallet,
      consolidationAccount: [...parents][0],
      grouped: false,
      reason: '',
      relationships: matches,
    };
    if (parents.size !== 1) {
      inference.reason = 'The service wallet is shared by more than one account group';
    } else if (isPalletAccount(inference.consolidationAccount)) {
      inference.reason = 'Pallet custody is not a wallet owner';
    } else if (!owners.has(inference.consolidationAccount)) {
      inference.reason = 'The proposed owner is absent from the historical accounts';
    } else {
      const peers = new Set<string>();
      let externalRoute = false;
      for (const row of database.walletMovements(wallet, lastBlock)) {
        const movement = JSON.parse(row.body) as Movement;
        if (movement.kind !== 'walletTransfer') {
          externalRoute = true;
          continue;
        }
        if (isPalletAccount(movement.from) || isPalletAccount(movement.to)) continue;

        const peer = movement.from === wallet ? movement.to : movement.from;
        if (peer !== wallet) peers.add(owners.get(peer) ?? peer);
      }

      if (externalRoute)
        inference.reason = 'The service wallet also used an external route or balance adjustment';
      else if ([...peers].some(peer => peer !== inference.consolidationAccount))
        inference.reason =
          'The service role and the wallet transfer history do not establish one owner';
      else {
        inference.grouped = true;
        if (peers.size === 0) {
          inference.reason = 'The on-chain service role has no wallet transfers to reconcile';
        } else {
          inference.reason =
            'The on-chain service role and all wallet transfers identify the same group';
        }
      }
    }
    inferences.push(inference);
  }

  const candidates = new Set(inferences.map(row => row.wallet));
  for (const inference of inferences) {
    if (inference.grouped && candidates.has(inference.consolidationAccount)) {
      inference.grouped = false;
      inference.reason = 'The proposed owner is itself an auxiliary-wallet candidate';
    }
  }
  return inferences;
}

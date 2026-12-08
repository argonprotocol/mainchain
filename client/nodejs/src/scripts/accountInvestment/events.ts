import { u8aToHex } from '@polkadot/util';
import { Metadata, TypeRegistry } from '@polkadot/types';
import type { Event, EventRecord } from '@polkadot/types/interfaces/system';
import type { Struct, Vec } from '@polkadot/types-codec';
import type { Codec } from '@polkadot/types-codec/types';
import type { ActivityIndex, AccountInvestmentDb, Cursor, MovementRow } from './db.js';
import { tokenGatewayMovements } from './tokenGateway.js';

// Resolve this pallet against the checkpoint's runtime metadata. Client types can be older.
export const commitmentPallet: string = 'accountCommitments';

export type Asset = 'Argon' | 'Argonot';

/** A gateway or localchain request. Amounts are decimal strings in native micro-units. */
export type TransferRequest =
  | {
      kind: 'transferRequested';
      route: 'Gateway';
      from: string;
      id: string;
      amount: string;
      asset: Asset;
      /** Tokens sent, excluding the minting-authority tip; not investment principal. */
      principal: string;
      /** Additional tokens reserved for the minting authority. */
      tip: string;
    }
  | {
      kind: 'transferRequested';
      route: 'Localchain';
      from: string;
      id: string;
      amount: string;
      asset: 'Argon';
    };

/** Localchain payment result; amount is ARGON microgons. */
export type LocalchainDeposit = {
  kind: 'localchainDepositReceived' | 'localchainDepositFailed';
  to: string;
  notary: string;
  amount: string;
};

/** Retired TokenGateway activity. Amount and fees use native asset micro-units. */
type TokenPayment =
  | { kind: 'tokenGatewayTransferRequested'; from: string; id: string; chain: string; fee?: string }
  | {
      kind: 'tokenGatewayTransferRefunded';
      to: string;
      timeouts: string[];
      chain: string;
      refundedFee?: string;
    }
  | {
      kind: 'tokenGatewayDepositReceived';
      to: string;
      creditEventIndex?: number;
    };
export type TokenGatewayMovement = TokenPayment & { amount: string; asset?: Asset };

/** A Balances or Ownership transfer. Amounts use the named asset's native micro-units. */
export type WalletTransfer = {
  kind: 'walletTransfer';
  asset: Asset;
  from: string;
  to: string;
  amount: string;
};

export type Movement =
  | WalletTransfer
  | TransferRequest
  | LocalchainDeposit
  | TokenGatewayMovement
  | { kind: 'gatewayDepositReceived'; to: string; asset: Asset; amount: string }
  | {
      kind:
        | 'transferFinalized'
        | 'transferRefunded'
        | 'transferRefundFailed'
        | 'localchainTransferFlagged';
      route: TransferRequest['route'];
      id: string;
      from?: string;
    }
  | {
      kind: 'operationalAccountRegistered';
      owner: string;
      defaultAccount: string;
      wallets: string[];
    }
  | { kind: 'balanceSet'; asset: Asset; to: string; free: string }
  | { kind: 'notebookSubmitted'; notary: string; number: string };

/** Decode indexed events once, committing each complete batch together with its cursor. */
export function scanEvents(
  index: ActivityIndex,
  database: AccountInvestmentDb,
  lastBlock = index.latestBlockNumber(),
): Cursor {
  if (!Number.isSafeInteger(lastBlock) || lastBlock < 1 || lastBlock > index.latestBlockNumber())
    throw Error('Requested range outside index');

  database.initialize();
  const cursor = database.cursor();
  if (cursor) {
    if (index.blockHash(cursor.height) !== cursor.hash)
      throw Error('Cached checkpoint differs from index');

    if (lastBlock < cursor.height) throw Error('Use a separate database for an earlier checkpoint');
  }

  let height = cursor?.height ?? 0;
  let hash = cursor?.hash ?? '';
  let previousSpec: number | undefined;
  let registry: TypeRegistry | undefined;
  let hasTokenGateway = false;

  while (height < lastBlock) {
    const previousHeight = height;
    const end = Math.min(height + 1000, lastBlock);
    const movements: MovementRow[] = [];

    for (const row of index.blocks(height + 1, end)) {
      height++;
      if (row.blockNumber !== height) throw Error(`Missing indexed block ${height}`);

      const spec = Number(row.specVersion);
      hash = u8aToHex(row.blockHash);
      if (!registry || previousSpec !== spec) {
        if (spec < 100 || spec > 164) throw Error(`Unreviewed runtime spec ${spec}`);

        const bytes = index.metadata(spec);
        if (!(bytes instanceof Uint8Array)) throw Error(`Missing metadata for runtime ${spec}`);

        registry = new TypeRegistry();
        registry.setMetadata(new Metadata(registry, bytes));
        hasTokenGateway = registry.metadata.pallets.some(p => p.name.eq('TokenGateway'));
        previousSpec = spec;
      }

      const bytes = row.systemEvents;
      if (!(bytes instanceof Uint8Array) || !bytes.length)
        throw Error(`Missing events at block ${height}`);

      const records = registry.createType<Vec<EventRecord>>('Vec<FrameSystemEventRecord>', bytes);
      if (!records.length) throw Error(`Empty system events at block ${height}`);

      if (!Buffer.from(records.toU8a()).equals(bytes))
        throw Error(`Event decoding mismatch at ${height}`);

      const tokens = hasTokenGateway ? tokenGatewayMovements(records) : undefined;
      // Before spec 129, vault fees were paid straight to the operator's wallet. They are
      // product earnings, not a fresh capital deposit or an external withdrawal.
      const vaultFees = spec < 129 ? vaultFeeTransfers(records) : new Set<number>();
      for (const [idx, { event, phase }] of records.entries()) {
        if (vaultFees.has(idx)) continue;

        const movement = tokens?.has(idx) ? tokens.get(idx) : decodeMovement(event);
        if (!movement) continue;

        movements.push({
          height,
          hash,
          idx,
          phase: phase.isApplyExtrinsic ? phase.asApplyExtrinsic.toNumber() : null,
          event: `${event.section}.${event.method}`,
          body: JSON.stringify(movement),
        });
      }
    }

    if (height !== end) throw Error(`Missing end of block range ${end}`);

    database.storeMovements(previousHeight, { height, hash }, movements);
  }

  return { height, hash };
}

export function assetKind(observed: string | undefined, reviewed?: Asset): Asset {
  if (observed && reviewed && observed !== reviewed)
    throw Error('Reviewed asset contradicts Mainchain currency evidence');

  const value = observed ?? reviewed;
  if (value === 'Argon' || value === 'Argonot') return value;

  throw Error('Identify the native asset from Mainchain history');
}

export function decodeMovement(event: Event): Movement | undefined {
  // Field names and role layouts come from the metadata of the block that emitted this event.
  const { section, method, data } = event;
  if (section === 'balances' || section === 'ownership') {
    const asset = section === 'balances' ? 'Argon' : 'Argonot';
    if (method === 'Transfer')
      return {
        kind: 'walletTransfer',
        asset,
        from: data[0].toHex(),
        to: data[1].toHex(),
        amount: data[2].toString(),
      };

    if (method === 'BalanceSet')
      return { kind: 'balanceSet', asset, to: data[0].toHex(), free: data[1].toString() };
    // Issuance, burns and holds change wallet/product state, not invested capital flows.
    return;
  }

  if (
    ![
      'crosschainTransfer',
      'chainTransfer',
      'localchainTransfer',
      'notebook',
      'operationalAccounts',
    ].includes(section)
  )
    return;

  const field: Record<string, Codec> = Object.fromEntries(
    event.meta.fields.map((f, i) => [f.name.unwrapOr('').toString(), data[i]]),
  );

  if (section === 'crosschainTransfer') {
    if (method === 'TransferOutStarted') {
      const principal = field.amount.toString();
      const tip = field.minting_authority_tip.toString();

      return {
        kind: 'transferRequested',
        route: 'Gateway',
        id: field.transfer_id.toHex(),
        from: field.account_id.toHex(),
        asset: assetKind(field.asset.toString()),
        principal,
        tip,
        amount: String(BigInt(principal) + BigInt(tip)),
      };
    }

    if (method === 'TransferOutFinalized' || method === 'TransferOutCanceled')
      return {
        kind: method === 'TransferOutFinalized' ? 'transferFinalized' : 'transferRefunded',
        route: 'Gateway',
        id: field.transfer_id.toHex(),
      };

    if (method === 'TransferToArgonSettled' || method === 'TransferToArgonFromSwapSettled') {
      const transfer = field.transfer as Struct;
      return {
        kind: 'gatewayDepositReceived',
        to: transfer.getT('to').toHex(),
        asset: assetKind(transfer.getT('asset').toString()),
        amount: transfer.getT('amount').toString(),
      };
    }
  }

  if (section === 'chainTransfer' || section === 'localchainTransfer') {
    if (method === 'TransferFromLocalchain' || method === 'TransferFromLocalchainError') {
      let kind: LocalchainDeposit['kind'] = 'localchainDepositReceived';
      if (method === 'TransferFromLocalchainError') kind = 'localchainDepositFailed';

      return {
        kind,
        to: field.account_id.toHex(),
        amount: field.amount.toString(),
        notary: field.notary_id.toString(),
      };
    }

    if (method === 'TransferToLocalchain')
      return {
        kind: 'transferRequested',
        route: 'Localchain',
        id: field.transfer_id.toString(),
        from: field.account_id.toHex(),
        amount: field.amount.toString(),
        asset: 'Argon',
      };

    const outcomes = {
      TransferToLocalchainExpired: 'transferRefunded',
      TransferToLocalchainRefundError: 'transferRefundFailed',
      PossibleInvalidLocalchainTransferAllowed: 'localchainTransferFlagged',
    } as const;

    if (Object.hasOwn(outcomes, method))
      return {
        kind: outcomes[method as keyof typeof outcomes],
        route: 'Localchain',
        id: field.transfer_id.toString(),
        from: field.account_id?.toHex(),
      };
  }

  if (section === 'notebook' && method === 'NotebookSubmitted')
    return {
      kind: 'notebookSubmitted',
      notary: field.notary_id.toString(),
      number: field.notebook_number.toString(),
    };

  if (section === 'operationalAccounts' && method === 'OperationalAccountRegistered') {
    const owner = field.operational_account ?? field.account;
    const funding = field.mining_funding_account?.toHex();
    const retained = [
      owner,
      field.vault_account,
      field.mining_bot_account ?? field.mining_account,
    ].map(w => w.toHex());

    const wallets = new Set(retained);
    if (field.mining_account) wallets.add(field.mining_account.toHex());
    if (funding) wallets.add(funding);

    return {
      kind: 'operationalAccountRegistered',
      owner: owner.toHex(),
      defaultAccount: field.vault_account.toHex(),
      wallets: [...wallets],
    };
  }

  return undefined;
}

/** Identify the old direct fee payment from the vault's own accounting event. */
export function vaultFeeTransfers(records: readonly EventRecord[]): Set<number> {
  // The fee marker moved from Bonds to Vaults and was renamed as the lending model changed.
  const feeEvents = new Set([
    'bonds.BondCreated',
    'bonds.BondModified',
    'vaults.BondCreated',
    'vaults.BondModified',
    'vaults.ObligationCreated',
    'vaults.ObligationModified',
    'vaults.FundsLocked',
  ]);
  const fees = new Set<number>();
  for (const [index, { event, phase }] of records.entries()) {
    if (!feeEvents.has(`${event.section}.${event.method}`)) continue;

    const fields = Object.fromEntries(
      event.meta.fields.map((field, i) => [field.name.unwrapOr('').toString(), event.data[i]]),
    );
    // Older markers omit the fee amount or payer. Their producer transfers the fee before
    // emitting the marker, with optional hold/UTXO events between them.
    const amount = fields.fee_revenue?.toString();
    if (amount === '0') continue;

    const payer = fields.locker ?? fields.beneficiary ?? fields.bonded_account_id;
    for (let prior = index - 1; prior >= 0 && records[prior].phase.eq(phase); prior -= 1) {
      const preceding = records[prior].event;
      // A zero fee must not consume a transfer from an earlier batch child or obligation.
      if (preceding.section === 'utility') break;
      if (feeEvents.has(`${preceding.section}.${preceding.method}`)) break;
      if (preceding.section !== 'balances' || preceding.method !== 'Transfer') continue;
      if (payer && preceding.data[0].toHex() !== payer.toHex()) continue;
      if (amount !== undefined && preceding.data[2].toString() !== amount) continue;

      fees.add(prior);
      break;
    }
  }
  return fees;
}

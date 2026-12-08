import type { SignedBlock } from '@polkadot/types/interfaces/runtime';
import type { ArgonPrimitivesNotebookSignedNotebookHeader } from '@polkadot/types/lookup';
import type { Vec } from '@polkadot/types-codec';
import type { AccountInvestmentDb } from './db.js';
import { assetKind } from './events.js';
import type { Asset, LocalchainDeposit, Movement } from './events.js';
import type { ReplayArchive } from './archive.js';
import { amount, isPalletAccount, type InvestmentLedger } from './ledger.js';
import { TokenGatewayHistory, tokenGatewayAsset, tokenGatewayEscrow } from './tokenGateway.js';

type Extrinsics = SignedBlock['block']['extrinsics'];

export type Review = {
  reason: string;
  treatment?: 'capital' | 'exclude';
  microgons?: string;
  microgonsPerArgonot?: string;
  asset?: Asset;
  commitment?: string;
  refundedTokenGatewayCommitment?: string;
  unrefundedFeeInMicrogons?: string;
};
export type Evidence = {
  block: number;
  key: string;
  event: string;
  movement: Movement;
  review?: Review;
  price?: bigint;
  priceFrame?: number;
  priceSource?: 'completed-frame-average' | 'historical-oracle' | 'reviewed' | 'snapshot-oracle';
  priceBlockHash?: string;
  /** Still pending at the historical cutoff, which stops advancing once live accounting begins. */
  pending?: boolean;
  valueInMicrogons?: bigint;
  refundedCommitment?: string;
};

export async function replayAccount(
  database: AccountInvestmentDb,
  archive: ReplayArchive,
  ledger: InvestmentLedger,
  cutoff: number,
  historyFromBlock = cutoff + 1,
  reviews: Readonly<Record<string, Review>> = {},
) {
  const evidence: Evidence[] = [];
  const tokenGateway = new TokenGatewayHistory(ledger);
  const confirmations = new Map<number, Set<string>>();
  const deposits: LocalchainDeposit[] = [];
  const historicalCutoff = Math.min(cutoff, historyFromBlock - 1);

  let block = '';
  for (const row of database.movements(historicalCutoff, ledger.wallets)) {
    const movement = JSON.parse(row.body) as Movement;
    if (row.hash !== block) {
      if (deposits.length) throw Error(`Missing notebook for deposits at ${block}`);
      block = row.hash;
    }

    const key = `${row.hash}:${row.idx}`;
    const review = reviews[key];
    const entry: Evidence = { block: row.height, key, event: row.event, movement, review };
    const getCall = async () =>
      row.phase === null ? undefined : (await archive.calls(block))[row.phase];
    const valueOf = (asset: Asset, units: string) =>
      transferValue(
        asset,
        units,
        row.height,
        block,
        archive,
        entry,
        'from' in movement && ledger.wallets.has(movement.from ?? ''),
      );

    try {
      switch (movement.kind) {
        case 'operationalAccountRegistered':
          continue;
        case 'transferFinalized':
        case 'transferRefunded':
        case 'transferRefundFailed':
        case 'localchainTransferFlagged':
          if (!ledger.pending.has(`${movement.route}/${movement.id}`)) continue;
          break;

        case 'notebookSubmitted':
          if (!confirmations.has(row.height)) continue;
          break;
        default: {
          const sender = 'from' in movement ? movement.from : undefined;
          const recipient = 'to' in movement ? movement.to : undefined;
          if (!ledger.wallets.has(sender ?? '') && !ledger.wallets.has(recipient ?? '')) continue;
        }
      }

      if (review && !review.reason?.trim())
        throw Error('Reviewed evidence needs a source or reason');

      // Root recoveries from the retired TokenGateway escrow emit only a currency event.
      // The reviewed commitment ties this exception to the original gateway request.
      if (review?.refundedTokenGatewayCommitment) {
        if (movement.kind !== 'walletTransfer')
          throw Error('Expected a currency transfer for the Root recovery');

        const id = review.refundedTokenGatewayCommitment;
        tokenGateway.applyRecoveryPayment(
          id,
          movement,
          await getCall(),
          review.unrefundedFeeInMicrogons,
        );
        entry.refundedCommitment = id;
        evidence.push(entry);
        continue;
      }

      switch (movement.kind) {
        case 'balanceSet':
          if (review?.treatment === 'capital') {
            ledger.credit(movement.to, amount(review.microgons));
          } else if (review?.treatment !== 'exclude') {
            throw Error('Classify the balance adjustment');
          }
          break;

        case 'tokenGatewayTransferRequested': {
          const asset = assetKind(await tokenGatewayAsset(movement, getCall), review?.asset);
          const valuation = await valueOf(asset, movement.amount);
          const debit = tokenGateway.recordRequest(movement, asset, valuation);
          entry.valueInMicrogons = debit.value;
          break;
        }

        case 'tokenGatewayTransferRefunded': {
          entry.refundedCommitment = tokenGateway.applyTimeoutRefund(movement, review?.commitment);
          break;
        }

        case 'tokenGatewayDepositReceived':
        case 'gatewayDepositReceived': {
          const asset = assetKind(movement.asset, review?.asset);
          const value = await valueOf(asset, movement.amount);
          ledger.credit(movement.to, value);
          break;
        }

        case 'walletTransfer': {
          const { from, to, asset } = movement;
          if (ledger.wallets.has(from) && ledger.wallets.has(to)) continue;

          if (review?.treatment === 'exclude') break;

          if (from === tokenGatewayEscrow)
            throw Error('Link the TokenGateway recovery payment to its original commitment');

          // Pallet custody holds bids, collateral and rewards. These movements do not leave
          // the investment program; gateway/localchain exits have their own events.
          if (review?.treatment !== 'capital' && (isPalletAccount(from) || isPalletAccount(to)))
            break;

          const payment = await valueOf(asset, movement.amount);
          ledger.debit(from, payment);
          ledger.credit(to, payment);
          break;
        }

        case 'transferRequested': {
          const units = amount(movement.amount);
          let payment: bigint;
          if (
            movement.asset === 'Argonot' &&
            units > 0n &&
            database.isGatewayTransferPending(movement.id, historicalCutoff)
          ) {
            const quote = await archive.snapshotArgonotPrice();
            payment = (units * quote.price + 999_999n) / 1_000_000n;
            entry.price = quote.price;
            entry.priceSource = 'snapshot-oracle';
            entry.priceBlockHash = quote.hash;
            entry.valueInMicrogons = payment;
          } else {
            payment = await valueOf(movement.asset, movement.amount);
          }
          const id = `${movement.route}/${movement.id}`;
          if (ledger.pending.has(id)) throw Error(`Duplicate pending transfer ${id}`);

          ledger.debit(movement.from, payment);
          ledger.pending.set(id, payment);

          if (movement.route === 'Localchain') {
            const end = await archive.localchainClosingBlock(
              movement.id,
              row.height,
              historicalCutoff,
            );
            if (end !== undefined) {
              if (!confirmations.has(end)) confirmations.set(end, new Set());
              confirmations.get(end)!.add(movement.id);
            }
          }
          break;
        }

        case 'transferFinalized':
        case 'transferRefunded':
        case 'transferRefundFailed':
        case 'localchainTransferFlagged': {
          const id = `${movement.route}/${movement.id}`;
          if (
            movement.kind === 'transferRefundFailed' ||
            movement.kind === 'localchainTransferFlagged'
          )
            break;
          ledger.close(id, movement.kind === 'transferFinalized');
          break;
        }

        case 'localchainDepositReceived':
        case 'localchainDepositFailed':
          if (confirmations.has(row.height)) deposits.push(movement);
          else if (movement.kind === 'localchainDepositReceived') {
            ledger.credit(movement.to, amount(movement.amount));
          }
          break;

        case 'notebookSubmitted': {
          const ids = confirmations.get(row.height);
          const call = (await getCall())?.method;
          if (!call) throw Error('Missing notebook extrinsic');
          applyNotebook(call, movement, ids!, deposits, ledger);
          break;
        }
      }

      evidence.push(entry);
    } catch (error) {
      throw Error(
        `Block ${row.height} ${key} ${row.event}: ${error instanceof Error ? error.message : String(error)}`,
      );
    }
  }

  if (deposits.length) throw Error('Missing final notebook');
  for (const ids of confirmations.values())
    for (const id of ids)
      if (ledger.pending.has(`Localchain/${id}`))
        throw Error(`Missing settlement or refund for Localchain/${id}`);

  for (const entry of evidence) {
    const movement = entry.movement;
    if (movement.kind !== 'transferRequested') continue;
    if (!ledger.pending.has(`${movement.route}/${movement.id}`)) continue;

    if (movement.route === 'Gateway') {
      if (database.isGatewayTransferPending(movement.id, historicalCutoff)) entry.pending = true;
    } else if (
      (await archive.localchainClosingBlock(movement.id, entry.block, historicalCutoff)) ===
      undefined
    ) {
      entry.pending = true;
    }
  }

  return evidence;
}

async function transferValue(
  asset: Asset,
  units: string,
  height: number,
  hash: string,
  archive: ReplayArchive,
  entry: Evidence,
  outgoing: boolean,
): Promise<bigint> {
  const n = amount(units);
  if (asset === 'Argon' || n === 0n) {
    entry.valueInMicrogons = n;
    return n;
  }

  const { frame, price: historicalPrice, source } = await archive.price(height, hash);
  let price = historicalPrice;
  let priceSource: Evidence['priceSource'] = source ?? 'completed-frame-average';
  if (source === 'historical-oracle' && entry.review?.microgonsPerArgonot) {
    price = amount(entry.review.microgonsPerArgonot);
    priceSource = 'reviewed';
  }
  if (!price) {
    if (!entry.review?.microgonsPerArgonot)
      throw Error(
        'Supply a verified historical microgonsPerArgonot quote for this boundary transfer',
      );
    price = amount(entry.review.microgonsPerArgonot);
    priceSource = 'reviewed';
  }

  if (!price) throw Error('Missing historical ARGONOT price');

  const scaled = n * price;
  entry.price = price;
  entry.priceSource = priceSource;
  if (frame !== undefined && priceSource !== 'historical-oracle') entry.priceFrame = frame;
  entry.valueInMicrogons = outgoing ? (scaled + 999_999n) / 1_000_000n : scaled / 1_000_000n;
  return entry.valueInMicrogons;
}

function applyNotebook(
  call: Extrinsics[number]['method'],
  submitted: Extract<Movement, { kind: 'notebookSubmitted' }>,
  ids: Set<string>,
  deposits: LocalchainDeposit[],
  ledger: InvestmentLedger,
) {
  const headers = call.args[0] as Vec<ArgonPrimitivesNotebookSignedNotebookHeader>;
  const notebook = headers.find(
    n =>
      n.header.notaryId.toString() === submitted.notary &&
      n.header.notebookNumber.toString() === submitted.number,
  );
  if (!notebook) throw Error('Missing submitted notebook header');

  for (const transfer of notebook.header.chainTransfers) {
    if (transfer.isToLocalchain) {
      const id = transfer.asToLocalchain.transferId.toString();
      if (ids.delete(id)) ledger.close(`Localchain/${id}`, true);
    } else if (
      transfer.isToMainchain &&
      ledger.wallets.has(transfer.asToMainchain.accountId.toHex())
    ) {
      const deposit = deposits.shift();
      if (
        !deposit ||
        deposit.notary !== submitted.notary ||
        deposit.to !== transfer.asToMainchain.accountId.toHex() ||
        deposit.amount !== transfer.asToMainchain.amount.toString()
      )
        throw Error('Notebook deposit differs from indexed event');
      if (deposit.kind === 'localchainDepositReceived')
        ledger.credit(deposit.to, amount(deposit.amount));
    }
  }
  if (deposits.length) throw Error('Notebook did not account for every deposit');
}

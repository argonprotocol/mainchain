import type { EventRecord } from '@polkadot/types/interfaces/system';
import type { SignedBlock } from '@polkadot/types/interfaces/runtime';
import type { Struct } from '@polkadot/types-codec';
import type { Asset, WalletTransfer, TokenGatewayMovement } from './events.js';
import { amount, type InvestmentLedger } from './ledger.js';

export const tokenGatewayEscrow =
  '0x6d6f646ca09b1c60e86502450000000000000000000000000000000000000000';
const feeAccount = `0x${Buffer.from('modlISMPFEES').toString('hex').padEnd(64, '0')}`;

type Extrinsics = SignedBlock['block']['extrinsics'];

type TokenExport = Extract<TokenGatewayMovement, { kind: 'tokenGatewayTransferRequested' }>;
type TokenRefund = Extract<TokenGatewayMovement, { kind: 'tokenGatewayTransferRefunded' }>;
type DebitedExport = TokenExport & {
  asset: Asset;
  value: bigint;
};

/** Match retired gateway refunds to their original debit and historical valuation. */
export class TokenGatewayHistory {
  private readonly exports = new Map<string, DebitedExport>();

  constructor(private readonly ledger: InvestmentLedger) {}

  recordRequest(movement: TokenExport, asset: Asset, valueInMicrogons: bigint): DebitedExport {
    if (this.exports.has(movement.id)) throw Error(`Duplicate TokenGateway export ${movement.id}`);

    const fee = amount(movement.fee ?? '0');
    const value = valueInMicrogons + fee;
    this.ledger.debit(movement.from, value);
    const debit = { ...movement, asset, value };
    this.exports.set(movement.id, debit);

    return debit;
  }

  applyTimeoutRefund(refund: TokenRefund, reviewedId?: string): string {
    const matches: DebitedExport[] = [];
    for (const id of refund.timeouts) {
      const sent = this.exports.get(id);
      if (!sent || sent.chain !== refund.chain) continue;
      if (sent.from !== refund.to || sent.amount !== refund.amount) continue;
      if (refund.asset && sent.asset !== refund.asset) continue;
      if (reviewedId && sent.id !== reviewedId) continue;
      matches.push(sent);
    }

    if (matches.length !== 1) throw Error('Match this refund to its original ISMP commitment');

    const sent = matches[0];
    this.reverseExport(sent, amount(sent.fee ?? '0') - amount(refund.refundedFee ?? '0'));
    return sent.id;
  }

  applyRecoveryPayment(
    id: string,
    payment: WalletTransfer,
    call: Extrinsics[number] | undefined,
    unrefundedFee?: string,
  ) {
    if (payment.from !== tokenGatewayEscrow)
      throw Error('Expected a recovery payment from TokenGateway escrow');

    if (call?.method.section !== 'sudo' || call.method.method !== 'sudo')
      throw Error('Expected a Root recovery payment from TokenGateway escrow');

    const sent = this.exports.get(id);
    if (
      !sent ||
      sent.from !== payment.to ||
      sent.amount !== payment.amount ||
      sent.asset !== payment.asset
    )
      throw Error('Recovery payment differs from the TokenGateway export');

    const retainedFee = amount(sent.fee ?? '0') > 0n ? amount(unrefundedFee) : 0n;
    this.reverseExport(sent, retainedFee);
  }

  private reverseExport(sent: DebitedExport, retainedFee: bigint) {
    if (retainedFee < 0n || retainedFee > amount(sent.fee ?? '0'))
      throw Error('Refund fee differs from the original TokenGateway fee');

    const reversal = sent.value - retainedFee;
    this.ledger.refund(reversal);
    this.exports.delete(sent.id);
  }
}

export async function tokenGatewayAsset(
  movement: TokenExport,
  getCall: () => Promise<Extrinsics[number] | undefined>,
): Promise<Asset | undefined> {
  if (movement.asset) return movement.asset;
  // Older runtimes omitted the currency from AssetTeleported. A direct teleport names it.
  const call = (await getCall())?.method;
  if (call?.section === 'tokenGateway' && call.method === 'teleport') {
    const params = call.args[0] as Struct;
    if (params.getT('amount').toString() === movement.amount) {
      const id = params.getT('assetId').toString();
      if (id === '0') return 'Argon';
      if (id === '1') return 'Argonot';
    }
  }
  return undefined;
}

// A gateway event and its underlying currency operation describe one movement. Suppress the
// matching currency event and retain its index as evidence of the credited native asset.
export function tokenGatewayMovements(
  records: readonly EventRecord[],
): Map<number, TokenGatewayMovement | null> {
  const result = new Map<number, TokenGatewayMovement | null>();
  for (const [i, { event, phase }] of records.entries()) {
    if (event.section !== 'tokenGateway') continue;

    let movement: TokenGatewayMovement;
    switch (event.method) {
      case 'AssetReceived': {
        const [recipient, units] = event.data;
        movement = {
          kind: 'tokenGatewayDepositReceived',
          to: recipient.toHex(),
          amount: units.toString(),
        };
        break;
      }
      case 'AssetTeleported': {
        const [sender, , units, destination, commitment] = event.data;
        movement = {
          kind: 'tokenGatewayTransferRequested',
          from: sender.toHex(),
          amount: units.toString(),
          chain: destination.toString(),
          id: commitment.toHex(),
        };
        break;
      }
      case 'AssetRefunded': {
        const [recipient, units, destination] = event.data;
        const timeouts = records.filter(
          r =>
            r.phase.eq(phase) &&
            r.event.section === 'ismp' &&
            r.event.method === 'PostRequestTimeoutHandled',
        );
        movement = {
          kind: 'tokenGatewayTransferRefunded',
          to: recipient.toHex(),
          amount: units.toString(),
          chain: destination.toString(),
          timeouts: timeouts.map(r => (r.event.data[0] as Struct).getT('commitment').toHex()),
        };
        break;
      }
      default:
        continue;
    }

    const wallet = movement.kind === 'tokenGatewayTransferRequested' ? movement.from : movement.to;
    const escrowSender =
      movement.kind === 'tokenGatewayTransferRequested' ? wallet : tokenGatewayEscrow;
    const escrowRecipient =
      movement.kind === 'tokenGatewayTransferRequested' ? tokenGatewayEscrow : wallet;

    for (let j = i - 1; j >= 0 && records[j].phase.eq(phase); j--) {
      const e = records[j].event;
      if (e.section === 'system') continue;
      if (
        movement.kind === 'tokenGatewayTransferRequested' &&
        e.section === 'ismp' &&
        e.method === 'Request' &&
        e.data[3].toHex() === movement.id
      )
        continue;

      if (e.section !== 'balances' && e.section !== 'ownership') break;

      if (e.method === 'Transfer') {
        const [from, to, units] = e.data;
        if (
          movement.kind === 'tokenGatewayTransferRequested' &&
          e.section === 'balances' &&
          from.toHex() === wallet &&
          to.toHex() === feeAccount
        ) {
          movement.fee = units.toString();
          result.set(j, null);
          continue;
        }

        if (
          from.toHex() !== escrowSender ||
          to.toHex() !== escrowRecipient ||
          units.toString() !== movement.amount
        )
          break;
      } else if (e.method === 'Burned') {
        const [burner, units] = e.data;
        if (
          movement.kind !== 'tokenGatewayTransferRequested' ||
          burner.toHex() !== wallet ||
          units.toString() !== movement.amount
        )
          break;
      } else if (e.method === 'Endowed' || e.method === 'Minted') {
        const [recipient, units] = e.data;
        if (
          movement.kind === 'tokenGatewayTransferRequested' ||
          recipient.toHex() !== wallet ||
          units.toString() !== movement.amount
        )
          continue;
      } else continue;

      movement.asset = e.section === 'ownership' ? 'Argonot' : 'Argon';
      if (movement.kind === 'tokenGatewayDepositReceived') movement.creditEventIndex = j;
      result.set(j, null);
      break;
    }

    if (movement.kind === 'tokenGatewayDepositReceived') {
      let start = i;
      while (
        start > 0 &&
        records[start - 1].phase.eq(phase) &&
        records[start - 1].event.section !== 'tokenGateway'
      )
        start--;
      for (let j = start; j < i; j++) {
        const e = records[j].event;
        if (e.method !== 'Transfer' || !['balances', 'ownership'].includes(e.section)) continue;
        const [from, to, units] = e.data;
        if (
          from.toHex() !== tokenGatewayEscrow ||
          to.toHex() !== wallet ||
          units.toString() !== movement.amount
        )
          continue;
        movement.asset = e.section === 'ownership' ? 'Argonot' : 'Argon';
        movement.creditEventIndex = j;
        result.set(j, null);
        break;
      }
    }

    if (movement.kind === 'tokenGatewayTransferRefunded') {
      const next = records[i + 1];
      if (
        next?.phase.eq(phase) &&
        next.event.section === 'balances' &&
        next.event.method === 'Transfer'
      ) {
        const [from, to, fee] = next.event.data;
        if (from.toHex() === feeAccount && to.toHex() === wallet) {
          movement.refundedFee = fee.toString();
          result.set(i + 1, null);
        }
      }
    }

    result.set(i, movement);
  }

  return result;
}

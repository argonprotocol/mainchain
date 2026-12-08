import type { AccountInvestmentDb } from './db.js';

export const maxBalance = (1n << 128n) - 1n;

export class InvestmentLedger {
  readonly wallets = new Set<string>();
  readonly totals = { incoming: 0n, outgoing: 0n };
  readonly pending = new Map<string, bigint>();

  constructor(database: AccountInvestmentDb, defaultAccount: string) {
    const wallets = database.wallets(defaultAccount);
    if (!wallets.length) throw Error(`No wallets for account ${defaultAccount}`);

    for (const wallet of wallets) {
      if (wallet.error) throw Error(wallet.error);
      if (wallet.opening_value_in_microgons === null)
        throw Error(
          `Verify the genesis allocation in Wallets.opening_value_in_microgons for ${wallet.address}`,
        );

      const address = account(wallet.address);
      this.wallets.add(address);
      this.credit(address, amount(wallet.opening_value_in_microgons));
    }
  }

  /** Signed net contributions in microgons. A later deposit must first offset any net outflow. */
  get netInvestmentInMicrogons() {
    return this.totals.incoming - this.totals.outgoing;
  }

  credit(to: string, value: bigint) {
    if (this.wallets.has(to)) this.totals.incoming += value;
  }

  debit(from: string, value: bigint) {
    if (this.wallets.has(from)) this.totals.outgoing += value;
  }

  refund(value: bigint) {
    if (this.totals.outgoing < value)
      throw Error('Refund exceeds the account’s historical outflows');
    this.totals.outgoing -= value;
  }

  close(id: string, settled: boolean) {
    const value = this.pending.get(id);
    if (value === undefined) return;
    if (!settled) this.refund(value);
    this.pending.delete(id);
  }
}

export function amount(value?: string): bigint {
  if (typeof value !== 'string' || !/^(0|[1-9]\d*)$/.test(value) || BigInt(value) > maxBalance)
    throw Error('Expected a micro-unit amount as a decimal u128 string');
  return BigInt(value);
}

export function account(value: string) {
  if (!/^0x[0-9a-f]{64}$/.test(value)) throw Error('Expected a lowercase AccountId32 hex value');
  return value;
}

/** FRAME custody accounts use the PalletId account-conversion prefix. */
export function isPalletAccount(value: string) {
  return value.startsWith('0x6d6f646c');
}

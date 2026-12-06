import { HDKey } from '@scure/bip32';
import { Transaction } from '@scure/btc-signer';
import { u8aToHex } from '@argonprotocol/mainchain';
import { expect, test } from 'vitest';
import { CosignScript, type ICosignScriptLock } from '../CosignScript';
import { getBip32Version } from '../KeysHelper';
import { BitcoinNetwork } from '../wasm/bitcoin_bindings.js';

test('vault signing can finalize every input after the owner signs', () => {
  const network = BitcoinNetwork.Regtest;
  const vaultKey = HDKey.fromMasterSeed(new Uint8Array(32).fill(1), getBip32Version(network));
  const ownerKey = HDKey.fromMasterSeed(new Uint8Array(32).fill(2), getBip32Version(network));
  const lock: ICosignScriptLock = {
    createdAtHeight: 100,
    fundedSatoshis: 30_000n,
    securitizedSatoshis: 30_000n,
    vaultClaimHeight: 53_000,
    openClaimHeight: 57_000,
    vaultPubkey: u8aToHex(vaultKey.deriveChild(0).publicKey!),
    vaultClaimPubkey: u8aToHex(vaultKey.deriveChild(1).publicKey!),
    ownerPubkey: u8aToHex(ownerKey.publicKey!),
    vaultXpubSources: {
      parentFingerprint: vaultKey.identifier!.slice(0, 4),
      cosignHdIndex: 0,
    },
    p2wshScriptHashHex: '',
  };
  const script = new CosignScript(lock, network);
  lock.p2wshScriptHashHex = script.calculateScriptPubkey();
  const psbt = script.getCosignPsbt({
    utxos: [
      { utxoRef: { txid: `0x${'11'.repeat(32)}`, vout: 0 }, satoshis: 10_000n },
      { utxoRef: { txid: `0x${'22'.repeat(32)}`, vout: 1 }, satoshis: 20_000n },
    ],
    releaseRequest: {
      toScriptPubkey: lock.p2wshScriptHashHex,
      destinationSatoshis: 29_000n,
      changeSatoshis: 0n,
      bitcoinNetworkFee: 1_000n,
    },
  });

  const partial = script.vaultCosignPsbt(psbt, lock, vaultKey);
  for (let input = 0; input < partial.inputsLength; input++) {
    expect(partial.getInput(input).partialSig).toHaveLength(1);
    expect(partial.getInput(input).finalScriptWitness).toBeUndefined();
  }
  expect(() => script.vaultCosignPsbt(psbt, lock, vaultKey, true)).toThrow('Error finalizing PSBT');

  psbt.sign(ownerKey.privateKey!);
  const finalized = script.vaultCosignPsbt(psbt, lock, vaultKey, true);
  const transaction = Transaction.fromRaw(finalized.extract());
  expect(transaction.inputsLength).toBe(2);
  expect(transaction.getOutput(0).amount).toBe(29_000n);
  for (let input = 0; input < transaction.inputsLength; input++) {
    expect(transaction.getInput(input).finalScriptWitness!.length).toBeGreaterThan(2);
  }
});

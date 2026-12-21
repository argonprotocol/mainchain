import type { Call } from '@polkadot/types/interfaces';
import type { HexString } from '@polkadot/util/types';
import type {
  ArgonPrimitivesAccountSecurityCompositePublic,
  ArgonPrimitivesAccountSecurityCompositePublicKey,
  ArgonPrimitivesAccountSecurityApprovalSigner,
  PalletOperationalAccountsRegistration,
} from '@polkadot/types/lookup';
import { blake2AsU8a } from '@polkadot/util-crypto';
import { stringToHex, u8aToHex } from '@polkadot/util';
import type { ArgonClient } from './index';

/** Full native wallet payload for a detached approval, not the outer submission transaction. */
export function createAccountSecuritySigningPayload(
  api: Pick<ArgonClient, 'registry' | 'runtimeVersion' | 'genesisHash'>,
  signerAddress: string,
  call: Call,
  metadataHash?: HexString,
) {
  const method = api.registry.findMetaCall(call.callIndex);
  let canonical: Call;
  if (
    call.section === 'accountSecurity' &&
    [
      'register',
      'linkAccounts',
      'unlinkAccounts',
      'updatePolicy',
      'execute',
      'cancelPolicyUpdate',
    ].includes(call.method)
  ) {
    canonical = method(...call.args.slice(0, -1), []);
  } else if (call.section === 'operationalAccounts' && call.method === 'register') {
    const registration = call.args[0] as PalletOperationalAccountsRegistration;
    if (!registration.isV2) {
      throw new Error('Expected an operational registration with package consent');
    }
    canonical = method({
      V2: {
        ...registration.asV2.toJSON(),
        consent: { ...registration.asV2.consent.toJSON(), approvals: [] },
      },
    });
  } else {
    throw new Error(
      'Expected an account-security or operational-registration call that accepts detached approvals',
    );
  }
  return api.registry
    .createType('SignerPayload', {
      address: signerAddress,
      method: canonical,
      runtimeVersion: api.runtimeVersion,
      genesisHash: api.genesisHash,
      blockHash: api.genesisHash,
      blockNumber: 0,
      era: '0x00',
      nonce: 0,
      tip: 0,
      mode: metadataHash ? 1 : 0,
      ...(metadataHash ? { metadataHash } : {}),
      signedExtensions: api.registry.signedExtensions,
      version: 4,
    })
    .toPayload();
}

/** Commit the algorithms and ordered public keys of one all-required approval signer. */
export function createCompositeAccountSecuritySigner(
  api: Pick<ArgonClient, 'registry'>,
  keys: readonly ArgonPrimitivesAccountSecurityCompositePublicKey[],
) {
  if (keys.length < 2 || keys.length > 3) {
    throw new Error('A composite signer requires two or three keys');
  }
  if (new Set(keys.map(key => key.toHex())).size !== keys.length) {
    throw new Error('A composite signer requires distinct keys');
  }

  const publicKey = api.registry.createType<ArgonPrimitivesAccountSecurityCompositePublic>(
    'ArgonPrimitivesAccountSecurityCompositePublic',
    { keys },
  );
  const keyCommitments = keys.map(key => {
    if (key.isMlDsa87 && key.asMlDsa87.length !== 2592) {
      throw new Error('ML-DSA-87 requires a 2,592-byte public key');
    }
    if (key.isSlhDsaSha2256s && key.asSlhDsaSha2256s.length !== 64) {
      throw new Error('SLH-DSA-SHA2-256s requires a 64-byte public key');
    }
    const encoded = api.registry.createType(
      '(Bytes, ArgonPrimitivesAccountSecurityCompositePublicKey)',
      [stringToHex('argon:account-security:composite-key:v1'), key],
    );
    return blake2AsU8a(encoded.toU8a());
  });
  const commitment = api.registry.createType('(Bytes, Vec<[u8; 32]>)', [
    stringToHex('argon:account-security:composite:v1'),
    keyCommitments,
  ]);
  const signerId = api.registry.createType('AccountId', blake2AsU8a(commitment.toU8a()));
  const signer = api.registry.createType<ArgonPrimitivesAccountSecurityApprovalSigner>(
    'ArgonPrimitivesAccountSecurityApprovalSigner',
    { id: signerId, kind: 'Composite' },
  );
  return { publicKey, signer, signerId };
}

/** Raw component signing bytes, bound to one composite and action; not a wallet signPayload request. */
export function createCompositeAccountSecuritySigningPayload(
  api: Pick<ArgonClient, 'registry' | 'runtimeVersion' | 'genesisHash'>,
  publicKey: ArgonPrimitivesAccountSecurityCompositePublic,
  call: Call,
  metadataHash?: HexString,
) {
  const { signerId } = createCompositeAccountSecuritySigner(api, publicKey.keys_.toArray());
  const payload = createAccountSecuritySigningPayload(api, signerId.toString(), call, metadataHash);
  const encoded = api.registry
    .createType('ExtrinsicPayload', payload, { version: 4 })
    .toU8a({ method: true });
  const approvalBytes = encoded.length > 256 ? blake2AsU8a(encoded) : encoded;
  return api.registry
    .createType('(Bytes, AccountId, Bytes)', [
      stringToHex('argon:account-security:composite-signature:v1'),
      signerId,
      u8aToHex(approvalBytes),
    ])
    .toU8a();
}

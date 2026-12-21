import { describe, expect, it } from 'vitest';
import { readFileSync } from 'node:fs';
import { Metadata, TypeRegistry } from '@polkadot/types';
import { decorateExtrinsics } from '@polkadot/types/metadata/decorate';
import { blake2AsHex, blake2AsU8a } from '@polkadot/util-crypto';
import {
  createAccountSecuritySigningPayload,
  createCompositeAccountSecuritySigner,
  createCompositeAccountSecuritySigningPayload,
} from '../accountSecurity';
import type {
  ArgonPrimitivesAccountSecurityCompositePublic,
  ArgonPrimitivesAccountSecurityCompositePublicKey,
  PalletOperationalAccountsRegistration,
} from '@polkadot/types/lookup';
import runtimeMetadata from '../../metadata.json';
import runtimeVersion from '../../runtime_version.json';

describe('account-security approval signatures', () => {
  it('matches the Rust composite identity and keeps composite proofs approval-only', () => {
    const registry = new TypeRegistry();
    const metadata = new Metadata(registry, runtimeMetadata.result as `0x${string}`);
    registry.setMetadata(metadata);
    const keys = [
      registry.createType<ArgonPrimitivesAccountSecurityCompositePublicKey>(
        'ArgonPrimitivesAccountSecurityCompositePublicKey',
        { Account: { Ed25519: `0x${'11'.repeat(32)}` } },
      ),
      registry.createType<ArgonPrimitivesAccountSecurityCompositePublicKey>(
        'ArgonPrimitivesAccountSecurityCompositePublicKey',
        { Account: { Sr25519: `0x${'22'.repeat(32)}` } },
      ),
    ];
    const composite = createCompositeAccountSecuritySigner({ registry }, keys);
    expect(composite.signer.kind.isComposite).toBe(true);
    expect(composite.signer.id.toHex()).toBe(composite.signerId.toHex());
    expect(composite.signerId.toHex()).toBe(
      '0xf9398041bcb247d3ab67e229750b9c5e096ac8c7f4c897202113fe2876f998a6',
    );
    expect(
      createCompositeAccountSecuritySigner({ registry }, [...keys].reverse()).signerId.toHex(),
    ).not.toBe(composite.signerId.toHex());

    const proof = {
      Composite: {
        public: composite.publicKey,
        signatures: [
          { Account: { Ed25519: `0x${'33'.repeat(64)}` } },
          { Account: { Sr25519: `0x${'44'.repeat(64)}` } },
        ],
      },
    };
    const signature = registry.createType('ArgonPrimitivesAccountSecurityApprovalSignature', proof);
    expect(signature.toU8a()[0]).toBe(5);
    expect(
      registry
        .createType('ArgonPrimitivesAccountSecurityApprovalSignature', signature.toU8a())
        .toHex(),
    ).toBe(signature.toHex());
    expect(() => registry.createType('ExtrinsicSignature', proof)).toThrow();
    expect(() => createCompositeAccountSecuritySigner({ registry }, [])).toThrow('two or three');
    expect(() => createCompositeAccountSecuritySigner({ registry }, [keys[0]])).toThrow(
      'two or three',
    );
    expect(() => createCompositeAccountSecuritySigner({ registry }, [...keys, ...keys])).toThrow(
      'two or three',
    );
    expect(() => createCompositeAccountSecuritySigner({ registry }, [keys[0], keys[0]])).toThrow(
      'distinct',
    );

    const mlPublic = readFileSync(
      new URL(
        '../../../../primitives/src/account_security/test_vectors/ml_dsa87_public.hex',
        import.meta.url,
      ),
      'utf8',
    ).trim();
    const slhPublic = readFileSync(
      new URL(
        '../../../../primitives/src/account_security/test_vectors/slh_dsa_sha2_256s_public.hex',
        import.meta.url,
      ),
      'utf8',
    ).trim();
    const pqKeys = [
      registry.createType<ArgonPrimitivesAccountSecurityCompositePublicKey>(
        'ArgonPrimitivesAccountSecurityCompositePublicKey',
        { MlDsa87: `0x${mlPublic}` },
      ),
      registry.createType<ArgonPrimitivesAccountSecurityCompositePublicKey>(
        'ArgonPrimitivesAccountSecurityCompositePublicKey',
        { SlhDsaSha2256s: `0x${slhPublic}` },
      ),
    ];
    expect(createCompositeAccountSecuritySigner({ registry }, pqKeys).signerId.toHex()).toBe(
      '0xae437fa8d8ffabbfe576df3ed0f7f963e74bb6dc88a6a6fb0e196130f9156824',
    );
  });

  it('supports P256 approvals without adding P256 transaction accounts', () => {
    const registry = new TypeRegistry();
    const metadata = new Metadata(registry, runtimeMetadata.result as `0x${string}`);
    expect(metadata.version).toBe(15);
    registry.setMetadata(metadata);

    const systemVersion = metadata.asLatest.pallets
      .find(pallet => pallet.name.eq('System'))!
      .constants.find(constant => constant.name.eq('Version'))!;
    const version = registry.createType('RuntimeVersion', systemVersion.value.toU8a(true));
    expect(version.specVersion.toNumber()).toBe(runtimeVersion.specVersion);
    expect(version.transactionVersion.toNumber()).toBe(runtimeVersion.transactionVersion);

    const deviceSignature = new Uint8Array(65).fill(7);
    deviceSignature[64] = 1;
    const signature = registry.createType('ArgonPrimitivesAccountSecurityApprovalSignature', {
      P256: deviceSignature,
    });
    expect(signature.toU8a()).toEqual(new Uint8Array([4, ...deviceSignature]));
    expect(
      registry
        .createType('ArgonPrimitivesAccountSecurityApprovalSignature', signature.toU8a())
        .toHex(),
    ).toBe(signature.toHex());
    expect(() => registry.createType('ExtrinsicSignature', { P256: deviceSignature })).toThrow();

    for (const [tag, variant, length] of [
      [0, 'Ed25519', 64],
      [1, 'Sr25519', 64],
      [2, 'Ecdsa', 65],
      [3, 'Eth', 65],
    ] as const) {
      const bytes = new Uint8Array(length).fill(5);
      expect(
        registry
          .createType('ArgonPrimitivesAccountSecurityApprovalSignature', { [variant]: bytes })
          .toU8a(),
      ).toEqual(new Uint8Array([tag, ...bytes]));
    }
  });

  it('keeps the complete nested call in a device approval for decoding and display', () => {
    const registry = new TypeRegistry();
    const metadata = new Metadata(registry, runtimeMetadata.result as `0x${string}`);
    registry.setMetadata(metadata);
    const tx = decorateExtrinsics(registry, metadata.asLatest, metadata.version);
    const account = `0x${'11'.repeat(32)}`;
    const transfer = tx.balances.transferKeepAlive(`0x${'22'.repeat(32)}`, 123);
    const authorization = {
      group: account,
      nonce: 9,
      expiresAt: 100,
      policyHash: `0x${'33'.repeat(32)}`,
    };
    const operation = tx.accountSecurity.execute(account, transfer, authorization, [
      {
        signer: `0x${'44'.repeat(32)}`,
        signature: { Sr25519: `0x${'55'.repeat(64)}` },
      },
    ]);
    const api = {
      registry,
      // FRAME's GenesisConfig test hash is 69 (0x45) in each byte.
      genesisHash: registry.createType('Hash', `0x${'45'.repeat(32)}`),
      // The signing vector uses fixed versions in both the client and runtime tests.
      runtimeVersion: registry.createType('RuntimeVersion', {
        ...runtimeVersion,
        specVersion: 1,
        transactionVersion: 1,
      }),
    };
    const payload = createAccountSecuritySigningPayload(api, `0x${'44'.repeat(32)}`, operation);
    const decoded = registry.createType('Call', payload.method);

    expect(decoded.section).toBe('accountSecurity');
    expect(decoded.method).toBe('execute');
    expect(decoded.args[1].toU8a()).toEqual(transfer.toU8a());
    expect(decoded.args[3].toJSON()).toEqual([]);
    expect(operation.args[3].toJSON()).toHaveLength(1);

    const encoded = registry
      .createType('ExtrinsicPayload', payload, { version: 4 })
      .toU8a({ method: true });
    const signingBytes = encoded.length > 256 ? blake2AsU8a(encoded) : encoded;
    // Both runtimes verify the same native signing bytes.
    expect(blake2AsHex(signingBytes)).toBe(
      '0x5036dada2b8f6e62aa9e29224d5b7fec4d2d5c4180c5ef99242af5b8e5e65855',
    );

    const composite = registry.createType<ArgonPrimitivesAccountSecurityCompositePublic>(
      'ArgonPrimitivesAccountSecurityCompositePublic',
      {
        keys: [
          { Account: { Ed25519: `0x${'11'.repeat(32)}` } },
          { Account: { Sr25519: `0x${'22'.repeat(32)}` } },
        ],
      },
    );
    const compositeBytes = createCompositeAccountSecuritySigningPayload(api, composite, operation);
    expect(blake2AsHex(compositeBytes)).toBe(
      '0x5fce95e8784431da2206f2e541772ace63f62fdaadac47155fefcf6db434c022',
    );

    const longOperation = tx.accountSecurity.execute(
      account,
      tx.system.remark(`0x${'66'.repeat(600)}`),
      authorization,
      [],
    );
    const longPayload = createAccountSecuritySigningPayload(api, account, longOperation);
    expect(
      registry.createType('ExtrinsicPayload', longPayload, { version: 4 }).toU8a({ method: true })
        .length,
    ).toBeGreaterThan(256);
    expect(
      blake2AsHex(createCompositeAccountSecuritySigningPayload(api, composite, longOperation)),
    ).toBe('0xc8f870083c9fdf7ea93040e2151a6aaeef95edf6c5acf3475b1cc48eddd9bdeb');
  });

  it('encodes registration and policy updates with one signer set and quorum', () => {
    const registry = new TypeRegistry();
    const metadata = new Metadata(registry, runtimeMetadata.result as `0x${string}`);
    registry.setMetadata(metadata);
    const tx = decorateExtrinsics(registry, metadata.asLatest, metadata.version);
    const account = `0x${'11'.repeat(32)}`;

    const signers = [
      { id: `0x${'55'.repeat(32)}`, kind: 'Account' },
      { id: `0x${'66'.repeat(32)}`, kind: 'P256' },
    ];
    const recovery = { id: `0x${'88'.repeat(32)}`, kind: 'Account' };
    const authorization = {
      group: account,
      nonce: 9,
      expiresAt: 100,
      policyHash: `0x${'44'.repeat(32)}`,
    };
    const registration = tx.accountSecurity.register(
      account,
      signers,
      2,
      recovery,
      1_440,
      [],
      authorization,
      [],
    );
    const update = tx.accountSecurity.updatePolicy(
      account,
      signers,
      2,
      recovery,
      1_440,
      authorization,
      [],
    );

    // SCALE vectors for the single-quorum policy, including its replay authorization.
    expect(blake2AsHex(registration.toU8a())).toBe(
      '0xe01629ad6e922ae3c7ff12f0be7918f30a00aa4b3f2e2d63a1a822da2f28861c',
    );
    expect(blake2AsHex(update.toU8a())).toBe(
      '0x08d20ed9d2802c4ecfe896e0bada238a5588a09985d3a81cd5db5929ae1be8b7',
    );
  });

  it.each(['linkAccounts', 'unlinkAccounts'] as const)(
    'binds %s consent to the owner, wallet list and replay authorization',
    method => {
      const registry = new TypeRegistry();
      const metadata = new Metadata(registry, runtimeMetadata.result as `0x${string}`);
      registry.setMetadata(metadata);
      const tx = decorateExtrinsics(registry, metadata.asLatest, metadata.version);
      const account = `0x${'11'.repeat(32)}`;
      const wallet = `0x${'22'.repeat(32)}`;
      const operation = tx.accountSecurity[method](
        account,
        [wallet],
        { group: account, nonce: 9, expiresAt: 100, policyHash: `0x${'44'.repeat(32)}` },
        [
          {
            signer: wallet,
            signature: { Sr25519: `0x${'55'.repeat(64)}` },
            withMetadataHash: false,
          },
        ],
      );
      const api = {
        registry,
        genesisHash: registry.createType('Hash', `0x${'45'.repeat(32)}`),
        runtimeVersion: registry.createType('RuntimeVersion', runtimeVersion),
      };

      const payload = createAccountSecuritySigningPayload(api, wallet, operation);
      const decoded = registry.createType('Call', payload.method);
      expect(decoded.method).toBe(method);
      expect(decoded.args.slice(0, 3).map(arg => arg.toHex())).toEqual(
        operation.args.slice(0, 3).map(arg => arg.toHex()),
      );
      expect(decoded.args[3].toJSON()).toEqual([]);
      expect(operation.args[3].toJSON()).toHaveLength(1);
    },
  );

  it('signs the complete operational package while clearing only its consent proofs', () => {
    const registry = new TypeRegistry();
    const metadata = new Metadata(registry, runtimeMetadata.result as `0x${string}`);
    registry.setMetadata(metadata);
    const tx = decorateExtrinsics(registry, metadata.asLatest, metadata.version);
    const account = `0x${'11'.repeat(32)}`;
    const wallet = `0x${'55'.repeat(32)}`;
    const consent = {
      authorization: {
        group: `0x${'22'.repeat(32)}`,
        nonce: 9,
        expiresAt: 100,
        policyHash: `0x${'33'.repeat(32)}`,
      },
      linkedAccounts: [wallet],
      approvals: [
        { signer: wallet, signature: { Sr25519: `0x${'66'.repeat(64)}` }, withMetadataHash: false },
      ],
    };
    const registration = {
      operationalAccount: account,
      vaultAccount: `0x${'22'.repeat(32)}`,
      miningAccount: `0x${'33'.repeat(32)}`,
      encryptionPubkey: `0x${'44'.repeat(32)}`,
      accessProof: null,
      consent,
    };
    const operation = tx.operationalAccounts.register({ V2: registration });
    const api = {
      registry,
      genesisHash: registry.createType('Hash', `0x${'45'.repeat(32)}`),
      runtimeVersion: registry.createType('RuntimeVersion', {
        ...runtimeVersion,
        specVersion: 1,
        transactionVersion: 1,
      }),
    };

    const payload = createAccountSecuritySigningPayload(api, account, operation);
    expect(payload.method).toBe(
      tx.operationalAccounts
        .register({ V2: { ...registration, consent: { ...consent, approvals: [] } } })
        .toHex(),
    );
    expect(
      (operation.args[0] as PalletOperationalAccountsRegistration).asV2.consent.approvals,
    ).toHaveLength(1);
    const changed = tx.operationalAccounts.register({
      V2: { ...registration, encryptionPubkey: `0x${'77'.repeat(32)}` },
    });
    expect(createAccountSecuritySigningPayload(api, account, changed).method).not.toBe(
      payload.method,
    );
    const encoded = registry
      .createType('ExtrinsicPayload', payload, { version: 4 })
      .toU8a({ method: true });
    const signingBytes = encoded.length > 256 ? blake2AsU8a(encoded) : encoded;
    expect(blake2AsHex(signingBytes)).toBe(
      '0x8bed4786bd9d575dff6d511e34ba34c243f7fc94ea8da32129f1e5aeafe1c293',
    );
  });

  it('binds cancellation to one pending update and clears proofs only from the signed copy', () => {
    const registry = new TypeRegistry();
    const metadata = new Metadata(registry, runtimeMetadata.result as `0x${string}`);
    registry.setMetadata(metadata);
    const tx = decorateExtrinsics(registry, metadata.asLatest, metadata.version);
    const account = `0x${'11'.repeat(32)}`;
    const operation = tx.accountSecurity.cancelPolicyUpdate(
      account,
      7,
      { group: account, nonce: 9, expiresAt: 100, policyHash: `0x${'44'.repeat(32)}` },
      [
        {
          signer: `0x${'55'.repeat(32)}`,
          signature: { Sr25519: `0x${'66'.repeat(64)}` },
          withMetadataHash: false,
        },
      ],
    );
    const api = {
      registry,
      genesisHash: registry.createType('Hash', `0x${'45'.repeat(32)}`),
      runtimeVersion: registry.createType('RuntimeVersion', runtimeVersion),
    };
    const payload = createAccountSecuritySigningPayload(api, account, operation);
    const decoded = registry.createType('Call', payload.method);
    expect(decoded.method).toBe('cancelPolicyUpdate');
    expect(decoded.args[1].toString()).toBe('7');
    expect(decoded.args[2].toU8a()).toEqual(operation.args[2].toU8a());
    expect(decoded.args[3].toJSON()).toEqual([]);
    expect(operation.args[3].toJSON()).toHaveLength(1);
    expect(() =>
      createAccountSecuritySigningPayload(
        api,
        account,
        tx.accountSecurity.completePolicyUpdate(account, 7),
      ),
    ).toThrow('accepts detached approvals');
  });
});

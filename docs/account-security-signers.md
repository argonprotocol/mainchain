# Account security signers

AccountSecurity requires additional signer approval for actions covered by its exit policy. Existing
main-account consent rules still apply. The same signer options work for recovery.

## Supported algorithms

| Algorithm                  | Enrollment                                 | Protection                                                                                                        |
| -------------------------- | ------------------------------------------ | ----------------------------------------------------------------------------------------------------------------- |
| Ed25519, Sr25519           | `Account`, individually or in a composite. | Native wallet signing; classical security.                                                                        |
| secp256k1 (`Ecdsa`, `Eth`) | `Account`, individually or in a composite. | Account signing with different hashes, including Ethereum-derived identities; classical security.                 |
| P-256                      | `P256`, individually or in a composite.    | Device-key isolation when hardware-backed; classical security.                                                    |
| ML-DSA-87                  | `MlDsa87`, composite only.                 | Lattice-based PQ signatures ([FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)).                              |
| SLH-DSA-SHA2-256s          | `SlhDsaSha2256s`, composite only.          | Stateless hash-based PQ signatures derived from SPHINCS+ ([FIPS 205](https://csrc.nist.gov/pubs/fips/205/final)). |

The native schemes and P-256 are vulnerable to sufficiently capable quantum key-recovery attacks.
ML-DSA and SLH-DSA are designed to resist those attacks under their respective lattice and hash
assumptions.

## Choosing keys

A composite has two or three distinct keys, all required. It counts as **one signer** toward the
account's quorum. Common combinations are:

- **P-256 + ML-DSA:** a device approval plus a lattice-based PQ signature.
- **ML-DSA + SLH-DSA:** two PQ signature families, avoiding reliance on lattices alone.
- **P-256 + ML-DSA + SLH-DSA:** a device approval plus both PQ families.

The user chooses the combination; no particular mix is required. A composite remains protected
against forgery while at least one required component's algorithm remains secure and its private key
remains protected. A composite containing only classical keys does not provide PQ protection.
Requiring every key also means losing one key makes that composite unavailable.

Account quorum stays separate: a 2-of-3 policy with three composite signers needs complete approvals
from any two composites, including every component key in each.

## Enrollment and approvals

For P-256 + ML-DSA-87 + SLH-DSA-SHA2-256s, create the component keys from raw public-key hex
strings:

```ts
const keys = [
  { P256: p256PublicHex },
  { MlDsa87: mlDsa87PublicHex },
  { SlhDsaSha2256s: slhDsaPublicHex },
].map(key => api.registry.createType('ArgonPrimitivesAccountSecurityCompositePublicKey', key));

const { publicKey, signer, signerId } = createCompositeAccountSecuritySigner(api, keys);
```

Use `signer` in the existing `register` or `updatePolicy` signer list, or as `recoveryAccount`.
Individual signers use `{ id: accountId, kind: 'Account' }` or
`{ id: deviceKeyHash, kind: 'P256' }`. Signers must be sorted by ID and distinct; account quorum is
unchanged.

An `Account` component carries the native scheme and public key, for example
`{ Account: { Sr25519: publicKeyHex } }`. Individual approvals retain the existing wallet/device
flow and use `createAccountSecuritySigningPayload`; the composite flow below adds the commitment to
all selected keys before each component signs.

Build the security call with an empty approvals array. Each component signs the same bytes:

```ts
const bytes = createCompositeAccountSecuritySigningPayload(api, publicKey, call.method);
```

Collect all component proofs, then include this approval when rebuilding the call:

```ts
const approval = {
  signer: signerId,
  withMetadataHash: false,
  signature: {
    Composite: {
      public: publicKey,
      signatures: [
        { P256: p256SignatureHex },
        { MlDsa87: mlDsa87SignatureHex },
        { SlhDsaSha2256s: slhDsaSignatureHex },
      ],
    },
  },
};
```

Keep proof order identical to key order. P-256 uses the existing 65-byte recoverable format. Both PQ
components use standard **Pure** signatures with empty context. ML-DSA-87 has a 2,592-byte public
key and a 4,627-byte signature; SLH-DSA-SHA2-256s has a 64-byte public key and a 29,792-byte
signature. Changing a key, algorithm or order requires an authorized signer replacement.

The policy stores a typed 32-byte composite commitment derived from the individual key hashes;
public keys and signatures appear in approval transaction data. Hashing keeps policy storage small;
the PQ algorithms supply resistance to signature forgery. A native proof or origin cannot substitute
for an enrolled composite. Existing policies migrate with their previous individual-signature
behavior.

`createAccountSecuritySigningPayload` returns a native wallet payload.
`createCompositeAccountSecuritySigningPayload` returns raw component signing bytes. Hardware wallets
that only accept native transaction payloads need composite support; hardware interoperability still
needs device testing. Verifier support does not imply that a device can generate or store the PQ
keys.

## Protection boundaries

An independent approval key can protect covered exits if the main-account key or mnemonic is stolen.
Hardware can isolate that approval key from host software; PQ algorithms protect against
mathematical signature forgery. Keeping every component key in the same compromised app can still
expose all of them.

The whole policy must require the intended protection. Adding one PQ composite to a 2-of-3 policy
with two classical signers leaves a classical quorum. A classical recovery signer also leaves a
classical recovery path, subject to the existing main-consent, delay and cancellation checks.

Approvals bind the action, chain/runtime, policy, nonce and expiry. Composite proofs also bind the
full ordered key set, preventing component proofs from being reused for another composite. These
protections apply to AccountSecurity-covered actions; they do not change ordinary transaction
signatures, Bitcoin or Ethereum signing, consensus signatures, or TLS.

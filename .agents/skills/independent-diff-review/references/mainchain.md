# Mainchain boundary probes

Select only the rows relevant to changed behavior. Establish the pinned framework and production
configuration before alleging a defect.

| Changed boundary                             | Source trace                                                                                                                                                                                                                                                                                                                                                                                                               |
| -------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Runtime writes and cross-pallet calls        | Enumerate the state writes and side effects in their actual order. Check which entry point owns rollback: dispatchable, hook, migration, inherent, or ordinary trait call. Inspect transaction attributes and the pinned framework implementation; an error return alone does not prove either rollback or partial commit. Follow every supported caller.                                                                  |
| Economic quantities and lifecycle accounting | Name the units and the stock/flow identity being preserved. Reconcile issuance, balances, holds, pending obligations, and backing across the transition, including independently arriving funding/spend/expiry/release facts. Check partial settlement, zero, rounding, and terminal leftovers only where supported. Names such as minted or released do not establish when an obligation becomes spendable or disappears. |
| Migrations and runtime/client compatibility  | Start from the actual previous storage layout and version. Trace transformed rows, aggregate/index repair, hooks, events, and generated client consumers together. Check both configured runtimes and real provider-trait wiring where changed. A version bump or compiling candidate client is not migration or deployed-runtime evidence.                                                                                |
| Hooks, bounded collections, and block work   | Follow the actual insert/remove/iterate path, full-capacity behavior, and caller's response to an error. Distinguish a bound on one collection from a bound on total work per block. Establish reachable cardinality, frequency, weights, and retry/retention behavior; do not propose a persistent aggregate without evidence that the real workload needs it.                                                            |
| Node state, observers, and external chains   | Trace proposal/import/verification and background callers through shared locks and caches. Check identity and finality of the snapshot they combine, durable checkpoint/publication order, and supported fork, duplicate, restart, or missing-data paths. An outer mutex or RPC method name is not proof of serialization or consensus authority.                                                                          |

Use existing test launchers and fixtures for a necessary reproduction. Do not run formatters, broad
service launchers, mutating lint tasks, or the release task as part of source review. A bounded
source-only assignment runs none of these commands.

## Additional changed-contract checks

Use these only when the diff changes the relevant boundary. Record the source contract, supported
counterexample, and actual consumer result in the main skill's ledger.

- SDK payloads and metadata: encode a representative real producer output with the connected or
  delivered registry and inspect the receiving value. Check runtime source, embedded metadata,
  generated client surface, and signing/decoding consumer together. An unchanged pre-encoding buffer
  or a compiling native runtime does not prove this boundary.
- Runtime and network units: derive frame/tick/block conversions from the owning runtime
  configuration, including supported accelerated networks. Use those producer constants in fixtures;
  do not calculate the fixture from the consumer's disputed conversion.
- Auctions and allocation: distinguish willingness to pay, actual price, inclusion capacity, and
  available funding. Trace multiple offers sharing one funding wallet through refunds and charges;
  validate the domain outcome with an independent small allocation example.
- Features and build commands: read cfg attributes on changed APIs and their callers, Cargo default
  features, and the actual CI/local test launcher. Exercise the affected default/enabled pairing or
  report the exact unverified configuration; an all-features build cannot establish a
  default-feature test build.
- Wrapped dispatch: inspect the pinned wrapper's child versus outer result and rollback semantics
  before using success to charge, refund, publish, or continue. Distinguish a source mismatch from
  actionable impact and honor explicit accepted policy.

## Run a codec check in an isolated review

Resolve installed dependencies from the owning `client/nodejs/package.json`, using that directory or
Node's `createRequire`; repository-root resolution can fail even when the workspace dependency is
installed. Compare its actual package version with the frozen lockfile before using it. Reuse the
frozen source's tracked `client/nodejs/metadata.json` RPC `result` to initialize `TypeRegistry` and
`Metadata` from `@polkadot/types`; a generated `client/metadata.scale` may be absent from an
archive. Never substitute today's metadata for the reviewed runtime.

Pass a real producer value into `registry.createType` using the metadata type, then inspect or
round-trip the encoded/decoded field the runtime consumes. Preserve the producer's actual JavaScript
representation; normalizing it in the probe can hide the defect. This is a small read-only Node
probe, not a reason to build the whole monorepo. If compatible dependencies are unavailable, return
that precise gap for coordinator resolution rather than treating an earlier hash/object check as
encoding evidence.

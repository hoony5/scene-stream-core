Historical verification of standalone revision `e1e830e` before consolidation.

# Source release 0.1.0

First-party source is distributed under the MIT License. This release includes
source and installation instructions.

## Verification (Windows, Rust/Cargo 1.94.1)

| Scope | Observed result |
| --- | --- |
| Clean source engine, locked default features | 111 Rust tests passed |
| Engine with all features, locked | 112 passed, 1 ignored (requires dedicated empty PostgreSQL server) |
| Vision/mobile Rust bridge | Both locked cargo check passed on Windows |
| Standalone generation kernel | Clippy/build passed; 2 actual interpreter holdout outputs and 2 invalid inputs passed |
| Optional managed integration | 4 typed blueprint executions accepted, 2 real native queue requests accepted, 0 model requests; wrong oracle held; unknown op and blueprint drift rejected |
| Existing checklist + ontology integration | 15 completed, 1 intentional hold, 24 artifact comparisons matched |
| Cargo advisory scans | Scene all features, native bridge manifests and standalone kernel passed after dependency updates |
| Cargo license policy | First-party packages declare MIT; the dependency license allowlist is in `deny.toml` |

Patched upstream dependency floors:

- `rusqlite 0.41.0` / `libsqlite3-sys 0.39.1`, RUSTSEC-2026-0459.
- Standalone `serde_json 1.0.157`, RUSTSEC-2026-0649.

The dependency inventory is based on Cargo metadata for the four manifests
including optional features and all target packages. External SDKs and
separately installed tools/models are not distributed. The managed Host and
ontology remain optional independent installations. Do not confuse the
standalone kernel with a fully managed run.

## Remaining gates

- Review notices for any future binary distributions, and third-party
  optional runtime/SDK terms for any components that will be bundled.
- Native macOS/Linux/mobile hardware, actual screen capture throughput,
  microphone, model inference, long-running durability and live PostgreSQL
  were not revalidated in this source-preparation scope.
- No general framework synthesis or live edit of an arbitrary workspace is
  certified. New domains need reviewed adapters. No deployment is allowed
  by the local generation contract.

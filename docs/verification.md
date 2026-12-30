# Verification

Measured 2026-12-30. Code revision: b1547ad1d423cac3c07e3725424133dfbc10b430. Later changes to this document or README do not alter the tested Rust code.

| Environment | Rust | SQLite workspace | PG-enabled workspace | Live database | Setup |
| --- | --- | --- | --- | --- | --- |
| Windows x86_64 | 1.94.1 | 114 pass, 0 fail | 114 pass, 0 fail, 1 ignored | PostgreSQL 19.0 baseline pass | SQLite and PG baseline demos pass |
| macOS ARM64 (Darwin 25.2.0) | 1.100.1 | 119 pass, 0 fail | 119 pass, 0 fail, 1 ignored | PostgreSQL 17.12 live contract pass | SQLite and PG demos pass |
| Debian x86_64 on WSL2 | 1.99.1 | 118 pass, 0 fail | 118 pass, 0 fail, 1 ignored | PostgreSQL 19.0 live contract pass in Linux container (Rust 1.100.0) | SQLite demo and PostgreSQL installation pass |

The separate PostgreSQL test covers transactional recording and query behavior against an actual local database. Linux is a real Linux runtime hosted by WSL2, not an independent physical Linux machine. Native desktop capture and voice adapters are not part of this source release. The Windows live database and installer results were measured on the initial core baseline; the final source revision was regression-tested again after an equivalent optional-value parsing cleanup for strict Clippy.

Run from repository root:

    cargo fetch --locked
    cargo fmt --check
    cargo test --release --locked --offline --workspace
    cargo test --release --locked --offline --workspace --features postgres-store
    cargo clippy --release --locked --offline --workspace --all-targets --features postgres-store -- -D warnings

For a disposable local PostgreSQL database, use the private environment configuration in [storage.md](storage.md), then run:

    cargo test --release --locked --offline --features postgres-store postgres_live_contract -- --ignored

The SQLite and PostgreSQL installer smoke checks use two batches, three committed events, closed session, one child, and final child x-coordinate 30. The PostgreSQL installer was separately built on Linux; the Linux live DB test ran in an isolated container. No system database was modified.

The 107 locked dependency packages have 214 notice files; their SHA-256 values were verified from actual Git clones on macOS and the final Git archive on Linux. Notices are not a guarantee of rights to redistribute compiled dependencies or Apple SDK-derived material. Source-only release; no private screen/audio data or dependency binaries.

The paired metadata benchmark is separate, documented in the README and transport-benchmark.json. Its reductions are metadata input bytes, not model-token savings or API costs.

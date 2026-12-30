# Contributing

Scene Stream is a development-stage open-source project under Apache-2.0. Contributions are subject to the project license and maintainer review.

## Local checks

1. Read [AGENTS.md](AGENTS.md) and the applicable stable FS contract in [formal/SPEC.md](formal/SPEC.md).
2. Reproduce the defect or define an independent observable acceptance check.
3. Keep the Rust scene state owner and explicit capability boundaries intact.
4. Run `cargo fmt --check`, workspace tests, and strict Clippy. Verify both storage modes if a recording contract changes. For a live PostgreSQL test, use a disposable local database.
5. Document the environment, exact inputs, failures, omissions and reproducible commands. Do not include private captured content or credentials.

Keep native adapters opt-in. Do not claim real-device execution from a synthetic fixture or a formal proof from an executable finite check. No automatic model provisioning or implicit permission escalation. For security-sensitive issues, coordinate disclosure privately with the maintainer; a public reporting channel has not yet been established.

# Source distribution and dependency licenses

See the [imported MIT notice](standalone-MIT.txt) and [source provenance](standalone-provenance.md). Dependencies retain their own terms.

- The dependency inventory records declared license expressions, not a
  legal opinion or an assertion that every packaged third-party notice
  is satisfied. For dual-licensed crates a permissive permitted option
  can be selected; composite AND expressions require both terms.
- Reproduce the inventory using `python tools/dependency_inventory.py`.
  Use `cargo deny --all-features check advisories` and
  `cargo deny --all-features check licenses` for the root manifest.
  Repeat with `--manifest-path` for the vision, mobile and standalone
  manifests.
- No binaries, model weights, credentials, local DBs or private repository
  history are included. Optional platform SDKs, tools, ASR/TTS models and
  external managed Host installations are not redistributed.
- Before binary release review the exact distributed dependency versions,
  embedded components (including bundled SQLite), license/notice files,
  platform SDK terms, runtime tool licenses and security advisories.
- The managed execution adapter requires a separately authorized actual
  Host executable. Its private vendor code and configuration are not
  part of this candidate. No claim that the standalone kernel is that Host.

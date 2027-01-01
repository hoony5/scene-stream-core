# Scene Stream Core

[한국어](README.md) · English

**A free, open-source alternative core for Skydive-style real-time computer perception.**

Scene Stream is an independent Apache-2.0, local-first Rust engine. It incrementally processes changed pixel tiles and structured scene state so AI agents can query relevant context instead of repeatedly sending full state. The core and default SQLite demo require no subscription, account or API key; external models and APIs may cost money.

Not affiliated with OpenAI. [Skydive](https://openai.com/index/meet-skydive/) is a product reference, not a head-to-head benchmark or claim of feature parity. This release is a perception/state core, not a complete live desktop capture and control product.

## Measured pixel processing

Windows AMD64 release build, 1440×900 BGRX (5,184,000 bytes), 345 tiles of 64×64 pixels (partial edge tiles). Each of five conditions had 20 warm-up frames and 600 measured frames. One pixel per selected tile was toggled. All 3,000 measured synthetic frames ran the production Rust `Canvas::observe` path and passed independent expected dirty-count, revision and retained-pixel checks.

| Changed tiles / 345 | p50 (ms) | p95 (ms) | p99 (ms) | Verified |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 0.149 | 0.352 | 0.654 | 600/600 |
| 1 | 0.154 | 0.185 | 0.333 | 600/600 |
| 3 | 0.155 | 0.282 | 0.531 | 600/600 |
| 34 | 0.163 | 0.345 | 0.716 | 600/600 |
| 345 | 0.220 | 0.297 | 0.530 | 600/600 |

Timing measures pixel comparison and scene updates only, excluding fixture generation and verification. No live desktop capture, model inference, database, GPU pipeline, network or sustained capture FPS was measured.

[Raw per-frame samples](docs/canvas-benchmark.json) · [Reproduce](examples/benchmark_canvas.rs)

```sh
cargo run --release --locked --features vision-native --example benchmark_canvas
```

## Measured transfer efficiency and cost evaluation

1,000 nodes, 60 updates after initialization, four paired runs per change density on the same Windows release binary. Both modes matched independent SQLite final-projection and event-conservation checks in all 24 runs. Timing includes process start, input parsing, recording, commit and clean close.

| Changed per update | Full input | Patch input | Input reduction | Full / patch median wall time |
| --- | ---: | ---: | ---: | ---: |
| 1% (10 nodes) | 1,226,855 B | 32,556 B | 97.346% | 169.775 / 159.287 ms |
| 10% (100 nodes) | 1,260,095 B | 144,593 B | 88.525% | 314.403 / 307.764 ms |
| 100% (1,000 nodes) | 1,264,595 B | 1,264,715 B | -0.009% | 1,759.218 / 1,843.985 ms |

These are exact ASCII metadata input bytes and local wall time, **not** measured image tokens, model accuracy, remote API costs or capture FPS. Dense updates provide no payload benefit and can be slower. [Raw paired results](docs/transport-benchmark.json) are available; reproduce using `python scripts/benchmark_transport.py PATH_TO_ENGINE --output NEW_RESULTS.json`.


| Change density | Full request body | Patch request body | Reduction |
| ---: | ---: | ---: | ---: |
| 1% | 8,231 B | 3,776 B | 54.13% |
| 10% | 8,235 B | 4,194 B | 49.07% |
| 100% | 8,251 B | 8,255 B | -0.05% |

The OpenAI preflight verified 12 task pairs (24 actual Rust recorder runs) against independent projections and event conservation. Each row totals four serialized JSON request bodies. Live API access was blocked: 0/12 completed pairs; model tokens, success rate and monetary savings are **not measured**. Dense changes can negate the advantage. [Evaluation method and limits](docs/openai-eval.ko.md) · [Raw preflight](docs/openai-eval-preflight.json).

## Optional speech recognition

Speech is an opt-in input adapter, not the core dependency. [Korean installation and benchmarks](docs/stt-migration.ko.md) · [English STT benchmark](docs/stt-english.ko.md) (16 clean synthetic en-US samples; 0/94 word errors, not general human-speech accuracy). Separate [GPL TinyASR companion](https://github.com/hoony5/scene-stream-tinyasr); model weights are not included.

![Actual recording and query results on SQLite and PostgreSQL](docs/demo-results.svg)

*Recorded output from a synthetic two-batch scene on Windows; the PostgreSQL backend ran on an isolated local PostgreSQL 19.0 instance. This is a data-derived result graphic, not a desktop screenshot or a live-capture throughput benchmark.*

## Scope

This source distribution contains the Rust core, protocol fixtures, DB setup and paired transport benchmark. The optional project-owned Windows audio worker and pinned STT installers are included; the imported standalone adapter source is described in the [distribution scope](docs/scope.md). Private integration state, third-party binaries and weights, and internal Git objects remain outside this distribution.

## Why Scene Stream?

- **Incremental state:** one Rust scene owner, bounded revision ring, explicit resynchronization on gaps.
- **Local-first:** offline metadata recording and fixed, parameterized queries; SQLite bundled by default.
- **Storage choice:** optional local PostgreSQL recording using the same projection and query contract.
- **Explicit boundaries:** screen/audio/model adapters are opt-in. Observation is not execution authority.

```mermaid
flowchart LR
  A[Scoped observation] --> B[Rust scene and delta ring]
  B --> C[Fixed query and runtime API]
  B --> D[Durable recording]
  D --> E[(SQLite default)]
  D --> F[(PostgreSQL optional)]
  C --> G[Authorized assistant integration]
```

## Standalone development

The [standalone guide](docs/standalone.md) covers a clean installation, natural-language
source generation and selected-window Windows reads using the engine and DSL in this repository.

## Quick start

Prerequisites: Rust/Cargo supporting edition 2024, a native C toolchain (MSVC on Windows), and Python 3.10+. Use the Python 3 command available on your platform (usually python3 on macOS/Linux and python on Windows). No GPU, account, microphone, database service or API key is required for the SQLite demo. Run from the repository root. On a fresh machine, explicitly fetch locked dependencies first (`cargo fetch --locked`); the default setup builds offline. Optional STT artifacts are downloaded only when explicitly selected with `--stt-download`; setup never installs system software.

### 1. Choose a storage backend

| | SQLite (default) | PostgreSQL (opt-in) |
| --- | --- | --- |
| Service | None; bundled SQLite | Existing local PostgreSQL instance |
| Build | Default | `postgres-store` feature |
| Recording location | Explicit SQLite path | `pg:env`, dedicated local DB |
| Assistant lexicon/profile/queue | SQLite | Still SQLite |

```sh
python scripts/setup.py --backend sqlite --demo
```

This builds the locked Rust executable, installs a repo-local copy in `target/setup/sqlite/`, runs an isolated synthetic fixture and checks the recorded projection. It does not change PATH or start a service. Use `--target-dir PATH` to place all build and installation outputs on another volume.

```sh
python scripts/setup.py --backend postgres
```

For a PostgreSQL smoke test, provision a dedicated empty local database with a role permitted to create its own `scene_stream` schema. Supply `SCENE_PG_DSN` privately in the current process environment, never in source control, then explicitly request a write demo:

```sh
python scripts/setup.py --backend postgres --demo
```

See [database setup and connection examples](docs/storage.md), including an optional local Docker Compose PostgreSQL instance. The engine refuses non-loopback PostgreSQL endpoints; no migration, replication or remote TLS support is implied.

### 2. Record and query

The native executable is `target/setup/sqlite/scene-stream` (`.exe` on Windows). The text protocol below represents one synthetic root and one child, followed by a partial update of the child. It does not open or capture the desktop.

```powershell
$engine = '.\target\setup\sqlite\scene-stream.exe'
@('1 1,0,1,0,0,0,100,80 2,1,2,0,10,10,20,20', 'P 1 2,1,2,0,30,10,20,20') | & $engine record target/demo.sqlite
& $engine query target/demo.sqlite sessions 10
# On a new demo database the first session is 1; use the returned ID otherwise.
& $engine query target/demo.sqlite node 1 0000000000000002
```

On macOS/Linux use `printf '%s\n' '1 1,0,1,0,0,0,100,80 2,1,2,0,10,10,20,20' 'P 1 2,1,2,0,30,10,20,20' | target/setup/sqlite/scene-stream record target/demo.sqlite`. For PostgreSQL, use the PostgreSQL binary and replace the database argument with `pg:env`.

## Verified platforms

| Runtime | SQLite regression | PostgreSQL regression | Live PostgreSQL |
| --- | ---: | ---: | --- |
| Windows x86_64 (Rust 1.94.1) | 114 passed | 114 passed | Pass (19.0, initial core baseline) |
| macOS ARM64 (Rust 1.100.1) | 119 passed | 119 passed | Pass (17.12) |
| Linux x86_64 (Debian/WSL2, Rust 1.99.1) | 118 passed | 118 passed | Pass (19.0, isolated Linux container, Rust 1.100.0) |

Zero failures in these runs. The PostgreSQL live test is excluded from the regular feature test count and run separately with an isolated database. Platform-specific test selection explains differing totals. See [verification scope and reproduction](docs/verification.md).

## Release scope and limitations

| Capability | Boundary |
| --- | --- |
| Scene state, deltas and query engine | Rust implementation, executable contract tests |
| SQLite / PostgreSQL recording | Same synthetic record/query smoke verified locally; separate performance limits |
| Native screen & voice adapters | Pinned optional Whisper (3 OS) and Qwen Windows worker installers; other native adapters are excluded |
| Model/tool integration | Optional, explicitly authorized, advisory model decisions |
| General desktop assistant | Development-stage; no claim of every-device readiness or sustained 120 FPS |

## Development

```sh
cargo fmt --check
cargo test --locked --workspace
cargo test --locked --workspace --features postgres-store
cargo clippy --locked --workspace --all-targets --features postgres-store -- -D warnings
```

The live PostgreSQL contract test is deliberately ignored by default; run it only against a disposable authorized local database. See [storage](docs/storage.md). Normative contracts are in [formal/SPEC.md](formal/SPEC.md); project rules are in [AGENTS.md](AGENTS.md).

Read [contribution guidelines](CONTRIBUTING.md) before extending an adapter or changing a scene/storage contract.

## Security and distribution

Core source is licensed under [Apache-2.0](LICENSE), and imported components retain their [MIT notice](docs/standalone-MIT.txt). Dependencies retain their licenses. See [third-party notices](third-party/README.md). The source distribution includes native adapter source and excludes dependency binaries, SDKs, and model weights. Never publish private capture data, audio, credentials, personal logs, internal configuration or Git history without review. See [distribution scope](docs/scope.md).

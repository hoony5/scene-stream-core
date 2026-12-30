# Scene Stream

**컴퓨터 인지형 AI 어시스턴트를 위한 로컬 우선 Rust 씬·이벤트 엔진.** 화면 변화와 현재 상태를 증분 관리하고, SQLite 또는 PostgreSQL에 기록합니다.

- [한국어 STT 이관·설치 가이드 및 실제 성능 검증 기록](docs/stt-migration.ko.md) — TinyASR, Whisper, Qwen3-ASR의 한국어 문자 오류율·과업 성공률·지연·메모리와 현재 공개 설치 범위.
- 기본 코어 설치: `python scripts/setup.py --backend sqlite --demo` (Rust 의존성 선확보 필요). PostgreSQL은 선택 설치입니다.
- STT 네이티브 어댑터/모델은 별도 이관 대상이며 공개 기본 패키지에 포함되어 있지 않습니다.

---


**A local-first scene and event engine for computer-aware assistants.**

Observe changes, maintain a bounded current scene, and query durable metadata without sending every frame to a remote model.

![Actual recording and query results on SQLite and PostgreSQL](docs/demo-results.svg)

*Recorded output from a synthetic two-batch scene on Windows; the PostgreSQL backend ran on an isolated local PostgreSQL 19.0 instance. This is a data-derived result graphic, not a desktop screenshot or a live-capture throughput benchmark.*

## Scope

This source distribution contains the Rust core, protocol fixtures, DB setup and paired transport benchmark. Native adapter implementations, private integration bridges, Tk prototype and historical Git objects are intentionally outside this distribution.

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

## Quick start

Prerequisites: Rust/Cargo supporting edition 2024, a native C toolchain (MSVC on Windows), and Python 3.10+. Use the Python 3 command available on your platform (usually python3 on macOS/Linux and python on Windows). No GPU, account, microphone, database service or API key is required for the SQLite demo. Run from the repository root. On a fresh machine, explicitly fetch locked dependencies first (`cargo fetch --locked`); the setup script builds offline and never installs system software or downloads models.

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

## Project status

### Paired metadata benchmark

1,000 nodes, 60 updates after initialization, four paired runs per change density on the same Windows release binary. Both modes matched independent SQLite final-projection and event-conservation checks in all 24 runs. Timing includes process start, input parsing, recording, commit and clean close.

| Changed per update | Full input | Patch input | Input reduction | Full / patch median wall time |
| --- | ---: | ---: | ---: | ---: |
| 1% (10 nodes) | 1,226,855 B | 32,556 B | 97.346% | 169.775 / 159.287 ms |
| 10% (100 nodes) | 1,260,095 B | 144,593 B | 88.525% | 314.403 / 307.764 ms |
| 100% (1,000 nodes) | 1,264,595 B | 1,264,715 B | -0.009% | 1,759.218 / 1,843.985 ms |

These are exact ASCII metadata input bytes and local wall time, **not** measured image tokens, model accuracy, remote API costs or capture FPS. Dense updates provide no payload benefit and can be slower. [Raw paired results](docs/transport-benchmark.json) are available; reproduce using `python scripts/benchmark_transport.py PATH_TO_ENGINE --output NEW_RESULTS.json`.

| Capability | Boundary |
| --- | --- |
| Scene state, deltas and query engine | Rust implementation, executable contract tests |
| SQLite / PostgreSQL recording | Same synthetic record/query smoke verified locally; separate performance limits |
| Native screen & voice adapters | Not included in this distribution; optional interfaces only |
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

Project-owned source is licensed under [Apache-2.0](LICENSE). Dependencies retain their original licenses; see [third-party notices](third-party/README.md). This is a source-only distribution: no dependency binaries, native adapters, SDKs or model weights are redistributed. Never publish private capture data, audio, credentials, personal logs, internal configuration or Git history without review. See [distribution scope](docs/scope.md).

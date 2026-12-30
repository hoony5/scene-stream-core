# Scene Stream

**컴퓨터 인지형 AI 어시스턴트를 위한 로컬 우선 Rust 씬·이벤트 엔진.** 화면 변화와 현재 상태를 증분 관리하고, SQLite 또는 PostgreSQL에 기록합니다.

- [한국어 STT 이관·설치 가이드 및 실제 성능 검증 기록](docs/stt-migration.ko.md) — TinyASR, Whisper, Qwen3-ASR의 한국어 문자 오류율·과업 성공률·지연·메모리와 현재 공개 설치 범위.
- [영어 STT 실측 / English speech benchmark](docs/stt-english.ko.md) — Windows Whisper Base: 16 clean synthetic en-US inputs, WER 0/94, CER 0/466, Rust ingress/session close 16/16; 단일 합성 음색, 일반 정확도 보장 아님.
- [OpenAI 동일 과업 A/B 평가](docs/openai-eval.ko.md) — 실제 Rust recorder 12쌍 사전 검증, 희소 변경 시 요청 본문 54.13% 감소(바이트, 모델 토큰·비용·성공률 미측정).
- 기본 코어 설치: `python scripts/setup.py --backend sqlite --demo` (Rust 의존성 선확보 필요). PostgreSQL은 선택 설치입니다.
- STT는 기본 비활성화. Whisper(Mac/Linux/Windows)와 Qwen(Windows x64)을 선택 설치할 수 있으며 모델·외부 바이너리는 저장소에 포함하지 않습니다.

## 한국어 음성 인식(STT) 실측 및 권장 구성

### 선택 설치 · Whisper (기본 STT: 없음)

Rust/Cargo, Python 3.10+, C/C++ 컴파일러, CMake 및 해당 빌드 도구(Windows MSVC, Unix Make/Ninja)가 필요합니다. x86-64 시험 환경은 AVX2 지원 CPU입니다.

```sh
cargo fetch --locked
python scripts/setup.py --backend sqlite --stt whisper --stt-model base --stt-download --demo --stt-demo
```

- `--stt-model tiny|base|small`: 다국어 Whisper 모델 선택(기본 base). `--stt-download`는 해시 및 크기가 고정된 소스·모델·라이선스 다운로드를 명시적으로 허용합니다.
- 다운로드가 끝나면 동일 명령에서 `--stt-download`를 빼고 오프라인 재사용할 수 있습니다. `--target-dir PATH`로 저장 위치를 선택할 수 있으며 운영체제 전역 설치/PATH 수정은 하지 않습니다.
- `--stt-demo`: 10초 영어 음성 샘플의 예상 구절 확인과 실제 Rust `assist` 입력/종료 검사. 한국어 실제 시험은 별도 표에 기록합니다.
- 설치 출력의 `executable`과 `model_path`를 기존 `assist --wav ... --whisper ... --model ... --lang ko`에 전달하면 됩니다. 자세한 명령 및 Linux 빌드 사전조건은 [설치 가이드](docs/stt-migration.ko.md)에 있습니다.


Windows x64 Qwen3-ASR 0.6B Q8 (약 1.15 GB, MSVC/CMake 필요):

```powershell
python scripts/setup.py --backend sqlite --stt qwen --stt-download --stt-demo
```

Qwen은 Windows 전용이며 `--stt-model q8`은 선택적으로 명시할 수 있습니다.

### 경량 한국어 STT · TinyASR (별도 GPL 동반 패키지)

[Scene Stream TinyASR](https://github.com/hoony5/scene-stream-tinyasr)은 GPL-3.0-or-later로 독립 설치합니다. 코어의 Apache-2.0 코드에 TinyASR을 링크하거나 모델·바이너리를 포함하지 않습니다. macOS/Linux는 다음 명령으로 설치합니다(Windows는 x64 Developer PowerShell에서 `python3` 대신 `python` 사용).

```sh
git clone https://github.com/hoony5/scene-stream-tinyasr.git
cd scene-stream-tinyasr
python3 setup.py --download
python3 setup.py --wav sample.wav
```

27개 고정 파일과 한국어 모델/VAD 해시를 검증하며 약 40.57 MB를 다운로드합니다. 동일 한국어 합성 WAV 전사 및 코어 읽기 과업은 macOS ARM64, Debian Linux x64(WSL2), Windows AMD64에서 **3/3 통과**했습니다. Windows/Linux의 추가 clean 6개 합성 발화(115자)에서 각각 CER 0/115 = 0%였습니다. 작은 표본 및 파일 입력 결과이며 실제 사람 발화·마이크·장시간 성능은 미검증입니다. [별도 패키지 실측 원장](https://github.com/hoony5/scene-stream-tinyasr/blob/main/docs/verification.json).

### 공개 설치본 실측 (2026-12-30)

공식 10초 영어 샘플의 예상 구절, 실제 네이티브 전사와 Rust WAV 입력 및 정상 세션 종료를 확인했습니다. 동일 입력, CPU 4스레드, 각 경로 1회 실행(모델 로드 포함). 장비별 성능 순위나 p95 지표가 아닙니다.

| 환경 | STT 모델 | 직접 전사 ms | Rust 입력 ms | 결과 |
| --- | --- | ---: | ---: | --- |
| Windows AMD64 | tiny | 918.58 | 891.22 | 통과 |
| Windows AMD64 | base | 1695.73 | 1766.19 | 통과 |
| Windows AMD64 | small | 5417.87 | 5131.05 | 통과 |
| macOS ARM64 | tiny | 2023.45 | 1758.70 | 통과 |
| macOS ARM64 | base | 9044.89 | 7216.49 | 통과 |
| macOS ARM64 | small | 14341.87 | 14576.55 | 통과 |
| Linux x86_64 Debian WSL2 | tiny | 833.96 | 846.10 | 통과 |
| Linux x86_64 Debian WSL2 | base | 1744.22 | 1572.90 | 통과 |
| Linux x86_64 Debian WSL2 | small | 4633.03 | 4608.83 | 통과 |
| Windows AMD64 | Qwen3-ASR Q8 | 6331.04 | 5743.99 | 통과 |

한국어 별도 검증: 동일한 기존 합성 발화 6개(clean, 115자)에서 Whisper Base Windows·Linux 모두 CER **9/115 = 7.83%**(중앙 1,374.77 / 1,341.13 ms), Windows Qwen Q8은 **0/115 = 0%**(중앙 2,883.23 ms)를 기록했습니다. Qwen은 작은 표본에서 더 정확했지만 Windows Base보다 약 2.10배 느렸으며 일반 발화 정확도 보장은 아닙니다. macOS는 다른 합성 문장 1개에서 정규화 일치, 별도 “화면 상태 알려줘” 읽기 과업이 실제 `verified` 처리되었습니다. 물리 마이크·사람 발화 평가는 아닙니다.

[공개 설치 실측 원장](docs/stt-install-verification.json) · [설치 및 이전 개발본의 상세 정확도/메모리 시험](docs/stt-migration.ko.md)

### 이전 개발본 시험 (참고)

아래 수치는 이전 개발본의 실제 합성음성 시험입니다. 공개 설치본의 CPU cold-start 시험과 측정 경계가 다릅니다.

### Windows · 경량 한국어 STT

한국어 합성 발화 6종 × clean/20/10/0 dB = 24개 조건.

| 엔진 및 방식 | 문자 오류율(CER) ↓ | 과업 성공 | p50 / p95 지연 | 관측 RSS |
| --- | ---: | ---: | ---: | ---: |
| TinyASR 파일 · 2 threads | **0.43%** | **24/24** | 201.80 / 596.70 ms | 59.89 MiB |
| TinyASR 라이브 리플레이 · 2 threads | 0.87% | 23/24 | 973.74 / 4,206.20 ms | 59.39 MiB |
| Whisper resident · 4 threads | 3.91% | 23/24 | **193.46 / 311.38 ms** | 486.59 MiB |

TinyASR은 파일 입력의 정확도와 메모리 효율이 유망하나 Whisper보다 최종 지연시간이 길었습니다. 동일 입력의 별도 실행으로 측정했으며 RSS 측정 경계가 다릅니다. 라이브 리플레이는 실제 마이크 검증이 아닙니다.

### macOS M1 · Whisper 및 어휘 최적화

12개 합성 한국어 WAV, whisper.cpp v1.9.6, Metal, 4 threads, 모델 상주 상태.

| 구성 | CER ↓ | 긍정 과업 / 부정 차단 | p50 / p95 지연 |
| --- | ---: | ---: | ---: |
| Whisper Base | 9.78% | 4/8 · 4/4 | 148.63 / 201.04 ms |
| Whisper Base + 어휘 힌트 | **2.17%** | **6/8 · 4/4** | 158.98 / 312.76 ms |

별도 held-out 시험에서도 CER 20.75% → 13.21%로 개선되었습니다. 제한된 과업 어휘의 효과이며 일반 발화에 대한 보장은 아닙니다.

### Windows · 고용량 모델 비교

별도 합성 한국어 6개 시험에서 Qwen3-ASR 0.6B Q8은 CER 0/63(0%), 중앙 3.245초, 최대 RSS 2,250 MiB를 기록했습니다. Whisper large-v3-turbo Q5는 CER 3/63(4.76%), 22.439초, 988 MiB였습니다. 위 경량 시험과는 입력 및 측정 경계가 다르며 작은 표본입니다.

### 어떤 엔진을 선택할까요?

| 사용 목적 | 권장 후보 | 현재 공개 상태 |
| --- | --- | --- |
| 음성 없이 화면/상태 처리 | Rust 코어 + SQLite 기본 | 설치 및 회귀 검증 완료 |
| 범용 로컬 STT 연동 | Whisper CLI / resident | Whisper CLI 선택 설치 3 OS 통과; resident는 별도 구성 |
| 경량 한국어 파일 입력 | TinyASR | 독립 GPL 패키지 설치 및 코어 연결 3 OS 통과 |
| macOS 과업 중심 음성 | Whisper Base + 어휘 힌트 | 과거 실측, 공개 통합 재검증 필요 |
| 메모리 여유가 있는 한국어 입력 | Qwen3-ASR Q8 | Windows Q8 선택 설치 및 실제 전사 통과 |

권장 후보는 시험 범위 내 선택입니다. 다운로드는 명시적 opt-in이며 자동 활성화되지 않습니다. TinyASR의 Silero VAD는 공식 v6.3 ONNX와 바이트 단위로 일치하며 MIT 원문을 별도 GPL 패키지에 보존했습니다. [VAD 출처·라이선스 검증](https://github.com/hoony5/scene-stream-tinyasr/blob/main/docs/vad-license.ko.md). TinyASR 라이브 연동, Qwen 비Windows 통합, 물리 마이크 및 사람 발화 장시간 시험, 이전 한국어 평가 자료 공개와 결합·재배포 범위의 법률 검토는 별도입니다.

[한국어 STT 설치·이관 가이드 / 전체 시험 결과 및 한계](docs/stt-migration.ko.md)


---


**A local-first scene and event engine for computer-aware assistants.**

Observe changes, maintain a bounded current scene, and query durable metadata without sending every frame to a remote model.

**English evaluation:** [Reproducible English STT benchmark](docs/stt-english.ko.md) — 16 clean synthetic en-US samples; 0/94 word errors, 0/466 character errors; 16/16 Rust WAV-ingress/session-close checks. Limited synthetic file-input scope, not general human-speech accuracy or OpenAI task success.

![Actual recording and query results on SQLite and PostgreSQL](docs/demo-results.svg)

*Recorded output from a synthetic two-batch scene on Windows; the PostgreSQL backend ran on an isolated local PostgreSQL 19.0 instance. This is a data-derived result graphic, not a desktop screenshot or a live-capture throughput benchmark.*

## Scope

This source distribution contains the Rust core, protocol fixtures, DB setup and paired transport benchmark. The optional project-owned Windows audio worker and pinned STT installers are included; other native adapter implementations, private integration bridges, third-party binaries/weights, Tk prototype and historical Git objects remain outside this distribution.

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

Project-owned source is licensed under [Apache-2.0](LICENSE). Dependencies retain their original licenses; see [third-party notices](third-party/README.md). This is a source-only distribution: no dependency binaries, native adapters, SDKs or model weights are redistributed. Never publish private capture data, audio, credentials, personal logs, internal configuration or Git history without review. See [distribution scope](docs/scope.md).

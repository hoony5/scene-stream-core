# Scene Stream Core

한국어 · [English](README.en.md)

**OpenAI Skydive와 같은 실시간 컴퓨터 인지 경험을 위한 무료·오픈소스 대안 코어.**

Apache-2.0 로컬 우선 Rust 엔진입니다. 전체 화면 상태를 반복 전달하는 대신 변경된 픽셀 타일과 구조화된 씬 상태를 증분 처리하고, AI 에이전트가 필요한 상태를 조회하도록 설계했습니다. 코어는 무료이며 기본 SQLite 데모와 벤치마크는 계정·API 키 없이 동작합니다. 외부 모델·API 비용은 별도입니다.

독립 프로젝트이며 OpenAI Skydive와 제휴하거나 기능 동등성·직접 성능 비교를 주장하지 않습니다. [Skydive 공식 소개](https://openai.com/index/meet-skydive/). 현재 공개본은 화면 입력 처리 코어와 검증 도구이며 전체 데스크톱 캡처·제어 제품은 아닙니다.

## 핵심 가치

- **증분 화면 및 상태 처리:** 실제 Rust 픽셀 타일 검출, 변경 씬 이벤트, bounded revision ring과 명시적 resync.
- **비용 효율:** 변경 밀도가 낮을 때 전체 메타데이터 및 API 요청 본문 전송량 감소. API 토큰·청구액 절감은 아직 미측정.
- **로컬 데이터 관리:** SQLite 기본, 기존 로컬 PostgreSQL 선택 사용. 스크린 원본은 씬/DB에 기록하지 않음.
- **모델·권한 분리:** 관측은 실행 권한이 아니며 선택적 모델·음성 입력은 기본 비활성화.

## 화면 처리 성능 · 실제 공개 Rust 경로

Windows AMD64 release 빌드, 1440×900 BGRX(5,184,000 B), 64×64px 타일 345개(가장자리는 부분 타일). 조건별 워밍업 20프레임 후 600프레임, 총 3,000프레임. 각 선택 타일에서 픽셀 1개를 토글하는 합성 입력을 실제 `Canvas::observe`에 입력하여 예상 변경 수·revision·보존 픽셀을 매 프레임 독립 검사했습니다.

| 변경 타일 / 345 | p50 (ms) | p95 (ms) | p99 (ms) | 검증 |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 0.149 | 0.352 | 0.654 | 600/600 |
| 1 | 0.154 | 0.185 | 0.333 | 600/600 |
| 3 | 0.155 | 0.282 | 0.531 | 600/600 |
| 34 | 0.163 | 0.345 | 0.716 | 600/600 |
| 345 | 0.220 | 0.297 | 0.530 | 600/600 |

타이밍은 입력 준비와 검증을 제외한 픽셀 비교·씬 갱신 경로입니다. 물리 화면 캡처, 모델 추론, DB, GPU·네트워크, FPS 보장은 포함하지 않습니다. 공개 코어의 실제 연산 실측이지 실제 데스크톱 캡처 성능이 아닙니다.

[실측 원장 및 전체 표본](docs/canvas-benchmark.json) · [재현 코드](examples/benchmark_canvas.rs)

```sh
cargo run --release --locked --features vision-native --example benchmark_canvas
```

## 전송량 및 비용 효율 검증

동일 1,000개 노드, 60회 갱신, 밀도별 4쌍 Windows Rust + SQLite 실측. 24/24 실행이 독립 상태 및 이벤트 보존 검사를 통과했습니다.

| 변경 밀도 | 전체 입력 | 증분 입력 | 입력 감소 | 전체/증분 중앙 시간 |
| ---: | ---: | ---: | ---: | ---: |
| 1% | 1,226,855 B | 32,556 B | 97.346% | 169.775 / 159.287 ms |
| 10% | 1,260,095 B | 144,593 B | 88.525% | 314.403 / 307.764 ms |
| 100% | 1,264,595 B | 1,264,715 B | -0.009% | 1,759.218 / 1,843.985 ms |

OpenAI 동일 과업 사전 검증(12쌍, 실제 recorder 24/24):

| 변경 밀도 | 전체 요청 본문 | 증분 요청 본문 | 감소 |
| ---: | ---: | ---: | ---: |
| 1% | 8,231 B | 3,776 B | 54.13% |
| 10% | 8,235 B | 4,194 B | 49.07% |
| 100% | 8,251 B | 8,255 B | -0.05% |

각 밀도 4개 과업의 직렬화 JSON 본문 합계이며, 토큰·성공률·API 청구액은 미측정입니다. 실제 API 평가는 크레딧 접근 차단으로 완료 0/12쌍; 지원 후 동일 모델·과업·독립 채점 기준으로 검증할 계획입니다. 밀집 변경에서는 증분 이점이 사라질 수 있습니다.

[메타데이터 원장](docs/transport-benchmark.json) · [OpenAI A/B 방법 및 한계](docs/openai-eval.ko.md)

## 독립 실행 및 코드 생성

[독립 실행 안내](docs/standalone.md)에서 클린 설치, 자연어 코드 생성,
Windows 창 지정 읽기를 시작할 수 있습니다. 기존 공개 엔진과 DSL을 사용합니다.

## 설치 및 실제 실행

Rust/Cargo(edition 2024), Python 3.10+, 플랫폼 C 컴파일러가 필요합니다. 최초 잠금 의존성 다운로드 후 기본 설치는 오프라인입니다.

```sh
cargo fetch --locked
python scripts/setup.py --backend sqlite --demo
```

PostgreSQL은 선택 사항: 별도 로컬 DB와 프로세스 환경의 `SCENE_PG_DSN` 필요. [DB 설치 및 연결 가이드](docs/storage.md) · [영문 전체 실행 예제](README.en.md#quick-start).

![SQLite 및 PostgreSQL 실제 기록 및 조회 결과](docs/demo-results.svg)

*Windows 합성 씬 두 배치의 실제 기록·조회 데이터에서 만든 결과 이미지. 물리 화면 캡처나 FPS 스크린샷은 아닙니다.*

| 환경 | SQLite 회귀 | PostgreSQL 회귀 | 실제 로컬 PG |
| --- | ---: | ---: | --- |
| Windows x64 | 114 통과 | 114 통과 | 19.0 초기 코어 통과 |
| macOS ARM64 | 119 통과 | 119 통과 | 17.12 통과 |
| Linux x64 Debian/WSL2 | 118 통과 | 118 통과 | 19.0 격리 Linux 컨테이너 통과 |

[검증 범위 및 재현](docs/verification.md) · [공개 범위](docs/scope.md) · [Apache-2.0](LICENSE) · [외부 라이선스](third-party/README.md)

## 선택 기능: 음성 인식

STT는 코어의 필수 의존성이 아닙니다. [한국어 실측 및 선택 설치](docs/stt-migration.ko.md), [영어 실측](docs/stt-english.ko.md). 아래 상세 기존 시험은 보존합니다.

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

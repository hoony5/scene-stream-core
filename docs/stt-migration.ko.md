# STT(음성 → 텍스트) 이관 및 설치 가이드

한국어 우선 · 2026-12-30 · 공개 코어 기준 `7bb814bcdc033e27f9364bfd851dbb10a339cc28`

Scene Stream의 STT는 음성 입력을 텍스트로 바꿔 기존 Rust 어시스턴트 런타임에 전달하는 선택 기능이다. 음성 합성(TTS)은 별개다. 이 문서는 개발본에서 실제 수행한 시험의 요약과 현재 공개본에 연결할 수 있는 경로를 제공한다. **공개본에서 모든 STT 엔진이 설치·실행 검증되었다는 의미는 아니다.**

## 1. 공개 범위 및 이관 지도

| 구성 | 현재 공개본 | 이관 방법 |
| --- | --- | --- |
| Rust 음성 입력·검증 | `src/assist.rs`, `src/speech.rs` 포함 | 기존 엔진 유지 |
| 텍스트 → 어시스턴트 | `assist --text` 포함 | STT와 독립적으로 확인 |
| Whisper CLI / resident server | 호출 계약 포함, 바이너리·모델 미포함 | 외부 설치 후 절대경로 지정 |
| Windows audio.cpp worker | 호출 계약 포함, 네이티브 worker·DLL 미포함 | 개발본의 `native/windows/Audio.cpp`, `native/windows/build-audio.cmd`를 권리·의존성 확인 후 별도 이관 |
| TinyASR | 격리 검증 프로토타입, 공개 설치 패키지 미포함 | 전용 adapter/worker 포팅 및 재검증 필요 |
| 마이크·Apple 음성 어댑터 | 완성된 네이티브 설치 패키지 미포함 | 운영체제별 권한 및 실제 마이크 검증 필요 |
| SQLite / PostgreSQL | 공개 코어에서 선택 설치 가능 | STT와 독립적; 어시스턴트 로컬 상태는 SQLite 유지 |

```mermaid
flowchart LR
  A[사용자가 지정한 WAV] --> B[선택 STT 엔진]
  B --> C[텍스트]
  C --> D[Rust assist 런타임]
  D --> E[권한 및 과업 판단]
  D --> F[Scene Stream 상태 및 조회]
```

## 2. 현재 가능한 설치 및 연결

코어 설치는 [README](../README.md)의 사전조건을 따른다. 아래 명령은 외부 STT 설치를 자동으로 수행하지 않는다.

```sh
cargo fetch --locked
python scripts/setup.py --backend sqlite --demo
# PostgreSQL을 사용할 경우 (별도 로컬 DB 구성 필요)
python scripts/setup.py --backend postgres
```

STT 없이 먼저 코어를 확인한다. Windows에서는 실행 파일 이름에 `.exe`를 붙인다. 아래 예제의 구성 파일은 **사용자가 준비한 유효한 런타임 CONFIG**이며 경로는 예시다. 개인 환경 설정, 토큰 및 실데이터를 저장소에 커밋하지 않는다.

```sh
target/setup/sqlite/scene-stream assist --text "테스트 명령" -- /absolute/path/runtime-config.json
```

### 2.1 Whisper: Windows / macOS / Linux 연결 후보

[whisper.cpp](https://github.com/ggml-org/whisper.cpp)의 실행 파일과 호환 모델을 공식 배포 경로에서 별도 확보한다. 개발본 macOS 시험에서는 v1.9.6을 사용했다. 해당 버전의 빌드 안내와 모델별 라이선스를 확인한다. 다음은 공개 소스에 존재하는 명령 계약 예시이며 신규 공개 설치본의 OS별 실측 재검증은 별도 필요하다.

```sh
target/setup/sqlite/scene-stream assist \
  --wav /absolute/path/input.wav \
  --whisper /absolute/path/whisper-cli \
  --model /absolute/path/ggml-base.bin \
  --lang ko -- /absolute/path/runtime-config.json
```

WAV는 mono, 16 kHz, PCM16으로 준비한다(최대 10초). 필요한 경우 별도 설치한 FFmpeg로 변환할 수 있다.

```sh
ffmpeg -i input.wav -ac 1 -ar 16000 -c:a pcm_s16le prepared.wav
```

이미 로컬에 별도 구성한 resident whisper-server는 `--resident-curl ABS --port PORT --lang ko`로 연결하는 경로도 있다. 연결 실패를 숨기기 위한 자동 모델 전환을 활성화하지 않는다.

### 2.2 Windows audio.cpp / Qwen3-ASR

개발 당시 사용한 [audio.cpp v0.9.9](https://github.com/0xShug0/audio.cpp/releases/tag/v0.9.9) Windows x64 CPU C API 아카이브의 SHA-256은 `c840d7ec02983597be12f9362af2d3552f7353795788d3b5504f2059496e7fe8`였다. 이관할 worker는 x64 MSVC로 빌드하고 의존 DLL과 원문 라이선스를 함께 검증한다. 개발본의 Q8 모델 식별자는 `qwen3-asr-0.6b-q8_0.gguf` (1,151,279,968 bytes, SHA-256 `5c53bbb9a6b2ade85c16c290c560658ca18b78a23c323378528f1f945683fcbe`)이다. 모델의 배포 권리와 정확한 원본 다운로드 경로 확인 전에는 공개본에서 자동 다운로드하지 않는다.

호환 worker를 사용자가 직접 확보한 경우에만 다음 계약으로 호출할 수 있다.

```powershell
& '.\target\setup\sqlite\scene-stream.exe' assist `
  --wav 'C:\asr\prepared.wav' `
  --audio-cpp 'C:\asr\scene-audio-win.exe' `
  --model 'C:\asr\qwen3-asr-0.6b-q8_0.gguf' `
  --lang ko -- 'C:\asr\runtime-config.json'
```

Worker 계약: `worker asr MODEL LANG`, stdin은 16 kHz mono PCM16 raw samples, stdout은 UTF-8 텍스트. Rust는 90초 제한과 출력 크기 제한을 적용하며 실패는 오류로 처리한다. 별도의 worker 없이 위 명령이 동작한다고 가정해서는 안 된다.

### 2.3 TinyASR 이관 후보

개발 당시 시험한 원본 식별자:

- 소스: [dkaraush/tinyasr](https://github.com/dkaraush/tinyasr/tree/39021c5372df3d311c9968583c60331e03ab097b)
- 모델: [TelegramMessenger/TinyASR](https://huggingface.co/TelegramMessenger/TinyASR/tree/7a22af6ecb5b28aab96afb92be6b528b079a4d7d), `ko.tzf.gz`
- 시험에 사용한 압축 해제 모델 `ko.tzf` SHA-256: `e35c44fd5da9f41daed7a7a2f18ef5cf3c00946a828de698258a28dce367dc4b`
- 시험 VAD `silero_vad.onnx` SHA-256: `f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31`

위는 시험 대상의 식별 정보이지 재배포 권리 인증이 아니다. 모델·VAD·소스의 원문 라이선스를 각각 확인한 후 외부 설치/체크섬 검증과 adapter 연결을 구현해야 한다. 현재 setup.py에 `--stt` 옵션은 없으며 TinyASR을 직접 선택할 수 없다.

## 3. 이전 개발본의 실제 시험 결과

CER은 기준 문장 대비 정규화 문자 편집 거리 비율(낮을수록 좋음), 의도 성공은 예상 과업 계획과의 일치율이다. 서로 다른 시험의 시간·메모리는 직접 합산하거나 순위를 확정하지 않는다.

### 3.1 Windows: TinyASR 한국어 (FS-73)

한국어 합성 음성 6종 × clean/20/10/0 dB 조건 = 24개. 파일 모드 및 디지털 라이브 리플레이(물리 마이크 아님). 1·2스레드 TinyASR 시험(R2), 동일 입력 Whisper 재실행(R3), 의도 판정 보정 후 재검증(R4)의 기록이다.

| 엔진 / 경로 | CER | p50 | p95 | 메모리 관측값 | 의도 성공 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TinyASR 파일 1 thread | 0.43% | 273.73 ms | 883.17 ms | 58.80 MiB | 24/24 |
| TinyASR 파일 2 threads | 0.43% | 201.80 ms | 596.70 ms | 59.89 MiB | 24/24 |
| TinyASR 라이브 리플레이 1 thread | 0.87% | 1,337.10 ms | 5,480.13 ms | 58.76 MiB | 23/24 |
| TinyASR 라이브 리플레이 2 threads | 0.87% | 973.74 ms | 4,206.20 ms | 59.39 MiB | 23/24 |
| Whisper resident 4 threads | 3.91% | 193.46 ms | 311.38 ms | 486.59 MiB | 23/24 |

TinyASR 메모리는 완료 시 최대 관측 RSS, Whisper는 시험 로그의 최대 RSS다. 측정 경계가 달라 엄밀한 peak-memory 배수 비교는 아니다. 동일 입력이지만 ASR 시간은 R2/R3 별도 실행이다. TinyASR은 파일 2스레드 기준 Whisper보다 CER이 3.48%p 낮았으나 p50/p95는 더 느렸다. 0 dB에서 TinyASR 파일 CER 1.74%, Whisper 10.43%; 라이브 모드와 Whisper는 각각 하나의 서로 다른 과업 조건에서 안전하게 clarification으로 전환했다. 2스레드 라이브 첫 연산 p50은 67.51 ms로 최종 인식 지연과 다르다.

R1은 UTF-8 BOM 처리 오류로 실패했다. R3의 초기 Whisper 의도 평가 파싱 오류는 R4에서 수정해 총 120회 전사(각 경로 24회)를 확인했다. 초기 잘못된 의도 판정값을 성능 수치로 사용하지 않았다.

### 3.2 Windows: Qwen3-ASR / Whisper (합성 한국어 6개)

| 엔진 | 정규화 CER | 중앙 시간 | 최대 RSS |
| --- | ---: | ---: | ---: |
| Qwen3-ASR 0.6B Q8 (CPU, 4 threads) | 0/63 (0%) | 3.245 s | 2,250 MiB |
| Whisper large-v3-turbo Q5 | 3/63 (4.76%) | 22.439 s | 988 MiB |

이 시험에서 Qwen은 약 6.92배 빠르지만 RSS는 약 2.28배 높았다. 숫자 표기 차이가 CER에 포함된다. 표본이 매우 작으며 일반 한국어 발화의 정확도 보장이 아니다. 저메모리 상황에서 GGML 할당 실패도 관찰됐다. FS-75의 해당 체크포인트 그래프 아레나 조정 시험에서 7쌍 출력은 동일했고 최대 프로세스 커밋은 2,638.10 → 2,189.29 MiB(약 -17%)였지만 RSS는 거의 동일했다.

### 3.3 macOS M1: whisper.cpp v1.9.6 (Metal, 4 threads, warm)

12개 합성 한국어 WAV(두 음색, 8개 긍정 / 4개 부정 조건), 모델 초기화 후 인식. 시간과 RSS는 해당 시험의 기록이다.

| 모델 | CER | p50 | p95 | RSS | 긍정 과업 / 부정 차단 |
| --- | ---: | ---: | ---: | ---: | ---: |
| tiny | 32.61% | 85.75 ms | 319.21 ms | 246,800 KiB | 2/8 · 4/4 |
| base | 9.78% | 148.63 ms | 201.04 ms | 337,952 KiB | 4/8 · 4/4 |
| small | 11.96% | 451.01 ms | 1,241.21 ms | 703,248 KiB | 4/8 · 4/4 |
| base + 어휘 힌트 | 2.17% | 158.98 ms | 312.76 ms | 324,688 KiB | 6/8 · 4/4 |

별도 held-out 12개 WAV에서 base → 어휘 힌트 적용으로 CER 20.75% → 13.21%, 긍정 4/8 → 6/8, 부정 차단 4/4 유지, p50 153.97 → 161.85 ms였다. 일반 발화 성능 보장이 아니라 제한된 과업 어휘에 대한 검증이다.

모델 상주 반복 시험(60.28초, 동일 입력 재사용): 489회 중 알려진 명령 367/367, 무음 122/122, p50 144.25 ms, p95 154.59 ms, 샘플링 최대 RSS 323,312 KiB. 반복 안정성 시험이지 새 발화 다양성 시험은 아니다.

## 4. 권장 운영 및 남은 작업

- **기본값:** STT 없이도 코어 설치·실행 가능. STT는 명시적 opt-in으로 유지.
- **경량 후보:** 한국어 Windows 파일 입력 TinyASR. 라이브 최종 지연 및 물리 마이크 품질 개선이 선행되어야 한다.
- **호환성 후보:** Whisper. macOS에서는 base + 제한적 어휘 힌트가 시험상 유용했으나 과업별 재검증이 필요하다.
- **품질/메모리 절충 후보:** Qwen3-ASR. 메모리 여유와 모델 권리를 확인 후 선택.
- **보안:** 로컬 파일/모델/worker 경로를 명시하고 사용자 동의 없이 마이크나 원격 전사를 활성화하지 않는다. STT 텍스트를 실행 권한으로 해석하지 않는다. 신뢰하지 않는 명령은 확인 단계로 보낸다.

| 완료 기준 | 현재 |
| --- | --- |
| 공개 Rust 입력 계약 | 소스 확인 |
| 과거 Windows/macOS 합성음성 시험 | 개발본 실측 확인 |
| STT 전용 설치 선택 및 모델 다운로드 검증 | 미구현 |
| TinyASR worker 공개 이관 / 통합 회귀 | 미완료 |
| Linux STT 실측 | 미확인 |
| 물리 마이크·사람 발화·환경별 장시간 검증 | 미완료 |
| 원문 라이선스·모델 출처·재배포 범위 | 개별 확인 후 승인 필요 |
| 익명 합성 평가 자료/측정 원장 공개 | 미포함 |
| OpenAI 실제 모델 토큰·비용·성공률 A/B | 이 문서에서는 미검증, STT 지표와 별개 |

현재 수치는 개발본에서 실제 실행한 기록을 재확인한 역사적 결과이며, 원본 로그/시험 입력은 이 공개본에 포함되지 않아 독립 재현이 아직 불가능하다. 공개 adapter의 clean-install 시험(Windows/macOS/Linux), 같은 평가 입력 및 독립 채점기, 해당 버전과 자원 측정 방법을 공개해야 재현 가능한 릴리스 증거가 된다. 원본 사용자의 음성, 비공개 로그, 내부 구성, 외부 모델 바이너리는 그대로 공개하지 않는다.

프로젝트 소스는 Apache-2.0이며 외부 라이브러리·모델은 해당 라이선스가 우선한다. [공개 범위](scope.md) · [검증 범위](verification.md) · [외부 의존성](../third-party/README.md).

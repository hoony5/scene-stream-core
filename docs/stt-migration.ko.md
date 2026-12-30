# STT(음성 → 텍스트) 이관 및 설치 가이드

한국어 우선 · 2026-12-30 · FS-119 선택형 STT 설치 갱신

Scene Stream의 STT는 음성 입력을 텍스트로 바꿔 기존 Rust 어시스턴트 런타임에 전달하는 선택 기능이다. 음성 합성(TTS)은 별개다. 이 문서는 개발본에서 실제 수행한 시험의 요약과 현재 공개본에 연결할 수 있는 경로를 제공한다. **Whisper 3개 모델 × 3개 OS 및 Windows Qwen Q8을 실제 설치·실행 검증했다.** TinyASR은 별도 GPL 패키지에서 macOS/Linux/Windows 설치와 텍스트 연결을 검증했다. 다른 네이티브 어댑터는 여전히 이관 대상이다.

## 1. 공개 범위 및 이관 지도

| 구성 | 현재 공개본 | 이관 방법 |
| --- | --- | --- |
| Rust 음성 입력·검증 | `src/assist.rs`, `src/speech.rs` 포함 | 기존 엔진 유지 |
| 텍스트 → 어시스턴트 | `assist --text` 포함 | STT와 독립적으로 확인 |
| Whisper CLI / resident server | CLI 선택 설치 제공, 바이너리·모델은 외부 다운로드·로컬 빌드 | `--stt whisper`; resident는 별도 설정 |
| Windows audio.cpp worker | 프로젝트 소유 `native/windows/Audio.cpp`와 CMake 빌드 포함, 외부 DLL·모델 미포함 | `--stt qwen` (Windows x64) |
| TinyASR | [독립 GPL 설치 패키지](https://github.com/hoony5/scene-stream-tinyasr) | 3 OS 다운로드·빌드·한국어 전사·텍스트 연동 통과 |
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

코어 설치는 [README](../README.md)의 사전조건을 따른다. STT는 기본 비활성화이며 다음 기존 코어 명령은 모델을 다운로드하지 않는다.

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

### 2.1 Whisper: Windows / macOS / Linux 선택 설치

[whisper.cpp v1.9.6](https://github.com/ggml-org/whisper.cpp/tree/96ec4d9823e9d0211944172da35f9f29134af990) 소스와 [공식 GGML 모델](https://huggingface.co/ggerganov/whisper.cpp/tree/5359861c739e955e79d9a303bcbc70fb988958b1)을 고정된 크기·SHA-256으로 확보하고 네이티브 CPU worker를 로컬에서 빌드한다. CMake, 컴파일러 및 생성기에 필요한 도구(Unix Make 또는 Ninja, Windows MSVC)가 설치되어야 한다. x86-64 시험 CPU는 AVX2 지원. Python 3.10+ 필요.

```sh
cargo fetch --locked
python scripts/setup.py --backend sqlite --stt whisper --stt-model base --stt-download --demo --stt-demo
```

`--stt-model tiny|base|small`을 선택한다. Linux와 macOS에서는 일반적으로 `python3`를 사용한다. macOS Python 설치본에 기본 CA 인증서가 없다면 검증된 시스템 인증서 경로가 존재하는 경우 `SSL_CERT_FILE=/etc/ssl/cert.pem python3 ...`로 지정한다. TLS 검증을 비활성화하지 않는다.

`--stt-download`가 없으면 캐시된 검증 아티팩트만 사용하고 다운로드하지 않는다. `--target-dir PATH`로 볼륨을 선택한다. 해시 오류는 즉시 실패하며 손상 캐시를 자동 덮어쓰지 않는다. 성공 시 JSON에 절대경로 `executable`, `model_path`가 나오므로 아래 명령에 명시한다.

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

공개 설치본이 사용하는 [audio.cpp v0.9.9](https://github.com/0xShug0/audio.cpp/releases/tag/v0.9.9) Windows x64 CPU C API 아카이브의 SHA-256은 `c840d7ec02983597be12f9362af2d3552f7353795788d3b5504f2059496e7fe8`였다. worker는 x64 MSVC/CMake로 빌드하며 의존 DLL을 로컬에 함께 설치한다. 개발본의 Q8 모델 식별자는 `qwen3-asr-0.6b-q8_0.gguf` (1,151,279,968 bytes, SHA-256 `5c53bbb9a6b2ade85c16c290c560658ca18b78a23c323378528f1f945683fcbe`)이다. 공식 [audio.cpp GGUF Q8 모델](https://huggingface.co/audio-cpp/audio.cpp-gguf/tree/0dc9c9307387635eb7731ae879671026c6994824/Qwen3-ASR-0.6B-GGUF)과 해시가 일치하며, 모델별 원본 라이선스는 Apache-2.0이다. 원문은 [third-party/optional-stt](../third-party/optional-stt)에 있다.

Windows x64의 선택 설치:

```powershell
python scripts/setup.py --backend sqlite --stt qwen --stt-download --stt-demo
```

Qwen 모델은 Q8 단일 모델이며 `--stt-model q8`을 명시해도 된다. 출력된 경로를 사용해 직접 호출한다.

```powershell
& '.\target\setup\sqlite\scene-stream.exe' assist `
  --wav 'C:\asr\prepared.wav' `
  --audio-cpp 'C:\asr\scene-audio-win.exe' `
  --model 'C:\asr\qwen3-asr-0.6b-q8_0.gguf' `
  --lang ko -- 'C:\asr\runtime-config.json'
```

Worker 계약: `worker asr MODEL LANG`, stdin은 16 kHz mono PCM16 raw samples, stdout은 UTF-8 텍스트. Rust는 90초 제한과 출력 크기 제한을 적용하며 실패는 오류로 처리한다. 별도의 worker 없이 위 명령이 동작한다고 가정해서는 안 된다.

### 2.3 TinyASR 독립 설치

개발 당시 시험한 원본 식별자:

- 소스: [dkaraush/tinyasr](https://github.com/dkaraush/tinyasr/tree/39021c5372df3d311c9968583c60331e03ab097b)
- 모델: [TelegramMessenger/TinyASR](https://huggingface.co/TelegramMessenger/TinyASR/tree/7a22af6ecb5b28aab96afb92be6b528b079a4d7d), `ko.tzf.gz`
- 시험에 사용한 압축 해제 모델 `ko.tzf` SHA-256: `e35c44fd5da9f41daed7a7a2f18ef5cf3c00946a828de698258a28dce367dc4b`
- 시험 VAD `silero_vad.onnx` SHA-256: `f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31`

소스(GPL-3.0-or-later), 모델 저장소(GPL-3.0)의 고정 원문을 확보하고, [독립 저장소](https://github.com/hoony5/scene-stream-tinyasr)에서 로컬 빌드 및 모델 다운로드를 제공한다. Apache 코어의 `--stt` 선택에는 TinyASR을 추가하지 않고 텍스트 계약으로 연결한다. 별도 프로세스 방식은 구성 요소별 권리 및 라이선스 적용 범위의 법률적 결론을 의미하지 않는다.

```sh
git clone https://github.com/hoony5/scene-stream-tinyasr.git
cd scene-stream-tinyasr
python3 setup.py --download
python3 setup.py --wav sample.wav
```

Windows는 x64 Developer PowerShell에서 `python` 사용. Rust/Cargo, 네이티브 링커 및 HTTPS 인증서 검증이 필요하다. 원문 설치 및 실측 방법은 독립 저장소 README 참조. 코어에 결과를 전달할 때에는 기존 `assist --text` 명령을 사용한다.

## 3. 공개 설치본 실측

Whisper tiny/base/small × Windows AMD64, macOS ARM64, Linux x86_64 Debian(WSL2)의 9개 조합과 Windows Qwen Q8 1개 조합이 실제 설치 및 영어 음성 전사, Rust 입력과 세션 정상 종료를 통과했다. Base는 다운로드 없는 오프라인 재사용도 세 OS에서 재검증했다.

[공개 설치 실측 원장](stt-install-verification.json)에 원본 revision, 직접 전사·Rust 입력 시간, 환경, 실패/복구, 별도 한국어 검증 범위를 기록했다. 테스트 입력은 동일한 업스트림 JFK 샘플을 10초로 절단한 것이며 영어 기준 구절을 독립적으로 검사한다. 명령 실행 권한은 부여하지 않는다. 추가로 Windows 및 Linux에서 동일 clean 한국어 6개(115자) Whisper Base CER 7.83%, Windows Qwen Q8 CER 0/115(0%, 중앙 2,883.23 ms), macOS 한국어 합성 문장 1개 정규화 일치 및 읽기 전용 scene.stats 과업 1건 verified를 확인했다.

## 4. 이전 개발본의 실제 시험 결과

CER은 기준 문장 대비 정규화 문자 편집 거리 비율(낮을수록 좋음), 의도 성공은 예상 과업 계획과의 일치율이다. 서로 다른 시험의 시간·메모리는 직접 합산하거나 순위를 확정하지 않는다.

### 4.1 Windows: TinyASR 한국어 (FS-73)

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

### 4.2 Windows: Qwen3-ASR / Whisper (합성 한국어 6개)

| 엔진 | 정규화 CER | 중앙 시간 | 최대 RSS |
| --- | ---: | ---: | ---: |
| Qwen3-ASR 0.6B Q8 (CPU, 4 threads) | 0/63 (0%) | 3.245 s | 2,250 MiB |
| Whisper large-v3-turbo Q5 | 3/63 (4.76%) | 22.439 s | 988 MiB |

이 시험에서 Qwen은 약 6.92배 빠르지만 RSS는 약 2.28배 높았다. 숫자 표기 차이가 CER에 포함된다. 표본이 매우 작으며 일반 한국어 발화의 정확도 보장이 아니다. 저메모리 상황에서 GGML 할당 실패도 관찰됐다. FS-75의 해당 체크포인트 그래프 아레나 조정 시험에서 7쌍 출력은 동일했고 최대 프로세스 커밋은 2,638.10 → 2,189.29 MiB(약 -17%)였지만 RSS는 거의 동일했다.

### 4.3 macOS M1: whisper.cpp v1.9.6 (Metal, 4 threads, warm)

12개 합성 한국어 WAV(두 음색, 8개 긍정 / 4개 부정 조건), 모델 초기화 후 인식. 시간과 RSS는 해당 시험의 기록이다.

| 모델 | CER | p50 | p95 | RSS | 긍정 과업 / 부정 차단 |
| --- | ---: | ---: | ---: | ---: | ---: |
| tiny | 32.61% | 85.75 ms | 319.21 ms | 246,800 KiB | 2/8 · 4/4 |
| base | 9.78% | 148.63 ms | 201.04 ms | 337,952 KiB | 4/8 · 4/4 |
| small | 11.96% | 451.01 ms | 1,241.21 ms | 703,248 KiB | 4/8 · 4/4 |
| base + 어휘 힌트 | 2.17% | 158.98 ms | 312.76 ms | 324,688 KiB | 6/8 · 4/4 |

별도 held-out 12개 WAV에서 base → 어휘 힌트 적용으로 CER 20.75% → 13.21%, 긍정 4/8 → 6/8, 부정 차단 4/4 유지, p50 153.97 → 161.85 ms였다. 일반 발화 성능 보장이 아니라 제한된 과업 어휘에 대한 검증이다.

모델 상주 반복 시험(60.28초, 동일 입력 재사용): 489회 중 알려진 명령 367/367, 무음 122/122, p50 144.25 ms, p95 154.59 ms, 샘플링 최대 RSS 323,312 KiB. 반복 안정성 시험이지 새 발화 다양성 시험은 아니다.

## 5. 권장 운영 및 남은 작업

- **기본값:** STT 없이도 코어 설치·실행 가능. STT는 명시적 opt-in으로 유지. `--stt whisper` 또는 Windows `--stt qwen` 선택 후 다운로드는 별도 승인 옵션으로 제공.
- **경량 후보:** 한국어 파일 입력 TinyASR(별도 GPL 패키지, 3 OS). 라이브 최종 지연 및 물리 마이크 품질 개선이 선행되어야 한다.
- **호환성 후보:** Whisper. macOS에서는 base + 제한적 어휘 힌트가 시험상 유용했으나 과업별 재검증이 필요하다.
- **품질/메모리 절충 후보:** Qwen3-ASR. 메모리 여유와 모델 권리를 확인 후 선택.
- **보안:** 로컬 파일/모델/worker 경로를 명시하고 사용자 동의 없이 마이크나 원격 전사를 활성화하지 않는다. STT 텍스트를 실행 권한으로 해석하지 않는다. 신뢰하지 않는 명령은 확인 단계로 보낸다.

| 완료 기준 | 현재 |
| --- | --- |
| 공개 Rust 입력 계약 | 소스 확인 |
| 과거 Windows/macOS 합성음성 시험 | 개발본 실측 확인 |
| STT 전용 설치 선택 및 모델 다운로드 검증 | Whisper 3 OS × 3 모델, Qwen Windows x64 Q8 통과 |
| TinyASR worker 공개 이관 / 통합 회귀 | 독립 GPL 패키지 3 OS 검증 완료; 코어에는 텍스트만 전달 |
| Linux STT 실측 | Debian WSL2 네이티브 CPU 전사 및 Rust 연결 통과; bare metal 미검증 |
| 물리 마이크·사람 발화·환경별 장시간 검증 | 미완료 |
| 원문 라이선스·모델 출처·재배포 범위 | Whisper MIT, Qwen/audio.cpp Apache-2.0 원문 및 출처 확인; TinyASR 소스·ASR 모델 GPL, 별도 패키지; Silero VAD v6.3 MIT 원본 및 바이트 동일성 검증 완료; 결합·재배포 법률 검토는 별도 |
| 익명 합성 평가 자료/측정 원장 공개 | 미포함 |
| OpenAI 실제 모델 토큰·비용·성공률 A/B | 이 문서에서는 미검증, STT 지표와 별개 |

4절은 이전 개발본의 역사적 결과이며 원본 로그/시험 입력 미포함으로 독립 재현이 아직 불가능하다. 3절의 공개 설치 smoke는 `--stt-demo`로 재현 가능하며, 한국어 과거 평가 입력·장시간 실측 및 실제 마이크 검증 자료 공개는 남아 있다. 원본 사용자의 음성, 비공개 로그, 내부 구성, 외부 모델 바이너리는 그대로 공개하지 않는다.

프로젝트 소스는 Apache-2.0이며 외부 라이브러리·모델은 해당 라이선스가 우선한다. [공개 범위](scope.md) · [검증 범위](verification.md) · [외부 의존성](../third-party/README.md).

### TinyASR 독립 프로세스 초기 검증 (2026-12-30)

Apache 코어에 GPL 라이브러리를 링크하거나 모델을 포함하지 않는 별도 프로세스 방식의 비공개 프로토타입을 macOS ARM64에서 확인했습니다. upstream [소스 고정 버전](https://github.com/dkaraush/tinyasr/tree/39021c5372df3d311c9968583c60331e03ab097b)(GPL-3.0-or-later), [모델 고정 버전](https://huggingface.co/TelegramMessenger/TinyASR/tree/7a22af6ecb5b28aab96afb92be6b528b079a4d7d)의 한국어 모델과 VAD 아티팩트가 일치했습니다.

| 아티팩트 | 압축 SHA-256 |
| --- | --- |
| models/ko.tzf.gz | 90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0 |
| models/silero_vad.onnx.gz | 4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13 |

입력 계약: 16 kHz 모노 PCM16LE 최대 10초 → 별도 TinyASR 워커(한국어, CPU 2스레드, beam 4) → UTF-8 전사 텍스트. 실제 합성 입력 “화면 상태 알려줘”가 “화면 상태 알려줘.”로 전사됐으며 다음 공개 코어 명령에서 읽기 과업 및 정상 세션 종료를 확인했습니다.

```sh
target/setup/sqlite/scene-stream assist --text "화면 상태 알려줘." -- config/runtime.json --intents config/intent-ko.json
```

잘못된 홀수 바이트 PCM은 워커에서 거부되었습니다. 초기 Mac 프로토타입 후속으로 아래 독립 설치 및 동일 입력 검증을 완료했습니다.

### TinyASR 독립 설치 최종 검증 (2026-12-30)

[GPL 동반 패키지 공개 main](https://github.com/hoony5/scene-stream-tinyasr) · [실측 원장](https://github.com/hoony5/scene-stream-tinyasr/blob/main/docs/verification.json) · 설치 코드 검증 커밋 `3cd192d`, 공개 증거 커밋 `e63be8e`. VAD 라이선스 검증 커밋 `ed1d0b0`.

| 환경 | 신규 다운로드/빌드 | 공통 WAV 전사 및 코어 읽기 과업 | 전사 경로 ms | 추가 clean CER |
| --- | --- | --- | ---: | --- |
| macOS ARM64 | 통과 | 일치 / verified / 정상 종료 | 1,248.32 | 미측정 |
| Linux x86_64 Debian WSL2 | 통과 (Python HTTPS) | 일치 / verified / 정상 종료 | 595.66 | 0/115 (6개) |
| Windows AMD64 MSVC | 통과 | 일치 / verified / 정상 종료 | 2,562.68 | 0/115 (6개) |

공통 SHA-256 WAV 한 개를 동일하게 실행(16 kHz mono PCM16, CPU 2 threads, beam 4). 추가 clean 6개 동일 입력의 중앙 전사 경로 Windows 1,161.55 ms, Linux 580.59 ms. Python 시작, 설치 파일 해시 검증, WAV 처리, 모델 로드와 추론을 포함하며 코어 실행 시간은 제외한다. 각 조건 단일 cold-path 실행이므로 장비 비교나 일반 정확도 보장은 아니다. 4개 부정 경계(잘못된 PCM, 다운로드 미승인, WAV rate, 손상 SHA-256 검사)를 3 OS 모두 통과했다. 초기 Linux에 curl이 없어서 Python TLS 검증 폴백을 구현했고, 최종 세 OS에서 실제 신규 설치를 검증했다. 데이터 파일은 배포하지 않으며 입력별 해시·채점 결과를 공개했다. 기존 Whisper/Qwen 설치와 원래 Apache 코어 실행 코드는 변경하지 않았다.


### Silero VAD 원본 라이선스 최종 검증 (2026-12-30)

기존 TinyASR 설치기에서 내려받은 gzip, 압축 해제 ONNX, 공식 Silero VAD v6.3 Git 원본을 비교했다. 공식 모델 변경 커밋 `57053ec6ef95ab4704d380e3ff5b98c2f093586c`과 v6.3 태그 커밋의 Git blob이 동일하다. 실제 설치 파일과 공식 ONNX는 2,204,103 B, SHA-256 `f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31`, 바이트 일치까지 확인했다.

공식 커밋 LICENSE 및 README 본문은 MIT, pinned TinyASR README도 Silero VAD MIT임을 명시한다. 배지 대체 텍스트의 불일치와 앞선 v6.2.3에 대한 유지보수자의 MIT 응답도 [검증 기록](https://github.com/hoony5/scene-stream-tinyasr/blob/main/docs/vad-license.ko.md)에 남겼다. [MIT 원문](https://github.com/hoony5/scene-stream-tinyasr/blob/main/LICENSES/Silero-VAD-MIT.txt)과 [기계 판독 원장](https://github.com/hoony5/scene-stream-tinyasr/blob/main/docs/vad-license-evidence.json)은 별도 GPL 동반 저장소에 보관한다. Apache 코어에 GPL 코드·VAD 모델·ASR 모델을 추가하지 않았다. 고정 TinyASR 소스·ASR 모델의 GPL 조건과 Silero MIT를 구별하며, 별도 프로세스가 결합 저작물 여부에 대한 법률적 결론이라는 주장을 하지 않는다.

문서·고지만 갱신했으며 이전 3 OS 검증 대상 설치기·모델·코어 실행 코드는 변경하지 않았다.

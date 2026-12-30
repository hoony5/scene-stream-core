# 영어 STT 별도 실측 / English STT benchmark

기준일: 2026-12-30 · FS-119 · 공개 코어 기준 커밋 `9271c13eb2f0254d5d462f183cc1f1171c5a866e`.

## 한국어 요약

공개 저장소를 새로 복제하고 Windows AMD64에서 Rust SQLite 기본 코어 및 고정 Whisper Base (멀티링구얼)를 새로 빌드했다. Windows System.Speech의 Microsoft Zira Desktop(en-US) 단일 합성 음색으로 사용자 화면 조회·취소·부정 표현을 포함한 영어 8문장을 일반 속도(0) 및 빠른 속도(+3)로 생성했다. 동일 16 kHz mono PCM16 10초 이내 WAV를 실제 네이티브 CLI와 Rust `assist --wav --lang en`에 각각 전달했다. 모델·바이너리 해시, 원문, 입력 해시, 전사, 실패 포함 결과는 [원장](stt-english.json)에 있다.

| 합성 발화 속도 | 측정 수 | WER | CER | 정규화 완전 일치 | CLI p50 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 일반 (0) | 8/8 | 0/47 = 0% | 0/233 = 0% | 8/8 | 1,372.53 ms |
| 빠름 (+3) | 8/8 | 0/47 = 0% | 0/233 = 0% | 8/8 | 1,217.91 ms |
| 합계 | 16/16 | 0/94 = 0% | 0/466 = 0% | 16/16 | 1,289.60 ms |

Rust 파일 입력·정상 세션 종료: 16/16. CLI 시간은 프로세스 시작, 모델 로드 및 CPU 4스레드 추론을 포함한 단일 cold-path 측정의 중앙값이다. 속도 조건별 음성 길이도 달라 시간 차이를 엔진 개선율로 해석하지 않는다. WER과 CER은 각각 소문자 ASCII 영어 단어 및 공백 없는 문자열에 대한 Levenshtein 편집거리 합계/기준 길이(구두점과 대소문자 무시)다. 원문은 합성 전에 정했다. 실행 권한을 부여하지 않았으므로 **영어 의도 판정·실제 명령 수행 성공률이 아니다.**

이 시험은 단일 합성 음색·깨끗한 음성·Windows 한 환경에 한정된다. 발음 다양성, 자연발화, 소음, 실제 마이크, 장시간 스트리밍, macOS/Linux의 해당 16개 문장, TinyASR 영어 모델 및 Qwen 영어 정확도는 미검증이다. 기존 JFK 실제 음성 구절 확인 및 3 OS 설치 결과는 별도 [STT 이관 문서](stt-migration.ko.md) 범위로 유지한다. 영어 OpenAI 과업은 [별도 A/B 평가](openai-eval.ko.md)의 영어 기준 프롬프트로 로컬 recorder 12쌍을 확인했고 실제 API 비용·토큰·성공률은 여전히 미측정이다.

## English summary

On Windows AMD64, the pinned multilingual Whisper Base CPU model transcribed all 16 clean synthetic en-US inputs exactly after normalization: WER 0/94 words (0%), CER 0/466 letters (0%), 16/16 exact matches. Eight independent reference phrases were synthesized at two speaking rates with a single Windows SAPI voice. Median standalone CLI latency was 1,289.60 ms including model loading and inference. All 16 Rust WAV-ingress/session-close checks passed. This is a **limited synthetic file-input result**, not general English accuracy, action-success rate, live microphone performance, human-accent coverage, or OpenAI model evaluation. See [raw per-input results](stt-english.json), including WAV and model hashes. No audio, credentials, or private source is redistributed.

## Reproduce (Windows)

Requires Python 3.10+, Rust/Cargo, x64 MSVC/CMake, the installed Microsoft Zira Desktop English SAPI voice, and the pinned model/source downloaded explicitly by the existing setup tool. Use an x64 Developer PowerShell.

```powershell
cargo fetch --locked
python scripts/setup.py --backend sqlite --stt whisper --stt-model base --stt-download --demo --stt-demo
.\scripts\english_stt_fixtures.ps1 -Output "$PWD\target\english-fixtures"
python scripts/benchmark_stt_en.py --target-dir target --engine target/setup/sqlite/scene-stream.exe --fixtures target/english-fixtures --model base --output target/english-stt-new.json
```

Use fresh fixture/output paths. The benchmark verifies fixture hashes, WAV format, exact pinned model and installed executable receipt before inference, and reports all executed rows, including failures. It does not call an API, activate a microphone, or authorize any actions. The generator script and independent reference phrases are public; synthesized waveforms are regenerated locally rather than redistributed. Voice versions may differ across Windows installations, so compare fixture hashes and environment before comparing results.

No Rust production behavior, default configuration, Korean results or GPL companion files were changed.

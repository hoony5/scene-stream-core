# FS-39 — transcription-only Apple Speech / channel discovery (macOS 26+)

No Siri invocation, microphone capture, app launch, or transcript persistence. Install only the explicitly requested language asset; no network transcription fallback. The portable Rust engine consumes the same final text as Whisper.

```sh
mkdir -p target
swiftc -O -parse-as-library native/apple_speech/Transcribe.swift native/apple_speech/Stream.swift -o target/apple-transcribe
target/apple-transcribe ko --status
target/apple-transcribe ko --install  # explicit asset download, if missing
target/apple-transcribe en --install
python3 examples/voice_input.py --model /path/to/ggml-base.bin --lang ko \
  --apple-transcriber "$PWD/target/apple-transcribe" /path/to/16k-mono.wav
# Output JSONL {id,text}; if native input or decoding fails, use existing Whisper batch path.
```

Apple is opt-in for bounded explicit WAV batches (1–32, mono PCM16 16kHz, at most 60 seconds each). Existing resident Whisper requests, translation, contextual glossary, VAD and mobile paths are unchanged. The original file adapter remains unchanged; see FS-40 below for bounded live PCM partial transcripts. Apple runs only transcription without executing the text; the caller may pass final text to the existing semantic engine. No output is published until the complete native batch validates, so a failed batch does not duplicate transcripts. Model assets are managed by Apple.

```sh
swiftc -O native/apple_speech/Channels.swift -o target/channel-scan
target/channel-scan app.youtube https://www.youtube.com/ com.google.ios.youtube > target/channels.json
printf '%s\n' '유튜브 열어줘' 'open youtube in the app' | \
  target/release/scene-stream semantic /path/to/lexicon.db --channels target/channels.json
# runtime also accepts --channels with --lexicon.
```

The scanner checks registered bundle IDs and the OS HTTPS URL handler, not website reachability or whether a native app is usable on this machine. Supply real trust-reviewed bundle IDs for each known target and refresh the snapshot when registration changes; unknown targets are not guessed. The existing semantic grammar currently has YouTube as the supported service, and other registered targets require a matching semantic identity. Selections are advisory: even a positive scan does not grant execution. A user-specified channel that is unavailable yields a confirmation-required alternate, never an implicit action. Terminal is not an automatic fallback. If the operation is ambiguous, only operation candidates remain; no channel model choice.

## Observed Mac results (2026-12-21)

macOS 26.6.2 arm64, Whisper base multilingual, 4 threads, no custom glossary. `python3 examples/apple_speech_bench.py MODEL BINARY` and `SCENE_REVERSE=1` run both orders on six Korean and six English synthetic `say` utterances, converted once per run to the same WAV per backend. 24 utterance pairs (12 unique), 48 successful transcriptions. No human accuracy or microphone latency claim. Case, punctuation and whitespace excluded from character error rate; spoken number words versus digits still count as different. Apple measures from file open to final text, Whisper from file upload to final text with server startup measured separately. Neither includes sound playback duration. Apple first file latency may be slower; it is not a guaranteed win for cold one-shot usage. Sampled peak RSS is client process only; Apple uses system services and this is NOT full ASR system memory.

| Language | Backend | CER (both runs) | p50 range (ms) | sampled RSS range (MiB) |
|---|---|---:|---:|---:|
| ko | Apple | 4.76% | 95.40–97.21 | 18.38–18.47 |
| ko | Whisper base | 9.52% | 156.54–171.95 | 329.12–330.13 |
| en | Apple | 5.52% | 110.41–112.00 | 18.39–18.41 |
| en | Whisper base | 5.52% | 142.54–144.91 | 311.25–314.13 |

Observed actual Mac YouTube scan: app false for the supplied bundle ID, browser handler true; 6 bilingual repeated inputs, 600 requests per mode, 30 warmup. Without inventory: 200 ambiguous, p50 19.708us, p95 38.5us. With inventory: 600 selected browser, zero ambiguous, p50 18.521us, p95 31.25us. Zero execution requests in either mode. Browser→app reverse verified with controlled inventory, not by uninstalling the actual browser. Tests cover invalid/missing authority and preserve terminal/registered scene reads. Existing external-model behavior remains opt-in; no paid model calls were made in this benchmark.

## FS-40 — progressive PCM input, local evidence while speaking

```sh
# Rebuild both source files as shown above; ensure ko/en asset is installed.
python3 examples/voice_stream.py --backend apple --apple "$PWD/target/apple-transcribe" \
  --engine "$PWD/target/release/scene-stream" --lexicon /path/to/lexicon.db \
  --profile /path/to/context.db --model /path/to/ggml-base.bin --lang ko \
  --wav /path/to/16k-mono.wav
```

The WAV is replayed in real time, 20ms frames. Omit `--wav` to read explicit live PCM16 LE from stdin; e.g. an existing microphone/VAD capture adapter can supply this pipe. An operator can opt in to an actual AVFoundation audio device by identifying its index and running `ffmpeg -f avfoundation -i ":$MIC_INDEX" -t 9.9 -ar 16000 -ac 1 -f s16le - | python3 examples/voice_stream.py ...` (omit `--wav`, replace `...` with the explicit parameters above). This example needs microphone permission and does not start recording by itself. EOF ends the utterance; no implicit microphone/device selection, no new live VAD or continuous session ownership. The current process has a 10-second hard input bound and explicitly fails on overflow. Transcripts are output only; the process does not execute commands. Use `--channels` with a verified inventory and optionally `--decision-model` for eligible final ambiguity; none during previews. `--backend whisper` is the quality-conservative default; `--backend apple` opts in to Apple streaming; `--backend auto` tries Apple first and falls back to Whisper on adapter failure, not on guessed correctness. Fallback cancels old provisional state before retry, without a second final publication. The existing file batch path and resident Whisper path remain usable.

Partial events contain revisioned `observed_delta` for explicit 5W1H evidence, `axis_delta` for repeat-stable existing semantic evidence, `unobserved_axes` and `decision=listen`. A slot may be provisional or incomplete, not a validated command parameter. Null delta retracts previous evidence. Parsing runs concurrently with input/ASR; six independent slots are reduced from one shared lexical scan instead of launching six model workers or OS threads for microsecond work. Final event is revalidated using the contextual router; ready means existing typed semantic request, not execution. Missing/conflicting/ambiguous results remain clarification/advice. EOF is not automatically decided by lexical completeness.

### Actual Mac paired real-time replay (FS-40)

`python3 examples/voice_stream_bench.py ENGINE LEXICON APPLE_BINARY MODEL` and `SCENE_HOLDOUT=1` produce six pairs each: six Korean and six English unique synthetic `say` utterances, 24 successful transcriptions per round; repeated the 12 pairs on final source (48 successful progressive/Whisper transcriptions across both rounds, 12 unique utterances). Table below is final-source round. Same 16k PCM bytes, 20ms pacing, alternating backend order, Whisper base multilingual four threads, 400ms cumulative previews, no glossary and no model worker. First partial/axis latency is relative to beginning of paced input, endpoint time relative to EOF; startup excluded from those metrics. No real microphone or human accuracy claim.

| Metric (median unless peak noted) | ko Apple | ko Whisper | en Apple | en Whisper |
|---|---:|---:|---:|---:|
| First partial ms | 1106.94 | 547.06 | 1105.20 | 551.16 |
| First observed axis ms (only produced) | 1111.27 | 1348.16 | 1105.75 | 551.21 |
| EOF → final ms | 36.54 | 210.60 | 63.55 | 171.96 |
| Raw CER | 15.29% | 7.06% | 12.21% | 62.21% |
| Sampled client peak RSS MiB | 18.66 | 334.09 | 18.64 | 332.03 |
| Observed axis before EOF | 5/6 | 5/6 | 5/6 | 5/6 |

English Whisper CER includes a severe actual hallucination on one Alex TTS fixture (insertions can produce CER >100%); on the three untouched English holdout fixtures Apple 10.34%, Whisper 9.20%. Korean raw CER includes Latin `YouTube` vs spoken `유튜브`; secondary normalization of that *single already registered semantic alias* gives 7.06% for both. Raw CER remains reported. Related OS speech-service processes observed separately: peaks 100.06 MiB Apple trials and 37.47 MiB Whisper trials; not attributable total, not summed with client RSS as a verified total. First partial Apple ~1.1s vs Whisper ~0.55s; Apple wins endpoint latency and client footprint, not universal responsiveness or quality. No model calls in either run. Accuracy-focused Apple volatile-only mode was also tried on first six pairs: no partial before EOF (0/6), Korean 19.51% CER and English 15.29%; dropping fast reporting did not meet real-time goal, so discarded. Default remains Whisper, progressive Apple is selectable only.

Before/after contextual preview (1000 requests each + 30 warmups on a mixed fixed Korean/English prefix corpus, same Mac): previous p50 15.042us / p95 22.084us, final p50 20.000us / p95 27.709us with shared token spans (sampled Rust RSS peaks 4752/4944 KiB). Previous explicit early-axis output none; new early prefixes yielded 500 non-null axis delta items, no extra model calls. Additional evidence costs microseconds, not six models. The final code also reuses validated full lexical token spans. Existing final registered read authorization unchanged. A controlled local advisor worker test verified zero calls for all partials and exact finals, and one call only for a genuinely ambiguous final after channel narrowing. This is a gate test, not paid-model inference evidence.

Independent expected-axis scoring on the same recorded final-source ASR output (25 required fields per language, six cases): the speech-only word-final comma normalization improves ko Whisper 6→16/25 and en Apple 15→21/25; ko Apple remains 12/25, en Whisper 21/25. All required fields correct: ko Apple 3/6, Whisper 4/6; en both 5/6. These are matched semantic fields, not proof of human speech accuracy or whether a default was explicitly observed. The original transcript text remains unchanged; normalize only word-final commas followed by whitespace/end for the speech parser. Numeric punctuation, connectors and negation are preserved; six adverse inputs stayed non-executable and the intended read with final comma resolved. No relaxation to the non-speech router.

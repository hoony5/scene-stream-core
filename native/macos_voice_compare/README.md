# FS-29 live comparison (macOS diagnostic)

Build/install: bash native/macos_voice_compare/build.sh --install.
Open: open "$HOME/Library/Application Support/SceneStreamVoiceCompare/SceneVoiceCompare.app".
The installed signed app and cloned model/dictionary are in its own application-data directory (no Desktop access prompt). User microphone permission is still required. The app loads the model while the microphone is stopped.

1. Wait until the resident model is ready, click 비교 시작, allow microphone permission if asked. Siri is launched normally; after its orb shows, speak or play an external speaker. The first trial must not use iMac's own speakers (the existing Siri test reported no speech).
2. Both engines listen to the same acoustic stimulus but their actual PCM and preprocessing are not necessarily equal. The app displays Scene's first partial, VAD delay, endpoint-to-final time and final text/route only; no actions execute. Siri shows public ASR log receipt timings, not a private token or transcript. A missing log is unknown, a failure is never a successful response. RSS is the diagnostic app's maximum RSS, not a comparable Siri total. Do not rank engines with these fields alone.
3. The microphone stops at endpoint, failure, or trial timeout. Close the app to stop the observer. No raw PCM/transcript is saved. Only local outcome/timing JSONL is appended to the app-data directory's siri-live-metrics.jsonl when both sides finish; no automatic upload or model training. If permission is denied, grant via System Settings → Privacy & Security → Microphone. No always-on listener.

State pattern:
- Ready → Armed (explicit user action, user permission and resident model).
- Armed → Listening (20 ms RMS >= 0.012); 100 ms bounded pre-roll; 5 seconds without onset → Failed.
- Listening → Preview (FS-28 single-flight, latest cumulative PCM; partial is display only).
- Listening → Ending (30 consecutive quiet frames / 600 ms, or manual endpoint). Separate last-voice-to-final from endpoint-to-final; heuristic, not acoustic ground truth.
- Ending → Final or Failed; abort preview, wait for acknowledgement, whole utterance decode, resolve only; no execution.
- Invalid/overflow/capture error/cancel → Failed; 10-second bound, no silent truncation. Siri observer starts independently; timeout/missing events explicitly unknown.

Next: collect paired live human utterances, establish independently labeled endpoints and transcripts, then compare VAD thresholds, preview cadence, audio model, semantic resolution, cold/warm, memory and false acceptance. Keep only changes that improve paired latency without reducing accuracy. Never optimize to a Siri failure timeout. Rattle proof is not claimed.

## Command state pattern after transcription

Capture (Armed / Listening / Ending / Failed) → recognition (PreviewChanged / Final / Failed) → deterministic intent resolution (IO / Action → operation → target → typed parameters) → validation (Resolved / MissingSlot / Ambiguous / Invalid / Denied) → either direct dispatch or bounded model advisory → execution result/diff verification. Preview may prebind candidates but must not execute. Final transcript revisions invalidate candidates derived from older revisions. Only bounded ambiguous combinations may use the local model as an advisory; missing information requires clarification; a model cannot override a denied capability. Execution and verification are not enabled in this diagnostic. Persist only bounded performance observations, not spoken text, for future optimization; a newly observed input does not automatically justify a new rule.

## FS-36 diagnostic corrections
Two observed live trials reached partial text but failed before any final decode (22 preview decodes each). Prior metrics did not record failure cause, so the exact historical endpoint is unknown; a sustained-RMS fixture reproduces the capacity failure. The live trial now estimates ambient noise during the first 200 ms (wait before speaking), updates the displayed partial text, reports endpoint source and explicit errors, and returns a clearly incomplete prefix if the 10 s cap is reached, without intent routing. Select **Scene 단독** for isolated ASR/VAD; uncheck **Siri 완료 시 Scene 종료** for an independent paired VAD test. The default assisted paired mode uses the observed Siri completion log as an external endpoint and is not an independent VAD benchmark. Siri itself may play audio into the microphone; System Settings → Siri → Responses → Prefer Silent Responses and Always Show Request can help the operator independently view the actual Siri transcript. Those settings are user controlled. No transcripts/raw microphone data are persisted. Fixture `--fixture DB MODEL PCM --calibrate --endpoint-ms=2500` can exercise external endpoint logic without posing as a Siri run.

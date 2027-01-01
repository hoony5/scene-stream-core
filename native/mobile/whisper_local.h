#pragma once
#include <stddef.h>
#ifdef __cplusplus
extern "C" {
#endif
/* Single-owner context; caller serializes calls and supplies explicit 16 kHz mono PCM.
   Caller owns prompt (selected dictionary), output storage, and device microphone permission. */
void *scene_asr_open(const char *model_path);
void scene_asr_close(void *ctx);
/* 0 success; 1 no speech (constant PCM); negative: invalid input/inference failure/insufficient output.
   No partial transcript on failure. */
int scene_asr_transcribe(void *ctx, const float *pcm, size_t count,
                         const char *language, const char *prompt,
                         char *out, size_t capacity);
/* Optional timing-only diagnostic; no PCM or transcript stored. -1 means absent. */
typedef struct SceneAsrTrace {
    double validate_ms, inference_ms, extract_ms, first_segment_ms, cpu_ms;
    unsigned segments;
} SceneAsrTrace;
int scene_asr_transcribe_traced(void *ctx, const float *pcm, size_t count,
                                const char *language, const char *prompt,
                                char *out, size_t capacity, SceneAsrTrace *trace);
/* Preview only. Bounded shorter acoustic context when the whole input fits; never dispatch.
   Abort callback runs during inference; must be thread-safe, nonblocking and not reenter. */
typedef int (*SceneAsrAbort)(void *user);
int scene_asr_preview(void *ctx, const float *pcm, size_t count, const char *language,
                      const char *prompt, char *out, size_t capacity, SceneAsrTrace *trace,
                      SceneAsrAbort abort, void *user);
#ifdef __cplusplus
}
#endif

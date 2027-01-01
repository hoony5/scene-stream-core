#pragma once
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
typedef struct SceneMobile SceneMobile;
typedef struct { uint32_t kind, reserved; uint64_t arg; } SceneMobileCall;
typedef int32_t (*SceneMobileCallback)(void *userdata,uint32_t kind,uint64_t arg);
/* Single owner. Caller owns valid storage/lifetime; no concurrent call or callback reentry.
   Call status: 0=resolved/invoked, 1=abstained, negative=invalid/error. */
SceneMobile *scene_mobile_open(const uint8_t *path,size_t len);
void scene_mobile_close(SceneMobile *handle);
int32_t scene_mobile_resolve(const SceneMobile *handle,const uint8_t *text,size_t len,SceneMobileCall *out);
int32_t scene_mobile_invoke(const SceneMobile *handle,const uint8_t *text,size_t len,SceneMobileCallback cb,void *userdata,int32_t *result);
int32_t scene_mobile_glossary(const SceneMobile *handle,const uint8_t *lang,size_t lang_len,const uint8_t *context,size_t context_len,uint8_t *out,size_t capacity);
/* Speech state machine: explicit utterance boundaries, 20 ms chunks at 16 kHz.
   Single owner, one outstanding decode. Caller serializes and owns scratch/worker. */
typedef struct SceneSpeech SceneSpeech;
typedef struct { uint64_t ticket; size_t samples; uint32_t final_text; } SceneSpeechJob;
SceneSpeech *scene_speech_open(void);
void scene_speech_close(SceneSpeech *handle);
int32_t scene_speech_begin(SceneSpeech *handle);
int32_t scene_speech_push(SceneSpeech *handle,const float *pcm,size_t n);
int32_t scene_speech_end(SceneSpeech *handle);
void scene_speech_cancel(SceneSpeech *handle);
int32_t scene_speech_take(SceneSpeech *handle,float *scratch,size_t n,SceneSpeechJob *job);
int32_t scene_speech_complete(SceneSpeech *handle,uint64_t ticket,const uint8_t *text,size_t n);
#ifdef __cplusplus
}
#endif

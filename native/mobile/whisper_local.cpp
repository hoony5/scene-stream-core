#include "whisper_local.h"
#include <whisper.h>
#include <ggml-backend.h>
#include <mutex>
#include <cstring>
#include <cmath>
#include <chrono>
#include <ctime>

using AsrClock = std::chrono::steady_clock;
static double elapsed(AsrClock::time_point start) {
    return std::chrono::duration<double, std::milli>(AsrClock::now() - start).count();
}
struct AbortHook { SceneAsrAbort fn; void *user; };
static bool should_abort(void *data) { auto &h=*static_cast<AbortHook *>(data); return h.fn(h.user)!=0; }
struct SegmentTrace { SceneAsrTrace *trace; AsrClock::time_point start; };
static void segment_ready(whisper_context *, whisper_state *, int n, void *user) {
    auto &s = *static_cast<SegmentTrace *>(user);
    if (s.trace->first_segment_ms < 0) s.trace->first_segment_ms = elapsed(s.start);
    if (n > 0) s.trace->segments += static_cast<unsigned>(n);
}

void *scene_asr_open(const char *path) {
    if (!path || !*path) return nullptr;
    static std::once_flag backend;
    std::call_once(backend, [] { ggml_backend_load_all(); });
    if (ggml_backend_dev_count() == 0) return nullptr;
    return whisper_init_from_file_with_params(path, whisper_context_default_params());
}
void scene_asr_close(void *ctx) {
    if (ctx) whisper_free(static_cast<whisper_context *>(ctx));
}
static int transcribe(void *opaque, const float *pcm, size_t count,
                         const char *language, const char *prompt,
                         char *out, size_t capacity, SceneAsrTrace *trace, bool preview, SceneAsrAbort abort, void *user) {
    if (trace) *trace = {-1, -1, -1, -1, -1, 0};
    auto begin = trace ? AsrClock::now() : AsrClock::time_point{};
    if (!out || capacity == 0) return -1;
    out[0] = 0;
    if (!opaque || !pcm || count == 0 || count > 960000 || !language ||
        (std::strcmp(language,"ko") && std::strcmp(language,"en")) ||
        (prompt && std::strlen(prompt) > 256) || capacity > 4097) return -1;
    bool constant = true;
    for (size_t i=0;i<count;i++) {
        if (!std::isfinite(pcm[i]) || pcm[i]<-1 || pcm[i]>1) return -1;
        if (pcm[i] != pcm[0]) constant = false;
    }
    if (trace) trace->validate_ms = elapsed(begin);
    if (constant) return 1; // no decode; validated samples, including DC.
    auto *ctx = static_cast<whisper_context *>(opaque);
    auto p = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
    p.language = language;
    p.n_threads = 4;
    p.no_context = true;
    p.no_timestamps = true;
    p.print_progress = false;
    p.print_realtime = false;
    p.print_timestamps = false;
    p.initial_prompt = prompt && *prompt ? prompt : nullptr;
    AbortHook hook{abort,user};
    if (preview) {
        if (count <= 81920 && whisper_n_audio_ctx(ctx) >= 256) p.audio_ctx = 256;
        p.temperature_inc = 0; // preview never pays for fallback retries; final is unchanged
        p.max_tokens = 32;
        if (abort) { p.abort_callback=should_abort; p.abort_callback_user_data=&hook; }
    }
    SegmentTrace segments{trace, trace ? AsrClock::now() : AsrClock::time_point{}};
    if (trace) {
        p.new_segment_callback = segment_ready;
        p.new_segment_callback_user_data = &segments;
    }
    const auto cpu_start = trace ? std::clock() : static_cast<std::clock_t>(-1);
    const int status = whisper_full(ctx,p,pcm,static_cast<int>(count));
    if (trace) {
        trace->inference_ms = elapsed(segments.start);
        const auto cpu_end = std::clock();
        if (cpu_start != static_cast<std::clock_t>(-1) && cpu_end >= cpu_start)
            trace->cpu_ms = 1000.0 * (cpu_end - cpu_start) / CLOCKS_PER_SEC;
    }
    if (status != 0) return -2;
    auto extract_start = trace ? AsrClock::now() : AsrClock::time_point{};
    size_t offset=0;
    for (int i=0;i<whisper_full_n_segments(ctx);i++) {
        const char *s=whisper_full_get_segment_text(ctx,i);
        if (!s || std::strlen(s)>=capacity-offset) {out[0]=0;return -3;}
        size_t n=std::strlen(s);std::memcpy(out+offset,s,n);offset+=n;
    }
    out[offset]=0;
    if (trace) trace->extract_ms = elapsed(extract_start);
    return offset?0:-2;
}

int scene_asr_transcribe(void *ctx, const float *pcm, size_t count, const char *language,
                         const char *prompt, char *out, size_t capacity) {
    return transcribe(ctx, pcm, count, language, prompt, out, capacity, nullptr, false, nullptr, nullptr);
}

int scene_asr_transcribe_traced(void *ctx, const float *pcm, size_t count, const char *language,
                                const char *prompt, char *out, size_t capacity, SceneAsrTrace *trace) {
    return transcribe(ctx, pcm, count, language, prompt, out, capacity, trace, false, nullptr, nullptr);
}
int scene_asr_preview(void *ctx, const float *pcm, size_t count, const char *language,
                      const char *prompt, char *out, size_t capacity, SceneAsrTrace *trace, SceneAsrAbort abort, void *user) {
    return transcribe(ctx, pcm, count, language, prompt, out, capacity, trace, true, abort, user);
}

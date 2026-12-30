// FS-74: bounded PCM worker; the Rust parent owns deadline, cancellation and intent.
#define NOMINMAX
#include <windows.h>
#include <fcntl.h>
#include <io.h>
#include <audiocpp.h>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <memory>
#include <stdexcept>
#include <string>
#include <vector>

static std::string utf8(const wchar_t* value) {
    const int n = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, value, -1, nullptr, 0, nullptr, nullptr);
    if (n <= 0) throw std::runtime_error("invalid path encoding");
    std::string s(n, '\0');
    if (!WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, value, -1, s.data(), n, nullptr, nullptr))
        throw std::runtime_error("invalid path encoding");
    s.pop_back();
    return s;
}
static void check(audiocpp_status status) {
    if (status != AUDIOCPP_OK) throw std::runtime_error(audiocpp_last_error());
}
template<typename T, void (*Free)(T*)>
using Handle = std::unique_ptr<T, decltype(Free)>;

int wmain(int argc, wchar_t** argv) try {
    if (argc != 4) throw std::runtime_error("audio worker ASR|VAD ABS_MODEL ko|en");
    const auto task = utf8(argv[1]), model_path = utf8(argv[2]), lang = utf8(argv[3]);
    if ((task != "asr" && task != "vad") || (lang != "ko" && lang != "en"))
        throw std::runtime_error("invalid task or language");
    if (audiocpp_abi_version() != 0x00000700 || std::strcmp(audiocpp_build_version(), "0.9.9") != 0)
        throw std::runtime_error("unapproved audio.cpp ABI or version");
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    // At most 10 seconds of mono PCM16 at 16 kHz (FS-55). Reject extra bytes.
    std::vector<unsigned char> bytes(320001);
    const auto n = std::fread(bytes.data(), 1, bytes.size(), stdin);
    if (std::ferror(stdin) || n == 0 || n > 320000 || n % 2)
        throw std::runtime_error("invalid or oversized PCM");
    std::vector<float> pcm(n / 2);
    for (size_t i = 0; i < pcm.size(); ++i) {
        const unsigned u = unsigned(bytes[2*i]) | (unsigned(bytes[2*i+1]) << 8);
        const int sample = u < 32768 ? int(u) : int(u) - 65536;
        pcm[i] = float(sample) / 32768.0f;
    }
    audiocpp_registry* registry = nullptr;
    check(audiocpp_registry_create(nullptr, &registry));
    Handle<audiocpp_registry, audiocpp_registry_free> r(registry, audiocpp_registry_free);
    audiocpp_model_config config{task == "asr" ? "qwen3_asr" : "silero_vad", nullptr, nullptr, nullptr};
    audiocpp_model* model = nullptr;
    check(audiocpp_model_load(r.get(), model_path.c_str(), &config, nullptr, &model));
    Handle<audiocpp_model, audiocpp_model_free> m(model, audiocpp_model_free);
    audiocpp_backend_config backend{"cpu", 0, task == "asr" ? 4 : 1};
    // Dispatch a bounded graph-arena profile only for the evaluated 0.6B Q8
    // package shape. Name/size route tuning, not artifact authorization; the
    // caller must still approve the model. Other checkpoints retain upstream
    // settings. No precision change, transcript limit change, or retry.
    Handle<audiocpp_options, audiocpp_options_free> options(nullptr, audiocpp_options_free);
    const std::filesystem::path path(argv[2]);
    std::error_code size_error;
    if (task == "asr" && path.filename() == L"qwen3-asr-0.6b-q8_0.gguf" &&
        std::filesystem::file_size(path, size_error) == 1151279968ULL && !size_error) {
        options.reset(audiocpp_options_create());
        if (!options) throw std::runtime_error("options allocation failed");
        check(audiocpp_options_set(options.get(), "qwen3_asr.audio_encoder_graph_arena_mb", "64"));
        check(audiocpp_options_set(options.get(), "qwen3_asr.text_decoder_prefill_graph_arena_mb", "64"));
        check(audiocpp_options_set(options.get(), "qwen3_asr.text_decoder_decode_graph_arena_mb", "64"));
    }
    audiocpp_session* session = nullptr;
    check(audiocpp_session_create(m.get(), task.c_str(), "offline", &backend, options.get(), &session));
    Handle<audiocpp_session, audiocpp_session_free> s(session, audiocpp_session_free);
    Handle<audiocpp_request, audiocpp_request_free> q(audiocpp_request_create(), audiocpp_request_free);
    if (!q) throw std::runtime_error("request allocation failed");
    check(audiocpp_request_set_audio(q.get(), pcm.data(), pcm.size(), 16000, 1));
    if (task == "asr") check(audiocpp_request_set_text_language(q.get(), lang == "ko" ? "Korean" : "English"));
    audiocpp_result* result = nullptr;
    check(audiocpp_session_run(s.get(), q.get(), &result));
    Handle<audiocpp_result, audiocpp_result_free> out(result, audiocpp_result_free);
    if (task == "asr") {
        const char* text = nullptr;
        check(audiocpp_result_text(out.get(), &text, nullptr));
        if (!text || std::strlen(text) > 4096) throw std::runtime_error("transcript bound");
        std::fputs(text, stdout);
    } else {
        for (size_t i = 0; i < audiocpp_result_segment_count(out.get()); ++i) {
            int64_t start, end;
            check(audiocpp_result_segment(out.get(), i, &start, &end, nullptr, nullptr));
            if (start < 0 || end < start || size_t(end) > pcm.size()) throw std::runtime_error("invalid VAD segment");
            std::printf("%lld %lld\n", static_cast<long long>(start), static_cast<long long>(end));
        }
    }
    return std::ferror(stdout) ? 2 : 0;
} catch (const std::exception& error) {
    std::fprintf(stderr, "%s\n", error.what());
    return 1;
}

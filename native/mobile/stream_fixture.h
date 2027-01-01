#pragma once
#include <vector>
#include <string>
struct SceneMobile;
// Paces an explicit PCM fixture as capture input; not physical microphone access.
std::string scene_stream_fixture(SceneMobile *bridge,void *asr,const std::vector<float>& samples,const char* prompt);

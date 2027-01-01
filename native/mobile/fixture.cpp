#include "fixture.h"
#include "stream_fixture.h"
#include "scene_mobile.h"
#include "whisper_local.h"
#include <chrono>
#include <cmath>
#include <fstream>
#include <memory>
#include <stdexcept>
#include <sstream>
#include <vector>
#include <cstring>
#include <algorithm>

using Clock=std::chrono::steady_clock;
static const uint8_t *b(const char *s){return reinterpret_cast<const uint8_t*>(s);}
static void require(bool ok,const char *what){if(!ok)throw std::runtime_error(what);}
static int32_t callback(void *user,uint32_t kind,uint64_t arg){
    auto &count=*static_cast<unsigned*>(user);++count;
    if(kind==1)return 99;
    if(kind==2 && arg==42)return 42;
    if(kind==3 && arg==17)return 17;
    return -100;
}
std::string scene_fixture(const char *dict,const char *model,const char *pcm){
    try{
        std::unique_ptr<SceneMobile,decltype(&scene_mobile_close)> bridge(scene_mobile_open(b(dict),std::strlen(dict)),scene_mobile_close);
        require(bool(bridge),"dictionary");
        SceneMobileCall call{};
        unsigned calls=0;int32_t result=0;
        for(const char *text:{"객체 42 조회","read node 42","read changes since 17","화면 상태 조회"}){
            require(scene_mobile_invoke(bridge.get(),b(text),std::strlen(text),callback,&calls,&result)==0,"direct invoke");
            require(result==42||result==17||result==99,"callback result");
        }
        for(const char *text:{"open youtube","객체 42 삭제","delete node 42"}){
            require(scene_mobile_invoke(bridge.get(),b(text),std::strlen(text),callback,&calls,&result)==1,"abstain");
            require(result==0,"cleared result");
        }
        require(calls==4,"callback count");
        std::ifstream file(pcm,std::ios::binary|std::ios::ate);
        require(bool(file),"PCM file");
        auto bytes=file.tellg();
        require(bytes>0 && bytes<=960000*4 && bytes%4==0,"PCM bytes");
        std::vector<float> samples(static_cast<size_t>(bytes)/4);
        file.seekg(0);file.read(reinterpret_cast<char*>(samples.data()),bytes);
        require(bool(file),"PCM read");
        auto start=Clock::now();
        std::unique_ptr<void,decltype(&scene_asr_close)> asr(scene_asr_open(model),scene_asr_close);
        require(bool(asr),"ASR load");
        const double load_ms=std::chrono::duration<double,std::milli>(Clock::now()-start).count();
        uint8_t hint[257];char text[4097];
        std::vector<double> times;
        std::ostringstream trace_rows;
        unsigned speech=0,blank=0;
        const std::vector<float> silence(16000,0);
        for(int i=0;i<12;i++){
            const char* ctx=i%3==0?"scene":i%3==1?"youtube":"unknown";
            require(scene_mobile_glossary(bridge.get(),b("ko"),2,b(ctx),std::strlen(ctx),hint,sizeof hint)==0,"glossary");
            if(i%3==2)require(hint[0]==0,"clear prompt");
            const bool quiet=i%4==3;
            const auto &audio=quiet?silence:samples;
            auto t=Clock::now();
            SceneAsrTrace trace{};
            int rc=scene_asr_transcribe_traced(asr.get(),audio.data(),audio.size(),"ko",reinterpret_cast<const char*>(hint),text,sizeof text,&trace);
            times.push_back(std::chrono::duration<double,std::milli>(Clock::now()-t).count());
            double route_ms=-1;
            if(quiet){require(rc==1&&text[0]==0&&trace.inference_ms<0&&trace.segments==0,"silence");blank++;}
            else{
                require(rc==0,"decode");
                auto route_start=Clock::now();
                require(scene_mobile_resolve(bridge.get(),b(text),std::strlen(text),&call)==0&&call.kind==1,"speech route");
                route_ms=std::chrono::duration<double,std::milli>(Clock::now()-route_start).count();
                require(trace.inference_ms>=0&&trace.first_segment_ms>=0&&trace.first_segment_ms<=trace.inference_ms&&trace.segments>0,"segment timings");
                speech++;
            }
            if(i)trace_rows<<",";
            trace_rows<<"{\"i\":"<<i<<",\"state\":\""<<(quiet?"no_speech":"resolved")<<"\",\"audio_ms\":"<<audio.size()/16.0
                <<",\"validate_ms\":"<<trace.validate_ms<<",\"inference_ms\":"<<trace.inference_ms<<",\"first_segment_ms\":"<<trace.first_segment_ms
                <<",\"extract_ms\":"<<trace.extract_ms<<",\"cpu_ms\":"<<trace.cpu_ms<<",\"segments\":"<<trace.segments<<",\"route_ms\":"<<route_ms<<",\"total_ms\":"<<times.back()<<"}";
        }
        require(scene_mobile_glossary(bridge.get(),b("ko"),2,b("scene"),5,hint,sizeof hint)==0,"stream glossary");
        const auto stream=scene_stream_fixture(bridge.get(),asr.get(),samples,reinterpret_cast<const char*>(hint));
        std::sort(times.begin(),times.end());
        std::ostringstream report;
        report<<"{\"status\":\"pass\",\"callback_calls\":"<<calls<<",\"speech\":"<<speech<<",\"silence\":"<<blank<<",\"model_loads\":1,\"load_ms\":"<<load_ms<<",\"p50_ms\":"<<(times[5]+times[6])/2<<",\"p95_ms\":"<<times.back()<<",\"trace\":["<<trace_rows.str()<<"],\"stream\":"<<stream<<"}";
        return report.str();
    }catch(const std::exception &e){
        // Fixed error strings above only, no audio/transcript/path in result.
        return std::string("{\"status\":\"fail\",\"reason\":\"")+e.what()+"\"}";
    }
}

#include "stream_fixture.h"
#include "scene_mobile.h"
#include "whisper_local.h"
#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstring>
#include <memory>
#include <mutex>
#include <sstream>
#include <stdexcept>
#include <thread>
using Clock=std::chrono::steady_clock;
static double delta(Clock::time_point a,Clock::time_point b){return std::chrono::duration<double,std::milli>(b-a).count();}
std::string scene_stream_fixture(SceneMobile *bridge,void *asr,const std::vector<float>& samples,const char* prompt){
    std::unique_ptr<SceneSpeech,decltype(&scene_speech_close)> stream(scene_speech_open(),scene_speech_close);
    if(!stream||scene_speech_begin(stream.get())||samples.empty()||samples.size()>160000)throw std::runtime_error("stream begin");
    std::vector<float> scratch(160000);
    std::mutex mutex;std::condition_variable cv;
    bool dirty=true,ended=false,done=false,failed=false;
    std::atomic<bool> abort_preview{false};
    auto abort=[](void* p)->int{return static_cast<std::atomic<bool>*>(p)->load(std::memory_order_relaxed)?1:0;};
    unsigned previews=0,preview_jobs=0,finals=0;
    double first_preview=-1,final_delay=-1;
    const auto start=Clock::now();Clock::time_point endpoint;
    std::thread worker([&]{
        std::unique_lock<std::mutex> lock(mutex);
        for(;;){
            cv.wait(lock,[&]{return dirty||done;});if(done)return;dirty=false;
            SceneSpeechJob job{};int take=scene_speech_take(stream.get(),scratch.data(),scratch.size(),&job);
            if(take==1)continue;
            if(take!=0){failed=done=true;cv.notify_all();return;}
            if(job.final_text){++finals;if(!ended||job.samples!=samples.size()||!std::equal(samples.begin(),samples.end(),scratch.begin())){failed=done=true;cv.notify_all();return;}}
            else {++preview_jobs;abort_preview.store(false,std::memory_order_relaxed);}
            lock.unlock();char text[4097]{};SceneAsrTrace trace{};
            int rc=job.final_text?scene_asr_transcribe_traced(asr,scratch.data(),job.samples,"ko",prompt,text,sizeof text,&trace):scene_asr_preview(asr,scratch.data(),job.samples,"ko",prompt,text,sizeof text,&trace,abort,&abort_preview);
            lock.lock();int event=scene_speech_complete(stream.get(),job.ticket,rc==0?reinterpret_cast<const uint8_t*>(text):nullptr,rc==0?std::strlen(text):0);
            if(event==2){++previews;if(first_preview<0)first_preview=delta(start,Clock::now());}
            if(job.final_text){SceneMobileCall call{};final_delay=delta(endpoint,Clock::now());failed=event!=3||rc!=0||scene_mobile_resolve(bridge,reinterpret_cast<const uint8_t*>(text),std::strlen(text),&call)!=0||call.kind!=1;done=true;cv.notify_all();return;}
            if(event<0){failed=done=true;cv.notify_all();return;}
            // A completion may make an endpoint or newest accumulated audio eligible.
            dirty=true;
        }
    });
    for(size_t pos=0;pos<samples.size();){
        size_t n=std::min<size_t>(320,samples.size()-pos);pos+=n;
        std::this_thread::sleep_until(start+std::chrono::microseconds(pos*1000000/16000));
        std::lock_guard<std::mutex> lock(mutex);if(done)break;
        if(scene_speech_push(stream.get(),samples.data()+pos-n,n)!=0){failed=done=true;abort_preview.store(true,std::memory_order_relaxed);cv.notify_all();break;}
        dirty=true;cv.notify_one();
    }
    {std::lock_guard<std::mutex> lock(mutex);if(!done){endpoint=Clock::now();ended=true;abort_preview.store(true,std::memory_order_relaxed);if(scene_speech_end(stream.get())!=0)failed=done=true;dirty=true;cv.notify_all();}}
    worker.join();
    if(failed||finals!=1)throw std::runtime_error("stream final");
    std::ostringstream out;out<<"{\"preview_jobs\":"<<preview_jobs<<",\"preview_updates\":"<<previews<<",\"first_preview_ms\":"<<first_preview<<",\"endpoint_final_ms\":"<<final_delay<<",\"finals\":"<<finals<<"}";return out.str();
}

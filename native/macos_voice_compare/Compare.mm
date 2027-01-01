#import <Cocoa/Cocoa.h>
#import <AVFoundation/AVFoundation.h>
#include "scene_mobile.h"
#include "whisper_local.h"
#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <cstring>
#include <functional>
#include <fstream>
#include <iostream>
#include <mutex>
#include <thread>
#include <vector>
#include <sys/resource.h>
using Clock=std::chrono::steady_clock;
using Event=std::function<void(const char*,double,double,const std::string&)>;
static double ms(Clock::time_point a){return std::chrono::duration<double,std::milli>(Clock::now()-a).count();}
class Trial {
    enum State {Ready, Armed, Listening, Ending, Terminal};
    SceneSpeech* stream=scene_speech_open();
    SceneMobile* router=nullptr;
    void* asr=nullptr;
    std::mutex mu;
    std::condition_variable cv;
    std::thread worker;
    State state=Ready;
    bool dirty=false, quit=false;
    std::atomic<bool> abort{false};
    Event emit;
    std::array<float,320> frame{};
    std::array<std::array<float,320>,5> pre{};
    size_t filled=0, preCount=0, prePos=0, waited=0, count=0, quiet=0, calibration=0, voicedFrames=0;
    double noiseRms=0, startRms=0.012, endRms=0.009, peakRms=0;
    bool incomplete=false;
    std::string endpointCause;
    bool preview=false;
    uint64_t generation=0;
    Clock::time_point onset, lastVoice, endpoint;
    std::vector<float> scratch=std::vector<float>(160000);
    uint8_t hint[257]{};
    void fail(const char* reason) {
        if(state==Terminal||state==Ready)return;
        scene_speech_cancel(stream); abort=true; state=Terminal; dirty=true;cv.notify_one();
        emit("failed",-1,-1,reason);
    }
    bool push(const float* data) {
        if(scene_speech_push(stream,data,320)){fail("PCM capacity/input");return false;}
        ++count;dirty=true;cv.notify_one();return true;
    }
    void finish(const char* reason) {
        if(state!=Listening)return;
        endpoint=Clock::now(); endpointCause=reason;
        incomplete=endpointCause=="capacity";
        if(scene_speech_end(stream)){fail("end rejected");return;}
        state=Ending; abort=true;dirty=true;cv.notify_one();
        emit("capture_stats",count*20,voicedFrames*20,"");
        emit("peak_rms",peakRms,0,"");
        emit("endpoint",ms(onset),ms(lastVoice),endpointCause);
    }
    void acceptFrame() {
        double power=0;for(float v:frame)power+=v*v;
        double rms=std::sqrt(power/320);
        // In a live trial the user is told to wait for Siri, so the first 200 ms estimates room noise.
        // Fixture mode can select the same calibration explicitly; never assume the first speech is noise.
        if(state==Armed && calibration<10) {
            noiseRms+=rms/10; ++calibration; ++waited;
            pre[prePos]=frame;prePos=(prePos+1)%pre.size();preCount=std::min(preCount+1,pre.size());
            if(calibration==10){
                startRms=std::max(0.012,noiseRms*3.0);endRms=std::max(0.009,noiseRms*1.8);
                emit("vad_threshold",startRms,endRms,"");
            }
            return;
        }
        bool voiced=rms>=(state==Armed?startRms:endRms);
        if(state==Armed) {
            if(!voiced) {
                pre[prePos]=frame;prePos=(prePos+1)%pre.size();preCount=std::min(preCount+1,pre.size());
                if(++waited>=250)fail("no speech in 5s");
                return;
            }
            onset=lastVoice=Clock::now(); state=Listening;
            emit("onset",0,0,"");peakRms=rms;
            size_t first=(prePos+pre.size()-preCount)%pre.size();
            for(size_t i=0;i<preCount;++i)if(!push(pre[(first+i)%pre.size()].data()))return;
        }
        if(state!=Listening)return;
        peakRms=std::max(peakRms,rms);
        if(voiced){lastVoice=Clock::now();quiet=0;++voicedFrames;}else ++quiet;
        if(!push(frame.data()))return;
        if(quiet>=30)finish("vad_silence");
        else if(count>=500)finish("capacity"); // recover a diagnostic prefix; never classify it as complete
    }
    void run() {
        std::unique_lock<std::mutex> lock(mu);
        while(true) {
            cv.wait(lock,[&]{return dirty||quit;});
            if(quit)return;dirty=false;
            SceneSpeechJob job{};int take=scene_speech_take(stream,scratch.data(),scratch.size(),&job);
            if(take==1)continue;
            if(take!=0){fail("scheduler take");continue;}
            const auto jobGeneration=generation;
            if(!job.final_text)abort=false;
            lock.unlock();
            char text[4097]{};SceneAsrTrace trace{};
            const auto decodeStart=Clock::now();
            auto stop=[](void* p)->int{return static_cast<std::atomic<bool>*>(p)->load()?1:0;};
            int rc=job.final_text?scene_asr_transcribe_traced(asr,scratch.data(),job.samples,"ko",
                reinterpret_cast<char*>(hint),text,sizeof text,&trace):
                scene_asr_preview(asr,scratch.data(),job.samples,"ko",reinterpret_cast<char*>(hint),
                    text,sizeof text,&trace,stop,&abort);
            lock.lock();
            int event=scene_speech_complete(stream,job.ticket,rc==0?reinterpret_cast<uint8_t*>(text):nullptr,rc==0?strlen(text):0);
            if(jobGeneration!=generation||state==Terminal){dirty=true;continue;}
            emit(job.final_text?"final_decode":"preview_decode",ms(decodeStart),trace.inference_ms,"");
            if(event==2){emit(preview?"preview_update":"preview",ms(onset),trace.inference_ms,text);preview=true;}
            if(job.final_text && state==Ending){
                if(event==3&&rc==0){
                    if(incomplete){
                        emit("incomplete",ms(endpoint),ms(lastVoice),text);
                    }else{
                        SceneMobileCall cmd{};
                        const auto resolveStart=Clock::now();
                        int resolved=scene_mobile_resolve(router,reinterpret_cast<uint8_t*>(text),strlen(text),&cmd);
                        emit("intent",ms(resolveStart),resolved,"");
                        emit("final",ms(endpoint),ms(lastVoice),text);
                    }
                    state=Terminal;
                }else {emit("asr_error",rc,event,"");fail("final ASR failed");}
            }else if(event<0)fail("scheduler complete");
            dirty=true;
        }
    }
public:
    Trial(const char* dict,const char* model,Event cb):emit(std::move(cb)){
        router=scene_mobile_open(reinterpret_cast<const uint8_t*>(dict),strlen(dict));
        asr=scene_asr_open(model);
        if(router)scene_mobile_glossary(router,reinterpret_cast<const uint8_t*>("ko"),2,reinterpret_cast<const uint8_t*>("unknown"),7,hint,sizeof hint);
        if(valid())worker=std::thread([this]{run();});
    }
    bool valid()const{return stream&&router&&asr;}
    ~Trial(){
        {std::lock_guard<std::mutex> l(mu);quit=true;abort=true;cv.notify_all();}
        if(worker.joinable())worker.join();
        if(asr)scene_asr_close(asr);if(router)scene_mobile_close(router);if(stream)scene_speech_close(stream);
    }
    bool arm(bool calibrate=false){
        std::lock_guard<std::mutex> l(mu);
        if(!valid()||(state!=Ready&&state!=Terminal)||scene_speech_begin(stream))return false;
        ++generation;state=Armed;filled=preCount=prePos=waited=count=quiet=voicedFrames=0;preview=false;
        calibration=calibrate?0:10;noiseRms=peakRms=0;startRms=0.012;endRms=0.009;incomplete=false;endpointCause.clear();return true;
    }
    void feed(const float* pcm,size_t n){
        std::lock_guard<std::mutex> l(mu);
        for(size_t i=0;i<n&&(state==Armed||state==Listening);++i){
            if(!std::isfinite(pcm[i])){fail("invalid microphone sample");break;}
            frame[filled++]=std::clamp(pcm[i],-1.f,1.f);
            if(filled==320){filled=0;acceptFrame();}
        }
    }
    void stop(const char* reason="manual"){std::lock_guard<std::mutex> l(mu);if(state==Listening)finish(reason);else if(state==Armed)fail("cancelled/no speech");}
    void cancel(){std::lock_guard<std::mutex> l(mu);fail("capture cancelled");}
};
static NSString* targetRoot(){
    return [[[NSBundle mainBundle] bundlePath] stringByDeletingLastPathComponent];
}
static NSString* formatMs(double v){return v<0?@"—":[NSString stringWithFormat:@"%.3f s",v/1000];}
@interface Compare : NSObject <NSApplicationDelegate>
@end
@implementation Compare {
    NSWindow* win;
    NSTextField *status,*scene,*siri,*metrics;
    NSButton *start,*stop,*solo,*assist;
    AVAudioEngine* audio;
    AVAudioConverter* converter;
    AVAudioPCMBuffer* converted;
    Trial* trial;
    NSTask* observer;
    NSPipe* pipe;
    NSMutableString* pending;
    NSMutableDictionary* result;
    bool active,sceneDone,siriDone,siriStarted,paired,assisted;
    double siriStart, voiceTime, siriCompletion;
    NSUInteger generation;
    NSString* latestPreview;
}
-(NSTextField*)label:(NSString*)value x:(CGFloat)x y:(CGFloat)y w:(CGFloat)w h:(CGFloat)h{
    NSTextField* l=[NSTextField wrappingLabelWithString:value];l.frame=NSMakeRect(x,y,w,h);[win.contentView addSubview:l];return l;
}
-(void)applicationDidFinishLaunching:(NSNotification*)note {
    win=[[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,760,315) styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskClosable backing:NSBackingStoreBuffered defer:NO];
    win.title=@"Scene Stream / Siri — 실시간 비교";[win center];
    status=[self label:@"모델 초기화 중…" x:20 y:265 w:720 h:35]; status.font=[NSFont boldSystemFontOfSize:16];
    [self label:@"Scene Stream (Rust + Whisper)" x:20 y:230 w:350 h:22].font=[NSFont boldSystemFontOfSize:13];
    [self label:@"Siri (공개 로컬 로그 관측)" x:393 y:230 w:350 h:22].font=[NSFont boldSystemFontOfSize:13];
    scene=[self label:@"—" x:20 y:105 w:350 h:120];
    siri=[self label:@"—" x:393 y:105 w:350 h:120];
    metrics=[self label:@"마이크는 테스트 중에만 사용 · 전사/음원 저장 안 함 · 명령 실행 안 함" x:20 y:68 w:720 h:30];
    start=[NSButton buttonWithTitle:@"비교 시작" target:self action:@selector(begin:)];start.frame=NSMakeRect(20,18,145,35);start.enabled=NO;[win.contentView addSubview:start];
    solo=[NSButton buttonWithTitle:@"Scene 단독" target:self action:@selector(beginSolo:)];solo.frame=NSMakeRect(175,18,125,35);solo.enabled=NO;[win.contentView addSubview:solo];
    stop=[NSButton buttonWithTitle:@"발화 종료" target:self action:@selector(end:)];stop.frame=NSMakeRect(310,18,115,35);stop.enabled=NO;[win.contentView addSubview:stop];
    assist=[NSButton checkboxWithTitle:@"Siri 완료 시 Scene 종료" target:nil action:nil];assist.frame=NSMakeRect(445,18,295,35);assist.state=NSControlStateValueOn;[win.contentView addSubview:assist];
    [win makeKeyAndOrderFront:nil];[NSApp activateIgnoringOtherApps:YES];
    NSString* root=targetRoot();
    NSString* dict=[root stringByAppendingPathComponent:@"fs16-lexicon.db"];
    NSString* model=[root stringByAppendingPathComponent:@"whisper-models/ggml-base.bin"];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
        Trial* t=new Trial(dict.fileSystemRepresentation,model.fileSystemRepresentation,[self](const char* type,double a,double b,const std::string& detail){
            NSString* e=[NSString stringWithUTF8String:type];NSString* d=[NSString stringWithUTF8String:detail.c_str()]?:@"";
            dispatch_async(dispatch_get_main_queue(),^{[self event:e a:a b:b detail:d];});
        });
        dispatch_async(dispatch_get_main_queue(),^{trial=t;status.stringValue=t->valid()?@"준비 완료 · 비교 시작 후 Siri가 뜨면 외부 음성 재생":@"모델 또는 사전 초기화 실패";start.enabled=solo.enabled=t->valid();});
    });
}
-(void)event:(NSString*)e a:(double)a b:(double)b detail:(NSString*)d{
    if(!active)return;
    if([e isEqual:@"preview_decode"]||[e isEqual:@"final_decode"]){
        NSString* prefix=[e isEqual:@"preview_decode"]?@"preview":@"final";
        NSString* count=[prefix stringByAppendingString:@"_decode_count"];
        NSString* sum=[prefix stringByAppendingString:@"_decode_wall_sum_ms"];
        NSString* max=[prefix stringByAppendingString:@"_decode_wall_max_ms"];
        NSString* inference=[prefix stringByAppendingString:@"_inference_sum_ms"];
        result[count]=@([result[count] unsignedLongLongValue]+1);
        result[sum]=@([result[sum] doubleValue]+a);
        result[max]=@(std::max([result[max] doubleValue],a));
        if(b>=0)result[inference]=@([result[inference] doubleValue]+b);
        return;
    }
    if([e isEqual:@"capture_stats"]){result[@"captured_audio_ms"]=@(a);result[@"vad_voiced_ms"]=@(b);return;}
    if([e isEqual:@"vad_threshold"]){result[@"vad_onset_rms"]=@(a);result[@"vad_release_rms"]=@(b);return;}
    if([e isEqual:@"peak_rms"]){result[@"capture_peak_rms"]=@(a);return;}
    if([e isEqual:@"asr_error"]){result[@"asr_return_code"]=@(a);result[@"scheduler_return_code"]=@(b);return;}
    if([e isEqual:@"intent"]){
        result[@"deterministic_intent_ms"]=@(a);
        result[@"intent_status"]=b==0?@"resolved":@"abstained_or_error";
        result[@"advisory_model_attempts"]=@0;
        return;
    }
    if([e isEqual:@"onset"]){voiceTime=Clock::now().time_since_epoch()/std::chrono::duration<double>(1);scene.stringValue=@"음성 감지 · 전사 중";[self updateSiri];}
    else if([e isEqual:@"preview"]||[e isEqual:@"preview_update"]){
        if([e isEqual:@"preview"])result[@"scene_first_preview_ms"]=@(a);
        result[@"preview_text_updates"]=@([result[@"preview_text_updates"] unsignedLongLongValue]+1);
        latestPreview=d;
        scene.stringValue=[NSString stringWithFormat:@"첫 부분 전사: %@ · 최근 갱신: %@\n%@",formatMs([result[@"scene_first_preview_ms"] doubleValue]),formatMs(a),latestPreview];
    }
    else if([e isEqual:@"endpoint"]){
        result[@"endpoint_reason"]=d;result[@"scene_endpoint_after_last_voice_ms"]=@(b);
        if([d isEqual:@"vad_silence"])result[@"scene_vad_delay_ms"]=@(b);
        [self stopAudio];scene.stringValue=[NSString stringWithFormat:@"최종 전사 중 (%@)\n%@",d,latestPreview?:@""];
    }
    else if([e isEqual:@"final"]||[e isEqual:@"failed"]||[e isEqual:@"incomplete"]){
        [self stopAudio];sceneDone=true;
        result[@"scene_status"]=e;
        if(![e isEqual:@"failed"]){
            result[@"scene_endpoint_final_ms"]=@(a);result[@"scene_last_voice_final_ms"]=@(b);
            scene.stringValue=[NSString stringWithFormat:@"%@ · 종료 후 %@\n%@\n%@",[e isEqual:@"final"]?@"최종 전사":@"10초 상한 · 불완전 전사 (판단 안 함)",formatMs(a),d,result[@"intent_status"]?:@""];
        }else{
            result[@"failure_reason"]=d;
            scene.stringValue=[NSString stringWithFormat:@"전사 실패: %@\n마지막 부분 전사: %@",d,latestPreview?:@"없음"];
        }
        struct rusage r{};getrusage(RUSAGE_SELF,&r);result[@"scene_process_max_rss_bytes"]=@(r.ru_maxrss);metrics.stringValue=[NSString stringWithFormat:@"Scene 최대 RSS %.1f MiB (앱 포함) · Siri 내부 첫 토큰 및 RSS 미측정",r.ru_maxrss/1048576.0];
        [self settle];
    }
}
-(void)updateSiri {
    if(!siriStarted)return;
    if(!siriDone){siri.stringValue=@"Siri 로컬 인식 시작 확인 · 완료 대기";return;}
    double sinceVoice=voiceTime>0?(siriCompletion-voiceTime)*1000:-1;
    if(sinceVoice<0)sinceVoice=-1;
    result[@"siri_start_to_log_receipt_ms"]=@((siriCompletion-siriStart)*1000);
    if(sinceVoice>=0)result[@"siri_scene_onset_to_log_receipt_ms"]=@(sinceVoice);
    siri.stringValue=[NSString stringWithFormat:@"%@\n인식 시작 → 로그 관측: %@\nScene 음성 감지 → 로그 관측: %@",[[siri.stringValue componentsSeparatedByString:@"\n"] firstObject],formatMs((siriCompletion-siriStart)*1000),formatMs(sinceVoice)];
}
-(void)consume:(NSString*)line{
    if(!active||siriDone)return;
    double now=Clock::now().time_since_epoch()/std::chrono::duration<double>(1);
    if([line containsString:@"startSpeechRecognitionResultsWithSettings"]){
        if(!siriStarted){siriStarted=true;siriStart=now;[self updateSiri];}
    }else if(siriStarted&&[line containsString:@"completed with endpointMode"]){
        siriDone=true;siriCompletion=now;
        BOOL success=[line containsString:@"error : (null)"]||[line containsString:@"error : nil"];
        result[@"siri_status"]=success?@"log_asr_completed":@"log_asr_failed_or_unknown";
        siri.stringValue=success?@"Siri ASR 완료 로그 · 원문은 Siri 화면 확인":@"Siri ASR 실패/완료 상태 불명";
        if(success&&assisted&&!sceneDone)trial->stop("siri_log");
        [self updateSiri];[self settle];
    }else if(siriStarted&&[line containsString:@"speech recognition failed"]){
        siriDone=true;siriCompletion=now;result[@"siri_status"]=@"log_asr_failed";siri.stringValue=@"Siri ASR 실패";[self updateSiri];[self settle];
    }
}
-(BOOL)observe {
    observer=[NSTask new];pipe=[NSPipe pipe];pending=[NSMutableString new];
    observer.executableURL=[NSURL fileURLWithPath:@"/usr/bin/log"];
    observer.arguments=@[@"stream",@"--style",@"compact",@"--predicate",@"process == \"assistantd\" AND (eventMessage CONTAINS[c] \"startSpeechRecognitionResultsWithSettings\" OR eventMessage CONTAINS[c] \"completed with endpointMode\" OR eventMessage CONTAINS[c] \"speech recognition failed\")"];
    observer.standardOutput=pipe;observer.standardError=[NSFileHandle fileHandleWithNullDevice];
    NSUInteger token=generation;
    __weak Compare* weak=self;
    pipe.fileHandleForReading.readabilityHandler=^(NSFileHandle* h){
        NSData* b=h.availableData;if(!b.length){h.readabilityHandler=nil;return;}
        NSString* chunk=[[NSString alloc] initWithData:b encoding:NSUTF8StringEncoding];if(!chunk)return;
        dispatch_async(dispatch_get_main_queue(),^{
            Compare* s=weak;if(!s||s->generation!=token||!s->active)return;
            [s->pending appendString:chunk];
            NSRange nl;while((nl=[s->pending rangeOfString:@"\n"]).location!=NSNotFound){
                NSString* line=[s->pending substringToIndex:nl.location];[s->pending deleteCharactersInRange:NSMakeRange(0,nl.location+1)];[s consume:line];
            }
            if(s->pending.length>65536)[s->pending setString:@""];
        });
    };
    NSError* error=nil;return [observer launchAndReturnError:&error];
}
-(void)stopAudio{
    if(audio){[audio.inputNode removeTapOnBus:0];[audio stop];audio=nil;}
}
-(void)settle{
    if(!sceneDone||!siriDone)return;
    active=false; [self stopAudio];stop.enabled=NO;start.enabled=solo.enabled=assist.enabled=YES;
    pipe.fileHandleForReading.readabilityHandler=nil;if(observer.running)[observer terminate];
    NSData* json=[NSJSONSerialization dataWithJSONObject:result options:0 error:nullptr];
    std::ofstream file([[targetRoot() stringByAppendingPathComponent:@"siri-live-metrics.jsonl"] fileSystemRepresentation],std::ios::binary|std::ios::app);
    if(json&&file){file.write(static_cast<const char*>(json.bytes),json.length);file<<'\n';file.flush();}
    status.stringValue=file?@"측정 종료 · 수치만 로컬 기록됨":@"측정 종료 · 수치 기록 실패";
}
-(void)beginSolo:(id)sender { [self beginMode:NO]; }
-(void)begin:(id)sender { [self beginMode:YES]; }
-(void)beginMode:(BOOL)pairMode {
    if(active)return;
    paired=pairMode;assisted=paired&&assist.state==NSControlStateValueOn;
    start.enabled=solo.enabled=assist.enabled=NO;status.stringValue=@"마이크 권한 확인 중";
    [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted){
        dispatch_async(dispatch_get_main_queue(),^{if(granted)[self arm];else{status.stringValue=@"마이크 권한 필요: 시스템 설정 → 개인정보 보호 및 보안 → 마이크";start.enabled=solo.enabled=assist.enabled=YES;}});
    }];
}
-(void)arm{
    if(!trial->arm(true)){status.stringValue=@"상태 초기화 실패";start.enabled=solo.enabled=assist.enabled=YES;return;}
    ++generation;active=true;sceneDone=siriStarted=false;siriDone=!paired;voiceTime=siriStart=siriCompletion=0;latestPreview=nil;
    result=[@{@"schema":@"scene.voice.phase.v2", @"mode":paired?(assisted?@"paired_assisted":@"paired_independent"):@"scene_only",@"trial_id":NSUUID.UUID.UUIDString,@"time":@([[NSDate date] timeIntervalSince1970]),@"scene_status":@"pending",@"siri_status":@"unknown",@"vad_rms":@0.012,@"vad_silence_ms":@600,@"advisory_model_attempts":@0} mutableCopy];
    scene.stringValue=@"입력 대기";siri.stringValue=@"Siri 로그 대기 (미수신 시 알 수 없음)";stop.enabled=YES;
    if(!paired){result[@"siri_status"]=@"not_requested";siri.stringValue=@"Scene 단독 테스트";}
    else if(![self observe]){siriDone=true;result[@"siri_status"]=@"observer_failed";siri.stringValue=@"로그 관측 시작 실패";}
    audio=[AVAudioEngine new];AVAudioInputNode* node=audio.inputNode;AVAudioFormat* input=[node outputFormatForBus:0];
    if(input.sampleRate<=0||input.channelCount==0){audio=nil;trial->cancel();return;}
    AVAudioFormat* target=[[AVAudioFormat alloc] initWithCommonFormat:AVAudioPCMFormatFloat32 sampleRate:16000 channels:1 interleaved:NO];
    converter=[[AVAudioConverter alloc] initFromFormat:input toFormat:target];
    if(!converter){audio=nil;trial->cancel();return;}
    converted=[[AVAudioPCMBuffer alloc] initWithPCMFormat:target frameCapacity:4096];
    AVAudioConverter* cv=converter;AVAudioPCMBuffer* out=converted;Trial* t=trial;
    [node installTapOnBus:0 bufferSize:960 format:input block:^(AVAudioPCMBuffer* in,AVAudioTime* when){
        __block BOOL supplied=NO;NSError* error=nil;out.frameLength=0;
        AVAudioConverterOutputStatus rc=[cv convertToBuffer:out error:&error withInputFromBlock:^AVAudioBuffer*(AVAudioPacketCount packets,AVAudioConverterInputStatus* state){
            if(supplied){*state=AVAudioConverterInputStatus_NoDataNow;return nil;}
            supplied=YES;*state=AVAudioConverterInputStatus_HaveData;return in;
        }];
        if(rc==AVAudioConverterOutputStatus_Error||!out.floatChannelData){t->cancel();return;}
        if(out.frameLength)t->feed(out.floatChannelData[0],out.frameLength);
    }];
    NSError* error=nil;if(![audio startAndReturnError:&error]){[self stopAudio];trial->cancel();return;}
    status.stringValue=paired?@"Siri 실행 중 · Siri 표시 후 발화 (Siri 응답은 무음 권장)":@"Scene 단독 · 0.2초 환경 측정 후 발화";
    NSUInteger token=generation;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW,500*NSEC_PER_MSEC),dispatch_get_main_queue(),^{
        if(paired&&active&&generation==token){NSTask* launch=[NSTask new];launch.executableURL=[NSURL fileURLWithPath:@"/usr/bin/open"];launch.arguments=@[@"-a",@"Siri"];NSError* launchError=nil;if(![launch launchAndReturnError:&launchError]){
            siriDone=true;result[@"siri_status"]=@"launch_failed";siri.stringValue=@"Siri 실행 실패";[self settle];
        }}
    });
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW,15*NSEC_PER_SEC),dispatch_get_main_queue(),^{
        if(!active||generation!=token)return;
        if(!sceneDone){trial->cancel();[self stopAudio];}
        if(!siriDone){siriDone=true;result[@"siri_status"]=@"timeout_unobserved";siri.stringValue=@"시간 초과: 로그 미관측 (성공 여부 불명)";}
        [self settle];
    });
}
-(void)end:(id)sender {if(active)trial->stop();}
-(BOOL)applicationShouldTerminateAfterLastWindowClosed:(NSApplication*)sender{return YES;}
-(void)applicationWillTerminate:(NSNotification*)note {
    [self stopAudio];pipe.fileHandleForReading.readabilityHandler=nil;if(observer.running)[observer terminate];
}
@end
int main(int argc,char**argv){@autoreleasepool{
    if(argc>=5&&argc<=7&&std::string(argv[1])=="--fixture"){
        bool calibrate=false;size_t simulatedEndpoint=0;
        for(int i=5;i<argc;++i){
            std::string opt=argv[i];
            if(opt=="--calibrate")calibrate=true;
            else if(opt.rfind("--endpoint-ms=",0)==0){
                try{size_t used=0;auto value=std::stoul(opt.substr(14),&used);if(used!=opt.size()-14||value<200||value>10000)return 3;simulatedEndpoint=value*16;}catch(...){return 3;}
            }else return 3;
        }
        std::atomic<bool> done{false},passed{false};
        Trial t(argv[2],argv[3],[&](const char* e,double a,double b,const std::string& d){
            std::cout<<e<<" "<<a<<" "<<b<<" "<<d<<std::endl;
            if(std::string(e)=="final"){passed=true;done=true;}if(std::string(e)=="failed"||std::string(e)=="incomplete")done=true;
        });
        if(!t.valid()||!t.arm(calibrate))return 2;
        std::ifstream f(argv[4],std::ios::binary);std::vector<float> data;
        float v;while(f.read(reinterpret_cast<char*>(&v),sizeof v))data.push_back(v);
        if(data.empty()||data.size()>160000)return 3;
        data.resize(data.size()+16000,0);
        auto begin=Clock::now();
        for(size_t i=0;i<data.size()&&!done;i+=320){size_t n=std::min<size_t>(320,data.size()-i);std::this_thread::sleep_until(begin+std::chrono::microseconds((i+n)*1000000/16000));t.feed(data.data()+i,n);if(simulatedEndpoint&&i+n>=simulatedEndpoint){t.stop("fixture_external_endpoint");break;}}
        t.stop();for(int i=0;i<100&&!done;++i)std::this_thread::sleep_for(std::chrono::milliseconds(50));
        return passed?0:1;
    }
    NSApplication* app=[NSApplication sharedApplication];app.activationPolicy=NSApplicationActivationPolicyRegular;
    Compare* delegate=[Compare new];app.delegate=delegate;[app run];return 0;
}}

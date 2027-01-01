// Reproducible identical-input tile benchmark; not a physical refresh-rate test.
#ifdef _WIN32
#define NOMINMAX
#include <windows.h>
#include <psapi.h>
#else
#include <sys/resource.h>
#endif
#include <thread>
#include <iostream>
#include "capture_tiles.hpp"
using namespace scene_capture;
static long long rss(){
#ifdef _WIN32
 PROCESS_MEMORY_COUNTERS p{};GetProcessMemoryInfo(GetCurrentProcess(),&p,sizeof p);return p.PeakWorkingSetSize/1024;
#else
 rusage r{};getrusage(RUSAGE_SELF,&r);return r.ru_maxrss;
#endif
}
#ifdef _WIN32
struct PreciseTimer {
 HANDLE timer=CreateWaitableTimerExW(nullptr,nullptr,CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,TIMER_ALL_ACCESS);
 ~PreciseTimer(){if(timer)CloseHandle(timer);}
 void wait(Clock::time_point due){
  auto ns=std::chrono::duration_cast<std::chrono::nanoseconds>(due-Clock::now()).count();
  if(ns<=0)return;
  if(timer){LARGE_INTEGER t{};t.QuadPart=-std::max(1LL,ns/100);if(SetWaitableTimer(timer,&t,0,nullptr,nullptr,FALSE)){WaitForSingleObject(timer,INFINITE);return;}}
  std::this_thread::sleep_until(due);
 }
};
#else
struct PreciseTimer{void wait(Clock::time_point due){std::this_thread::sleep_until(due);}};
#endif
int main(int argc,char** argv)try{
 PreciseTimer timer;
 if(argc!=4)throw std::runtime_error("baseline|opt seconds hz");
 bool baseline=std::string(argv[1])=="baseline",verify=env("SCENE_CAPTURE_VERIFY");
 int seconds=number(argv[2]),hz=number(argv[3]),n=seconds*hz;
 constexpr int w=1920,h=1080,stride=w*4+64,cols=30,rows=17;
 std::vector<uint8_t> pixels(stride*h,0);Tiles tiles(1,baseline,verify);
 std::vector<long long> times;times.reserve(n);
 int misses=0,processing_misses=0;auto start=Clock::now();auto interval=std::chrono::nanoseconds(1000000000/hz);
 for(int f=0;f<n;++f){
  auto due=start+interval*f;timer.wait(due);
  unsigned expected=f==0?cols*rows+1:8;
  if(f!=0) for(int i=0;i<8;++i){int tile=(f*13+i*61)%(cols*rows);pixels[(tile/cols)*64*stride+(tile%cols)*64*4]^=1;}
  auto result=tiles.update(pixels.data(),w,h,stride);
  if(result.changed!=expected)throw std::runtime_error("known tile count mismatch");
  if(f>0)for(int i=0;i<8;++i){int tile=(f*13+i*61)%(cols*rows);if(result.line.find(" "+std::to_string((uint64_t(1)<<32)+0x40000001+tile)+",")==std::string::npos)throw std::runtime_error("known tile ID mismatch");}
  times.push_back(result.diff_us);if(result.diff_us>1000000/hz)++processing_misses;if(Clock::now()>due+interval)++misses;
 }
 std::sort(times.begin(),times.end());auto q=[&](int p){return times[(times.size()-1)*p/100];};
 std::cout<<argv[1]<<" frames="<<n<<" exact="<<n<<" p50_us="<<q(50)<<" p95_us="<<q(95)<<" p99_us="<<q(99)<<" processing_misses="<<processing_misses<<" misses="<<misses<<" peak_rss_kib="<<rss()<<" elapsed_ms="<<micros(start)/1000<<" oracle="<<verify<<"\n";
}catch(const std::exception& e){std::cerr<<e.what()<<"\n";return 2;}

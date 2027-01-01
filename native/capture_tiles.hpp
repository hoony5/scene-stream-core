#pragma once
// FS-14: selected-window BGRA tile transitions. No pixel data is emitted.
#include <algorithm>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <stdexcept>
#include <string>
#include <vector>
namespace scene_capture {
using Clock = std::chrono::steady_clock;
inline long long micros(Clock::time_point t) {
    return std::chrono::duration_cast<std::chrono::microseconds>(Clock::now()-t).count();
}
inline bool env(const char* key) {
#ifdef _WIN32
    char b[2]{};size_t n=0;
    return getenv_s(&n,b,sizeof b,key)==0 && n==2 && b[0]=='1';
#else
    const char* s=std::getenv(key);return s && std::strcmp(s,"1")==0;
#endif
}
struct Diff { std::string line; unsigned changed; long long diff_us; };
class Tiles {
    const int tile;
    uint64_t scope_, root_;
    int w_=0,h_=0;
    uint32_t rev_=0;
    std::vector<uint8_t> prior_, reference_;
    bool full_copy_, verify_;
    std::vector<uint8_t> flags_, expected_;
    void row(char* out,size_t n,uint64_t id,uint64_t parent,int role,uint32_t flags,int x,int y,int w,int h) {
        std::snprintf(out,n," %llu,%llu,%d,%u,%d,%d,%d,%d",(unsigned long long)id,(unsigned long long)parent,role,flags,x,y,w,h);
    }
public:
    explicit Tiles(uint32_t pid,bool full_copy=env("SCENE_CAPTURE_BASELINE"),bool verify=env("SCENE_CAPTURE_VERIFY"),bool hires=false)
        :tile(hires?128:64),scope_((uint64_t(pid)<<32)+2),root_((uint64_t(pid)<<32)+0x40000000),full_copy_(full_copy),verify_(verify) {}
    void invalidate() { w_=h_=0; } // Preserve ordinal; next acquired frame is a full snapshot.
    Diff update(const uint8_t* pixels,int w,int h,size_t stride) {
        auto start=Clock::now();
        if(!pixels||w<=0||h<=0||w>1920*(tile/64)||h>1080*(tile/64)||stride<size_t(w)*4||rev_==UINT32_MAX) throw std::runtime_error("frame bound");
        bool full=w!=w_||h!=h_;w_=w;h_=h;++rev_;
        const int cols=(w+tile-1)/tile,rows=(h+tile-1)/tile;
        const size_t bytes=size_t(w)*h*4;
        if(full){prior_.assign(bytes,0);if(verify_) reference_.assign(bytes,0);}
        flags_.assign(size_t(cols)*rows,0);
        if(verify_){
            expected_.assign(flags_.size(),full?1:0);
            // Independent scalar pixel oracle; own previous snapshot.
            for(int y=0;y<h;++y) for(int x=0;x<w;++x){
                size_t a=size_t(y)*stride+x*4,b=(size_t(y)*w+x)*4;
                bool changed=false;
                for(int c=0;c<4;++c){changed|=pixels[a+c]!=reference_[b+c];reference_[b+c]=pixels[a+c];}
                if(changed)expected_[(y/tile)*cols+x/tile]=1;
            }
        }
        std::string line=(full?"":"P ")+std::to_string(scope_);char buf[160];
        if(full){row(buf,sizeof buf,root_,0,250,0,0,0,w,h);line+=buf;}
        unsigned changed=full?1:0;
        if(!full_copy_){
            // Contiguous rows: avoid 32k tiny memcmp calls and tile-strided cache reads.
            // For dirty rows only, identify exact changed tile spans before updating prior.
            int remaining=cols;
            for(int y=0;y<h;++y){
                const auto src=pixels+size_t(y)*stride;
                auto dst=prior_.data()+size_t(y)*w*4;
                if(y%tile==0)remaining=cols;
                if(full||remaining==0){std::memcpy(dst,src,size_t(w)*4);continue;}
                if(std::memcmp(src,dst,size_t(w)*4)==0)continue;
                for(int x=0;x<w;x+=tile){
                    auto idx=(y/tile)*cols+x/tile;
                    if(!flags_[idx]&&std::memcmp(src+x*4,dst+x*4,size_t(std::min(tile,w-x))*4)!=0){flags_[idx]=1;--remaining;}
                }
                std::memcpy(dst,src,size_t(w)*4);
            }
            if(full)std::fill(flags_.begin(),flags_.end(),1);
        }else{
            for(int y=0;y<h;y+=tile)for(int x=0;x<w;x+=tile){
                int tw=std::min(tile,w-x),th=std::min(tile,h-y);
                size_t idx=(y/tile)*cols+x/tile;
                bool different=full;
                for(int r=y;r<y+th;++r){
                    auto src=pixels+size_t(r)*stride+x*4;auto dst=prior_.data()+(size_t(r)*w+x)*4;
                    if(!different&&std::memcmp(src,dst,size_t(tw)*4)!=0)different=true;
                    std::memcpy(dst,src,size_t(tw)*4);
                }
                flags_[idx]=different;
            }
        }
        for(int y=0;y<h;y+=tile)for(int x=0;x<w;x+=tile){
            size_t idx=(y/tile)*cols+x/tile;
            if(flags_[idx]){++changed;row(buf,sizeof buf,root_+1+idx,root_,251,rev_,x,y,std::min(tile,w-x),std::min(tile,h-y));line+=buf;}
        }
        if(verify_&&(flags_!=expected_||prior_!=reference_))throw std::runtime_error("pixel oracle mismatch");
        return {std::move(line),changed,micros(start)};
    }
    void publish(const Diff& d,Clock::time_point start) const {
        std::puts(d.line.c_str());std::fflush(stdout);
        if(env("SCENE_CAPTURE_METRICS")){std::fprintf(stderr,"metric %u %u %lld %lld\n",rev_,d.changed,d.diff_us,micros(start));std::fflush(stderr);}
    }
};
inline uint32_t number(const char* s) {
    size_t i=0;auto n=std::stoull(s,&i);if(i!=std::strlen(s)||!n||n>UINT32_MAX)throw std::runtime_error("invalid argument");return uint32_t(n);
}
}

// Exact wire contract on independent expected tile coordinates, odd dimensions and padding.
#include "capture_tiles.hpp"
#include <iostream>
using namespace scene_capture;
int main()try{
 constexpr int w=131,h=129,stride=w*4+12;
 std::vector<uint8_t> a(stride*h,0);
 Tiles t(7,false,true);
 auto expect=[&](const std::vector<unsigned>& tile_ids,bool full){
  auto out=t.update(a.data(),w,h,stride);
  if(out.changed!=tile_ids.size()+unsigned(full))throw std::runtime_error("wrong count");
  for(auto id:tile_ids){
   auto key=" "+std::to_string((uint64_t(7)<<32)+0x40000001+id)+",";
   if(out.line.find(key)==std::string::npos)throw std::runtime_error("missing tile");
  }
 };
 expect({0,1,2,3,4,5,6,7,8},true);
 expect({},false);
 a[w*4]=123;expect({},false); // row padding
 a[0]=1;expect({0},false);
 a[64*stride+64*4+3]=3;expect({4},false); // alpha-only change
 a[128*stride+130*4+2]=44;expect({8},false); // clipped corner
 for(int y=0;y<h;++y)for(int x=0;x<w;++x)a[y*stride+x*4]^=2;
 expect({0,1,2,3,4,5,6,7,8},false);
 expect({},false);
 auto resized=t.update(a.data(),1,1,stride);if(resized.changed!=2)throw std::runtime_error("resize root and tile");
 bool rejected=false;try{t.update(a.data(),1921,1,stride);}catch(const std::runtime_error&){rejected=true;}
 if(!rejected)throw std::runtime_error("illegal dimensions accepted");
 Tiles large(8,false,true,true);
 constexpr int wide=3840,tall=2160,pitch=wide*4+16;
 std::vector<uint8_t> pixels(size_t(pitch)*tall);
 if(large.update(pixels.data(),wide,tall,pitch).changed!=511)throw std::runtime_error("hires root/grid");
 if(large.update(pixels.data(),wide,tall,pitch).changed!=0)throw std::runtime_error("hires idle");
 pixels[size_t(tall-1)*pitch+(wide-1)*4+3]=1;
 auto delta=large.update(pixels.data(),wide,tall,pitch);
 if(delta.changed!=1||delta.line.find(" "+std::to_string((uint64_t(8)<<32)+0x40000001+509)+",")==std::string::npos)throw std::runtime_error("hires clipped pixel");
 std::cout<<"13 exact contract cases passed\n";
}catch(const std::exception& e){std::cerr<<e.what()<<"\n";return 2;}

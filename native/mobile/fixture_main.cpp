#include "fixture.h"
#include <iostream>
int main(int argc,char **argv){
    if(argc!=4)return 2;
    auto result=scene_fixture(argv[1],argv[2],argv[3]);
    std::cout<<result<<std::endl;
    return result.find("\"status\":\"pass\"")!=std::string::npos?0:1;
}

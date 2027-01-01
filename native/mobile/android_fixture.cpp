#include "fixture.h"
#include <jni.h>
extern "C" JNIEXPORT jstring JNICALL Java_com_boiled_scenefixture_MainActivity_runFixture(JNIEnv *env,jobject,jstring dict,jstring model,jstring pcm){
    const char *d=env->GetStringUTFChars(dict,nullptr);
    const char *m=env->GetStringUTFChars(model,nullptr);
    const char *p=env->GetStringUTFChars(pcm,nullptr);
    if(!d||!m||!p){
        if(d)env->ReleaseStringUTFChars(dict,d);
        if(m)env->ReleaseStringUTFChars(model,m);
        if(p)env->ReleaseStringUTFChars(pcm,p);
        return nullptr;
    }
    auto report=scene_fixture(d,m,p);
    env->ReleaseStringUTFChars(dict,d);env->ReleaseStringUTFChars(model,m);env->ReleaseStringUTFChars(pcm,p);
    return env->NewStringUTF(report.c_str());
}

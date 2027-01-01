#import <UIKit/UIKit.h>
#import <Foundation/Foundation.h>
#include "fixture.h"
@interface SceneFixtureDelegate : UIResponder <UIApplicationDelegate>
@property(nonatomic,strong) UIWindow *window;
@end
@implementation SceneFixtureDelegate
- (BOOL)application:(UIApplication *)application didFinishLaunchingWithOptions:(NSDictionary *)options {
    (void)application;(void)options;
    self.window=[[UIWindow alloc] initWithFrame:[UIScreen mainScreen].bounds];
    UIViewController *vc=[UIViewController new];
    vc.view.backgroundColor=UIColor.systemBackgroundColor;
    UILabel *label=[[UILabel alloc] initWithFrame:CGRectMake(24,100,300,100)];
    label.numberOfLines=0;label.text=@"Scene fixture running";label.accessibilityIdentifier=@"scene.fixture.status";
    [vc.view addSubview:label];self.window.rootViewController=vc;[self.window makeKeyAndVisible];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
        @autoreleasepool {
            NSBundle *bundle=NSBundle.mainBundle;
            NSString *dict=[bundle pathForResource:@"lexicon" ofType:@"db"];
            NSString *model=[bundle pathForResource:@"model" ofType:@"bin"];
            NSString *pcm=[bundle pathForResource:@"speech" ofType:@"f32"];
            std::string report=(dict&&model&&pcm)?scene_fixture(dict.UTF8String,model.UTF8String,pcm.UTF8String):"{\"status\":\"fail\",\"reason\":\"assets\"}";
            NSString *value=[NSString stringWithUTF8String:report.c_str()];
            NSString *dest=[NSSearchPathForDirectoriesInDomains(NSDocumentDirectory,NSUserDomainMask,YES).firstObject stringByAppendingPathComponent:@"result.json"];
            [value writeToFile:dest atomically:YES encoding:NSUTF8StringEncoding error:nullptr];
            dispatch_async(dispatch_get_main_queue(),^{ label.text=[value containsString:@"\"status\":\"pass\""]?@"Scene fixture passed":@"Scene fixture failed"; });
        }
    });
    return YES;
}
@end
int main(int argc,char **argv){@autoreleasepool{return UIApplicationMain(argc,argv,nil,NSStringFromClass(SceneFixtureDelegate.class));}}

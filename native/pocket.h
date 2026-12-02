#import <Foundation/Foundation.h>

@interface MaliPocketVoice : NSObject
@property(nonatomic, readonly) BOOL active;
- (void)speak:(NSString *)text completion:(void (^)(NSString *error))completion;
- (void)stop;
@end

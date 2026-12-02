#import <Foundation/Foundation.h>

NS_ASSUME_NONNULL_BEGIN

@interface QSWakeGate : NSObject
@property(nonatomic, readonly) BOOL armed;
- (nullable NSString *)consume:(NSString *)transcript atTime:(NSTimeInterval)now;
- (void)reset;
@end

NS_ASSUME_NONNULL_END

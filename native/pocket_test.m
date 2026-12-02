#import "pocket.h"

int main(void) {
    @autoreleasepool {
        MaliPocketVoice *voice = [MaliPocketVoice new];
        __block BOOL cancelledCompletion = NO;
        [voice speak:@"Cancellation check" completion:^(NSString *error) { cancelledCompletion = YES; }];
        [voice stop];
        if (voice.active) return 1;

        __block BOOL done = NO;
        __block NSString *failure;
        [voice speak:@"Mali voice playback check." completion:^(NSString *error) { done = YES; failure = error; }];
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:190];
        while (!done && deadline.timeIntervalSinceNow > 0) {
            [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.02]];
        }
        if (!done || voice.active || failure || cancelledCompletion) {
            NSLog(@"Pocket TTS playback failed (%@). Start Pocket TTS on 127.0.0.1:7984 before running this check.", failure ?: @"completion did not finish correctly");
            return 1;
        }
    }
    return 0;
}

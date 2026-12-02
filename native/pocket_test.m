#import "pocket.h"

static BOOL speak(MaliPocketVoice *voice, NSString *text, BOOL expectAudio) {
    __block BOOL done = NO;
    __block NSString *failure;
    [voice speak:text completion:^(NSString *error) { done = YES; failure = error; }];
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:8];
    while (!done && deadline.timeIntervalSinceNow > 0) {
        [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.02]];
    }
    if (!done || voice.active || (failure == nil) != expectAudio) {
        NSLog(@"Pocket TTS test failed for %@ (%@)", text, failure ?: @"no playback error");
        return NO;
    }
    return YES;
}

int main(void) {
    @autoreleasepool {
        MaliPocketVoice *voice = [MaliPocketVoice new];
        __block BOOL stale = NO;
        [voice speak:@"cancel" completion:^(NSString *error) { stale = YES; }];
        [voice stop];
        if (voice.active || !speak(voice, @"Mali, olá & +?", YES)) return 1;
        if (!speak(voice, @"redirect", NO) || !speak(voice, @"invalid", NO) || stale) return 1;
    }
    return 0;
}

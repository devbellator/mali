#import "mac.m"
#import <assert.h>

@interface QuietVoice : QSNative
@end
@implementation QuietVoice
- (void)playNext {}
- (void)resumeAfterSpeech {}
- (void)setMessage:(NSString *)message { self.status = message; }
@end

static void drain(void) {
    __block BOOL done = NO;
    dispatch_async(dispatch_get_main_queue(), ^{ done = YES; });
    while (!done) [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:.01]];
}

int main(void) {
    @autoreleasepool {
        NSUserDefaults *defaults = NSUserDefaults.standardUserDefaults;
        NSDictionary *old = [defaults persistentDomainForName:NSProcessInfo.processInfo.processName];
        native = [QuietVoice new];
        native.replies = [NSMutableArray new];
        [defaults removeObjectForKey:@"MaliSpeechScope"];
        [defaults removeObjectForKey:@"QSVoice"];
        assert(qs_speech_scope() == 0);
        [defaults setObject:@"pocket" forKey:@"QSVoice"];
        assert(qs_speech_scope() == 1);
        qs_other_reply("typed");
        qs_reply("spoken", true);
        drain();
        assert([native.replies isEqual:@[@"spoken"]]);
        qs_set_speech_scope(2);
        [native selectVoice:@"personal" message:@"Personal voice selected"];
        assert(qs_speech_scope() == 2);
        qs_other_reply("delegated"); qs_other_reply("typed"); qs_reply("spoken", true); qs_reply("error", false);
        drain();
        NSArray *expected = @[@"delegated", @"typed", @"spoken"];
        assert([native.replies isEqual:expected]);
        [native selectVoice:@"pocket" message:@"Pocket voice selected"];
        NSMutableString *longReply = [NSMutableString string];
        for (int i = 0; i < 100; ++i) [longReply appendString:@"A sentence with é and 👩🏽‍💻. "];
        [native enqueue:longReply];
        assert(native.replies.count > 1);
        assert([[native.replies componentsJoinedByString:@""] isEqual:longReply]);
        for (NSString *chunk in native.replies) assert(chunk.length <= 600);
        qs_set_speech_scope(0);
        qs_other_reply("typed"); qs_reply("spoken", true); drain();
        assert(!native.replies.count);
        assert([native.voiceMode isEqual:@"pocket"]);
        if (old) [defaults setPersistentDomain:old forName:NSProcessInfo.processInfo.processName];
        else [defaults removePersistentDomainForName:NSProcessInfo.processInfo.processName];
        puts("Voice migration, all three scopes, queue order and mute passed.");
    }
    return 0;
}

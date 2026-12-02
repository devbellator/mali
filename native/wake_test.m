#import "wake.h"

static void check(BOOL condition, NSString *message) {
    if (!condition) { NSLog(@"FAIL: %@", message); exit(1); }
}
int main(void) {
    @autoreleasepool {
        QSWakeGate *gate = [QSWakeGate new];
        check([gate consume:@"ambient conversation" atTime:1] == nil, @"ambient speech ignored");
        check([[gate consume:@"Daddy’s home, open notes." atTime:2] isEqual:@"open notes."], @"curly apostrophe and same utterance");
        check([gate consume:@"open notes" atTime:3] == nil, @"delivery disarms gate");
        check([gate consume:@"daddys home" atTime:4] == nil && gate.armed, @"wake phrase arms");
        check([[gate consume:@"Write a draft" atTime:8] isEqual:@"Write a draft"], @"command after pause");
        [gate consume:@"Daddy's home" atTime:10];
        check([gate consume:@"expired command" atTime:23] == nil, @"wake expires");
        check([[gate consume:@"Daddy is home: hello" atTime:24] isEqual:@"hello"], @"expanded phrase");
        check([gate consume:@"my daddys homework" atTime:25] == nil, @"word boundaries");
        [gate consume:@"daddys home" atTime:30];
        [gate reset];
        check([gate consume:@"after pause" atTime:31] == nil, @"pause clears gate");
        check([[gate consume:@"Daddy’s home, explain C++" atTime:32] isEqual:@"explain C++"], @"command punctuation is preserved");
        puts("Wake gate checks passed");
    }
}

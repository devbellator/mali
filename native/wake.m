#import "wake.h"

@implementation QSWakeGate {
    NSTimeInterval _deadline;
}
- (BOOL)armed { return _deadline > 0; }
- (void)reset { _deadline = 0; }
- (NSString *)consume:(NSString *)transcript atTime:(NSTimeInterval)now {
    if (now >= _deadline) _deadline = 0;
    NSRegularExpression *phrase = [NSRegularExpression regularExpressionWithPattern:@"\\bdaddy(?:['’]?s|\\s+is)\\s+home\\b" options:NSRegularExpressionCaseInsensitive error:nil];
    NSTextCheckingResult *match = [phrase firstMatchInString:transcript options:0 range:NSMakeRange(0, transcript.length)];
    NSString *command = nil;
    if (match) {
        _deadline = now + 12;
        command = [transcript substringFromIndex:NSMaxRange(match.range)];
        NSCharacterSet *separators = [NSCharacterSet characterSetWithCharactersInString:@" \t\r\n,:;.?!—–-"];
        NSRange start = [command rangeOfCharacterFromSet:separators.invertedSet];
        command = start.location == NSNotFound ? nil : [command substringFromIndex:start.location];
    } else if (_deadline > now) {
        command = transcript;
    }
    command = [command stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
    if (command.length == 0) return nil;
    _deadline = 0;
    return command;
}
@end

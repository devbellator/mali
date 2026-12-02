#import "pocket.h"
#import <AVFoundation/AVFoundation.h>

static const NSUInteger maxAudioBytes = 32 * 1024 * 1024;

@interface MaliPocketVoice () <NSURLSessionDataDelegate, AVAudioPlayerDelegate>
@property(nonatomic) NSURLSession *session;
@property(nonatomic) NSURLSessionDataTask *task;
@property(nonatomic) NSMutableData *audio;
@property(nonatomic) AVAudioPlayer *player;
@property(nonatomic, copy) void (^completion)(NSString *);
@end

@implementation MaliPocketVoice
- (BOOL)active { return self.completion != nil; }

- (void)speak:(NSString *)text completion:(void (^)(NSString *))completion {
    [self stop];
    self.completion = completion;
    NSCharacterSet *unreserved = [NSCharacterSet characterSetWithCharactersInString:@"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~"];
    NSString *encoded = [text stringByAddingPercentEncodingWithAllowedCharacters:unreserved];
    NSMutableURLRequest *request = [NSMutableURLRequest requestWithURL:[NSURL URLWithString:@"http://127.0.0.1:7984/tts"]];
    request.HTTPMethod = @"POST";
    [request setValue:@"application/x-www-form-urlencoded" forHTTPHeaderField:@"Content-Type"];
    request.HTTPBody = [[@"text=" stringByAppendingString:encoded] dataUsingEncoding:NSUTF8StringEncoding];
    NSURLSessionConfiguration *config = NSURLSessionConfiguration.ephemeralSessionConfiguration;
    config.connectionProxyDictionary = @{@"HTTPEnable": @NO, @"HTTPSEnable": @NO, @"SOCKSEnable": @NO,
                                         @"ProxyAutoConfigEnable": @NO, @"ProxyAutoDiscoveryEnable": @NO};
    config.timeoutIntervalForResource = 180;
    self.session = [NSURLSession sessionWithConfiguration:config delegate:self delegateQueue:NSOperationQueue.mainQueue];
    self.audio = [NSMutableData data];
    self.task = [self.session dataTaskWithRequest:request];
    [self.task resume];
}

- (void)stop {
    self.completion = nil;
    [self.session invalidateAndCancel];
    self.session = nil;
    self.task = nil;
    self.audio = nil;
    self.player.delegate = nil;
    [self.player stop];
    self.player = nil;
}

- (void)finish:(NSString *)error {
    void (^completion)(NSString *) = self.completion;
    [self stop];
    if (completion) completion(error);
}

- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task
    willPerformHTTPRedirection:(NSHTTPURLResponse *)response newRequest:(NSURLRequest *)request
    completionHandler:(void (^)(NSURLRequest *))completionHandler {
    completionHandler(nil);
}

- (void)URLSession:(NSURLSession *)session dataTask:(NSURLSessionDataTask *)task
    didReceiveResponse:(NSURLResponse *)response completionHandler:(void (^)(NSURLSessionResponseDisposition))completionHandler {
    if (task != self.task) { completionHandler(NSURLSessionResponseCancel); return; }
    NSHTTPURLResponse *http = (NSHTTPURLResponse *)response;
    if (http.statusCode != 200 || ![http.MIMEType isEqualToString:@"audio/wav"]) {
        completionHandler(NSURLSessionResponseCancel);
        [self finish:@"Pocket TTS did not return WAV audio. Check the local server."];
        return;
    }
    completionHandler(NSURLSessionResponseAllow);
}

- (void)URLSession:(NSURLSession *)session dataTask:(NSURLSessionDataTask *)task didReceiveData:(NSData *)data {
    if (task != self.task) return;
    if (data.length > maxAudioBytes - self.audio.length) {
        [self finish:@"Spoken reply is too long. Ask for a shorter answer."];
        return;
    }
    [self.audio appendData:data];
}

- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task didCompleteWithError:(NSError *)error {
    if (task != self.task) return;
    if (error) { [self finish:@"Could not reach Pocket TTS. Start it on 127.0.0.1:7984."]; return; }
    [session finishTasksAndInvalidate];
    self.session = nil;
    self.task = nil;
    uint8_t *bytes = self.audio.mutableBytes;
    if (self.audio.length <= 44 || memcmp(bytes, "RIFF", 4) || memcmp(bytes + 8, "WAVEfmt ", 8) || memcmp(bytes + 36, "data", 4)) {
        [self finish:@"Pocket TTS returned an unreadable WAV file."];
        return;
    }
    // Pocket TTS streams a PCM WAV with placeholder lengths until the connection closes.
    uint32_t riffSize = CFSwapInt32HostToLittle((uint32_t)self.audio.length - 8);
    uint32_t dataSize = CFSwapInt32HostToLittle((uint32_t)self.audio.length - 44);
    memcpy(bytes + 4, &riffSize, sizeof(riffSize));
    memcpy(bytes + 40, &dataSize, sizeof(dataSize));
    self.player = [[AVAudioPlayer alloc] initWithData:self.audio fileTypeHint:AVFileTypeWAVE error:NULL];
    self.audio = nil;
    self.player.delegate = self;
    if (![self.player play]) [self finish:@"Could not play Pocket TTS audio. Check your sound output."];
}

- (void)audioPlayerDidFinishPlaying:(AVAudioPlayer *)player successfully:(BOOL)success {
    if (player == self.player) [self finish:success ? nil : @"Pocket TTS playback was interrupted."];
}

- (void)audioPlayerDecodeErrorDidOccur:(AVAudioPlayer *)player error:(NSError *)error {
    if (player == self.player) [self finish:@"Could not decode Pocket TTS audio."];
}
@end

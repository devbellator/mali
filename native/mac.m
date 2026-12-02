#import <AppKit/AppKit.h>
#import <AVFoundation/AVFoundation.h>
#import <Speech/Speech.h>
#import <ServiceManagement/ServiceManagement.h>
#import "pocket.h"
#import "wake.h"

@interface QSNative : NSObject <AVSpeechSynthesizerDelegate, NSMenuDelegate>
@property(nonatomic) NSStatusItem *item;
@property(nonatomic) NSMenuItem *statusItem;
@property(nonatomic) NSMenuItem *listenItem;
@property(nonatomic) NSMenuItem *loginItem;
@property(nonatomic) NSString *status;
@property(nonatomic) AVAudioEngine *engine;
@property(nonatomic) SFSpeechRecognizer *recognizer;
@property(nonatomic) SFSpeechAudioBufferRecognitionRequest *request;
@property(nonatomic) SFSpeechRecognitionTask *task;
@property(nonatomic) AVSpeechSynthesizer *speaker;
@property(nonatomic) MaliPocketVoice *pocket;
@property(nonatomic) QSWakeGate *gate;
@property(nonatomic) NSTimer *silenceTimer;
@property(nonatomic) NSTimer *sessionTimer;
@property(nonatomic) NSString *transcript;
@property(nonatomic) NSUInteger generation;
@property(nonatomic) NSUInteger retries;
@property(nonatomic) BOOL wanted;
@property(nonatomic) BOOL busy;
@property(nonatomic) BOOL tapped;
@property(nonatomic) void (*command)(const char *);
@property(nonatomic) void (*quit)(void);
- (void)start;
@end

@implementation QSNative
- (void)setMessage:(NSString *)message {
    self.status = message;
    self.statusItem.title = message.length > 78 ? [[message substringToIndex:75] stringByAppendingString:@"…"] : message;
    self.item.button.toolTip = message;
    NSString *symbol = self.wanted ? @"waveform.circle.fill" : @"text.bubble";
    NSImage *icon = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:@"Mali"];
    icon.template = YES;
    self.item.button.image = icon;
    self.item.button.title = icon ? @"" : @"M";
    self.listenItem.title = self.wanted ? @"Pause listening" : @"Listen for “Daddy’s home”";
    self.listenItem.state = self.wanted ? NSControlStateValueOn : NSControlStateValueOff;
}
- (void)show:(id)sender {
    [NSApp unhide:nil];
    if (@available(macOS 14.0, *)) [NSApp activate];
    else [NSApp activateIgnoringOtherApps:YES];
    for (NSWindow *window in NSApp.windows) {
        if (window.canBecomeMainWindow) { [window makeKeyAndOrderFront:nil]; break; }
    }
}
- (void)stopCapture {
    self.generation++;
    [self.silenceTimer invalidate]; self.silenceTimer = nil;
    [self.sessionTimer invalidate]; self.sessionTimer = nil;
    [self.engine stop];
    if (self.tapped) { [self.engine.inputNode removeTapOnBus:0]; self.tapped = NO; }
    [self.request endAudio];
    [self.task cancel]; self.task = nil; self.request = nil;
    self.transcript = nil;
}
- (void)fail:(NSString *)message {
    [self stopCapture];
    self.wanted = NO;
    [self.gate reset];
    [[NSUserDefaults standardUserDefaults] setBool:NO forKey:@"QSListening"];
    [self setMessage:message];
}
- (void)finishSegment {
    NSString *transcript = self.transcript;
    [self stopCapture];
    NSString *command = [self.gate consume:transcript ?: @"" atTime:NSProcessInfo.processInfo.systemUptime];
    if (command.length) {
        self.busy = YES;
        [self setMessage:@"Working on your voice command…"];
        if (self.command) self.command(command.UTF8String);
    } else {
        [self start];
    }
}
- (void)start {
    if (!self.wanted || self.busy || self.speaker.isSpeaking || self.pocket.active) return;
    if ([SFSpeechRecognizer authorizationStatus] != SFSpeechRecognizerAuthorizationStatusAuthorized || [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio] != AVAuthorizationStatusAuthorized) {
        [self fail:@"Microphone and Speech permissions required. Enable listening to retry."]; return;
    }
    [self stopCapture];
    if (!self.engine) self.engine = [AVAudioEngine new];
    if (!self.recognizer) self.recognizer = [[SFSpeechRecognizer alloc] initWithLocale:[NSLocale localeWithLocaleIdentifier:@"en-US"]];
    if (!self.recognizer.supportsOnDeviceRecognition || !self.recognizer.available) {
        [self fail:@"On-device English recognition unavailable. Check macOS speech downloads."]; return;
    }
    self.request = [SFSpeechAudioBufferRecognitionRequest new];
    self.request.requiresOnDeviceRecognition = YES;
    self.request.shouldReportPartialResults = YES;
    self.request.taskHint = SFSpeechRecognitionTaskHintDictation;
    self.request.contextualStrings = @[@"Daddy's home"];
    SFSpeechAudioBufferRecognitionRequest *request = self.request;
    AVAudioInputNode *input = self.engine.inputNode;
    AVAudioFormat *format = [input outputFormatForBus:0];
    if (format.sampleRate == 0 || format.channelCount == 0) {
        [self fail:@"No microphone available. Enable listening after connecting one."]; return;
    }
    AVAudioNodeTapBlock tap = ^(AVAudioPCMBuffer *buffer, AVAudioTime *time __unused) { [request appendAudioPCMBuffer:buffer]; };
    NSError *error = nil;
#if __MAC_OS_X_VERSION_MAX_ALLOWED >= 270000
    if (@available(macOS 27.0, *)) {
        if (![input installTapOnBus:0 bufferSize:4096 format:format error:&error block:tap]) {
            [self fail:error.localizedDescription ?: @"Could not open the microphone."]; return;
        }
    } else
#endif
    {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
        @try { [input installTapOnBus:0 bufferSize:4096 format:format block:tap]; }
        @catch (NSException *exception) { [self fail:@"Audio input changed. Reconnect your microphone and enable listening again."]; return; }
#pragma clang diagnostic pop
    }
    self.tapped = YES;
    [self.engine prepare];
    if (![self.engine startAndReturnError:&error]) { [self fail:[@"Microphone: " stringByAppendingString:error.localizedDescription ?: @"could not start"]]; return; }
    NSUInteger generation = self.generation;
    __weak QSNative *weakSelf = self;
    self.task = [self.recognizer recognitionTaskWithRequest:request resultHandler:^(SFSpeechRecognitionResult *result, NSError *error) {
        dispatch_async(dispatch_get_main_queue(), ^{
            QSNative *strong = weakSelf;
            if (!strong || generation != strong.generation || !strong.wanted) return;
            if (result) {
                strong.retries = 0;
                NSString *text = result.bestTranscription.formattedString;
                if (![strong.transcript isEqualToString:text]) {
                    strong.transcript = text;
                    [strong.silenceTimer invalidate];
                    strong.silenceTimer = [NSTimer scheduledTimerWithTimeInterval:1.4 repeats:NO block:^(NSTimer *timer __unused) { if (generation == strong.generation) [strong finishSegment]; }];
                }
                if (result.isFinal) { [strong finishSegment]; return; }
            }
            if (error) {
                if ([error.domain isEqualToString:@"kAFAssistantErrorDomain"] && error.code == 1110) {
                    [strong finishSegment]; return;
                }
                [strong stopCapture];
                if (++strong.retries <= 2) {
                    NSUInteger retryGeneration = strong.generation;
                    [strong setMessage:@"Restarting local listening…"];
                    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), dispatch_get_main_queue(), ^{
                        if (retryGeneration == strong.generation) [strong start];
                    });
                } else [strong fail:[@"Listening stopped: " stringByAppendingString:error.localizedDescription]];
            }
        });
    }];
    self.sessionTimer = [NSTimer scheduledTimerWithTimeInterval:self.gate.armed ? 12 : 50 repeats:NO block:^(NSTimer *timer __unused) { if (generation == self.generation) [self finishSegment]; }];
    [self setMessage:self.gate.armed ? @"Ready for your command (12 seconds)…" : @"Listening locally for “Daddy’s home”…"];
}
- (void)enableWithPermission {
    [SFSpeechRecognizer requestAuthorization:^(SFSpeechRecognizerAuthorizationStatus auth) {
        dispatch_async(dispatch_get_main_queue(), ^{
            if (!self.wanted) return;
            if (auth != SFSpeechRecognizerAuthorizationStatusAuthorized) { [self fail:@"Speech permission denied. Enable it in System Settings → Privacy & Security."]; return; }
            [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted) {
                dispatch_async(dispatch_get_main_queue(), ^{
                    if (!self.wanted) return;
                    if (!granted) { [self fail:@"Microphone permission denied. Enable it in System Settings → Privacy & Security."]; return; }
                    [[NSUserDefaults standardUserDefaults] setBool:YES forKey:@"QSListening"];
                    [self start];
                });
            }];
        });
    }];
}
- (void)toggleListening:(id)sender {
    self.wanted = !self.wanted;
    if (!self.wanted) {
        [[NSUserDefaults standardUserDefaults] setBool:NO forKey:@"QSListening"];
        [self stopCapture]; [self.gate reset];
        [self setMessage:@"Listening paused"];
    } else { self.retries = 0; [self setMessage:@"Requesting microphone and Speech permission…"]; [self enableWithPermission]; }
}
- (NSArray<AVSpeechSynthesisVoice *> *)personalVoices {
    NSMutableArray *voices = [NSMutableArray new];
    if (@available(macOS 14.0, *)) {
        if (AVSpeechSynthesizer.personalVoiceAuthorizationStatus == AVSpeechSynthesisPersonalVoiceAuthorizationStatusAuthorized) {
            for (AVSpeechSynthesisVoice *voice in AVSpeechSynthesisVoice.speechVoices) {
                if (voice.voiceTraits & AVSpeechSynthesisVoiceTraitIsPersonalVoice) [voices addObject:voice];
            }
        }
    }
    return voices;
}
- (AVSpeechSynthesisVoice *)personalVoice {
    NSArray *voices = [self personalVoices];
    NSString *chosen = [NSUserDefaults.standardUserDefaults stringForKey:@"QSPersonalVoiceID"];
    if (!chosen) return voices.firstObject;
    for (AVSpeechSynthesisVoice *voice in voices) if ([voice.identifier isEqualToString:chosen]) return voice;
    return nil;
}
- (void)selectVoice:(NSString *)mode message:(NSString *)message {
    BOOL interrupted = self.pocket.active;
    [self.pocket stop];
    [self.speaker stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
    [NSUserDefaults.standardUserDefaults setObject:mode forKey:@"QSVoice"];
    [self setMessage:message];
    if (interrupted) [self resumeAfterSpeech];
}
- (void)voiceOff:(id)sender { [self selectVoice:@"off" message:@"Spoken replies off"]; }
- (void)systemVoice:(id)sender { [self selectVoice:@"system" message:@"Spoken replies: system voice"]; }
- (void)speakWithPocket:(NSString *)text {
    [self stopCapture];
    [self setMessage:@"Speaking with local Pocket TTS…"];
    [self.pocket speak:text completion:^(NSString *error) {
        if (error) {
            [self start];
            [self setMessage:error];
        } else if (self.wanted) {
            [self resumeAfterSpeech];
        } else {
            [self setMessage:@"Pocket TTS ready · listening paused"];
        }
    }];
}
- (void)pocketVoice:(id)sender {
    [self selectVoice:@"pocket" message:@"Spoken replies: local Pocket TTS"];
    if (!self.busy) [self speakWithPocket:@"Hi, I'm Mali."];
}
- (void)personal:(id)sender {
    if (@available(macOS 14.0, *)) {
        [AVSpeechSynthesizer requestPersonalVoiceAuthorizationWithCompletionHandler:^(AVSpeechSynthesisPersonalVoiceAuthorizationStatus status) {
            dispatch_async(dispatch_get_main_queue(), ^{
                NSArray<AVSpeechSynthesisVoice *> *voices = [self personalVoices];
                if (voices.count) {
                    AVSpeechSynthesisVoice *chosen = voices.firstObject;
                    if (voices.count > 1) {
                        [self show:nil];
                        NSAlert *alert = [NSAlert new];
                        alert.messageText = @"Choose your Personal Voice";
                        NSPopUpButton *picker = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(0, 0, 260, 28) pullsDown:NO];
                        for (AVSpeechSynthesisVoice *voice in voices) {
                            NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:voice.name action:nil keyEquivalent:@""];
                            [picker.menu addItem:item];
                        }
                        alert.accessoryView = picker;
                        [alert addButtonWithTitle:@"Use Voice"];
                        [alert addButtonWithTitle:@"Cancel"];
                        if (alert.runModal != NSAlertFirstButtonReturn) return;
                        chosen = voices[picker.indexOfSelectedItem];
                    }
                    [NSUserDefaults.standardUserDefaults setObject:chosen.identifier forKey:@"QSPersonalVoiceID"];
                    [self selectVoice:@"personal" message:@"Spoken replies: your Personal Voice"];
                } else {
                    [self setMessage:status == AVSpeechSynthesisPersonalVoiceAuthorizationStatusDenied ? @"Personal Voice permission denied. Check Accessibility → Speech in Settings." : @"Create a Personal Voice in System Settings → Accessibility → Speech."];
                    [self show:nil];
                }
            });
        }];
    } else [self setMessage:@"Personal Voice requires macOS 14 or newer and supported hardware."];
}
- (void)personalSettings:(id)sender { [NSWorkspace.sharedWorkspace openURL:[NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.universalaccess"]]; }
- (void)menuWillOpen:(NSMenu *)menu {
    NSString *mode = [NSUserDefaults.standardUserDefaults stringForKey:@"QSVoice"] ?: @"off";
    for (NSMenuItem *item in menu.itemArray) {
        if (item.action == @selector(voiceOff:)) item.state = [mode isEqualToString:@"off"] ? NSControlStateValueOn : NSControlStateValueOff;
        if (item.action == @selector(systemVoice:)) item.state = [mode isEqualToString:@"system"] ? NSControlStateValueOn : NSControlStateValueOff;
        if (item.action == @selector(personal:)) item.state = [mode isEqualToString:@"personal"] ? NSControlStateValueOn : NSControlStateValueOff;
        if (item.action == @selector(pocketVoice:)) item.state = [mode isEqualToString:@"pocket"] ? NSControlStateValueOn : NSControlStateValueOff;
    }
    if (@available(macOS 13.0, *)) {
        SMAppServiceStatus status = SMAppService.mainAppService.status;
        self.loginItem.state = status == SMAppServiceStatusEnabled ? NSControlStateValueOn : NSControlStateValueOff;
        self.loginItem.title = status == SMAppServiceStatusRequiresApproval ? @"Approve Open at Login…" : @"Open at Login";
    }
}
- (void)toggleLogin:(id)sender {
    if (@available(macOS 13.0, *)) {
        SMAppService *service = SMAppService.mainAppService;
        if (service.status == SMAppServiceStatusRequiresApproval) { [SMAppService openSystemSettingsLoginItems]; return; }
        NSError *error = nil;
        BOOL ok = service.status == SMAppServiceStatusEnabled ? [service unregisterAndReturnError:&error] : [service registerAndReturnError:&error];
        if (!ok) {
            [self setMessage:@"For Open at Login, move Mali to Applications and add it in Login Items."];
            [SMAppService openSystemSettingsLoginItems];
        } else if (service.status == SMAppServiceStatusRequiresApproval) { [SMAppService openSystemSettingsLoginItems]; }
    }
}
- (void)quitApp:(id)sender { [self show:nil]; self.wanted = NO; [self stopCapture]; [self.pocket stop]; [self.speaker stopSpeakingAtBoundary:AVSpeechBoundaryImmediate]; if (self.quit) self.quit(); }
- (void)speechSynthesizer:(AVSpeechSynthesizer *)synthesizer didFinishSpeechUtterance:(AVSpeechUtterance *)utterance { [self resumeAfterSpeech]; }
- (void)speechSynthesizer:(AVSpeechSynthesizer *)synthesizer didCancelSpeechUtterance:(AVSpeechUtterance *)utterance { [self resumeAfterSpeech]; }
- (void)resumeAfterSpeech {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 500 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{ if (!self.engine.isRunning) [self start]; });
}
- (void)reply:(NSString *)text success:(BOOL)success {
    self.busy = NO;
    NSString *mode = [[NSUserDefaults standardUserDefaults] stringForKey:@"QSVoice"];
    if (success && text.length && [mode isEqualToString:@"pocket"]) {
        [self speakWithPocket:text];
        return;
    }
    AVSpeechSynthesisVoice *voice = [mode isEqualToString:@"personal"] ? [self personalVoice] : [AVSpeechSynthesisVoice voiceWithLanguage:@"en-US"];
    if (success && ![mode isEqualToString:@"off"] && mode && voice && text.length) {
        [self stopCapture];
        AVSpeechUtterance *utterance = [AVSpeechUtterance speechUtteranceWithString:text];
        utterance.voice = voice;
        [self setMessage:@"Speaking reply…"];
        [self.speaker speakUtterance:utterance];
    } else {
        if (self.wanted) [self start];
        if (!success) [self setMessage:[@"Command failed: " stringByAppendingString:text]];
        else if ([mode isEqualToString:@"personal"] && !voice) [self setMessage:@"Personal Voice unavailable. Check voice options."];
        else if (!self.wanted) [self setMessage:@"Ready · listening paused"];
    }
}
@end

static QSNative *native;
static NSMenuItem *QSMenu(NSMenu *menu, NSString *title, SEL action) {
    NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:action keyEquivalent:@""];
    item.target = native; [menu addItem:item]; return item;
}
void qs_install(void (*command)(const char *), void (*quit)(void)) {
    if (native) return;
    native = [QSNative new]; native.command = command; native.quit = quit;
    native.gate = [QSWakeGate new]; native.speaker = [AVSpeechSynthesizer new]; native.speaker.delegate = native;
    native.pocket = [MaliPocketVoice new];
    native.item = [NSStatusBar.systemStatusBar statusItemWithLength:NSVariableStatusItemLength];
    NSMenu *menu = [[NSMenu alloc] initWithTitle:@"Mali"];
    menu.delegate = native;
    native.statusItem = QSMenu(menu, @"Ready · listening paused", nil);
    [menu addItem:NSMenuItem.separatorItem];
    QSMenu(menu, @"Open Mali", @selector(show:));
    native.listenItem = QSMenu(menu, @"Listen for “Daddy’s home”", @selector(toggleListening:));
    [menu addItem:NSMenuItem.separatorItem];
    QSMenu(menu, @"Spoken replies off", @selector(voiceOff:));
    QSMenu(menu, @"Use system voice", @selector(systemVoice:));
    QSMenu(menu, @"Use my Personal Voice…", @selector(personal:));
    QSMenu(menu, @"Use local Pocket TTS", @selector(pocketVoice:));
    QSMenu(menu, @"Create / manage Personal Voice…", @selector(personalSettings:));
    [menu addItem:NSMenuItem.separatorItem];
    if (@available(macOS 13.0, *)) native.loginItem = QSMenu(menu, @"Open at Login", @selector(toggleLogin:));
    QSMenu(menu, @"Quit Mali", @selector(quitApp:));
    native.item.menu = menu;
    [native setMessage:@"Ready · listening paused"];
    if ([[NSUserDefaults standardUserDefaults] boolForKey:@"QSListening"]) {
        native.wanted = YES;
        [native start];
    }
}
void qs_hide(void) { [NSApp hide:nil]; }
void qs_reply(const char *text, bool success) {
    NSString *copy = text ? [[NSString alloc] initWithUTF8String:text] : @"";
    dispatch_async(dispatch_get_main_queue(), ^{ [native reply:copy ?: @"" success:success]; });
}
const char *qs_voice_status(void) { return native.status.UTF8String ?: "Voice unavailable"; }
void qs_voice_options(void) { [native.item.button performClick:nil]; }

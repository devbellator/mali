#import <AppKit/AppKit.h>
#import <Sparkle/Sparkle.h>

extern bool mali_tasks_running(void);

@interface MaliUpdateDelegate : NSObject <SPUUpdaterDelegate>
@end

@implementation MaliUpdateDelegate
- (BOOL)updater:(SPUUpdater *)updater shouldPostponeRelaunchForUpdate:(SUAppcastItem *)item
    untilInvokingBlock:(void (^)(void))install {
    if (!mali_tasks_running()) return NO;
    [NSTimer scheduledTimerWithTimeInterval:1 repeats:YES block:^(NSTimer *timer) {
        if (!mali_tasks_running()) {
            [timer invalidate];
            install();
        }
    }];
    return YES;
}
@end

@interface MaliUpdaterController : SPUStandardUpdaterController
@end

@implementation MaliUpdaterController
- (void)checkForUpdates:(id)sender {
    [NSApp unhide:nil];
    if (@available(macOS 14.0, *)) [NSApp activate];
    else [NSApp activateIgnoringOtherApps:YES];
    [super checkForUpdates:sender];
}
@end

static SPUStandardUpdaterController *controller;
static MaliUpdateDelegate *updateDelegate;

void mali_install_updater(NSMenu *menu) {
    updateDelegate = [MaliUpdateDelegate new];
    controller = [[MaliUpdaterController alloc] initWithStartingUpdater:YES
        updaterDelegate:updateDelegate userDriverDelegate:nil];
    NSMenuItem *check = [menu addItemWithTitle:@"Check for Updates…"
                                        action:@selector(checkForUpdates:) keyEquivalent:@""];
    check.target = controller;
}

bool mali_can_check_for_updates(void) { return controller.updater.canCheckForUpdates; }
void mali_check_for_updates(void) { [controller checkForUpdates:nil]; }
bool mali_automatic_update_checks(void) { return controller.updater.automaticallyChecksForUpdates; }
void mali_set_automatic_update_checks(bool enabled) {
    controller.updater.automaticallyChecksForUpdates = enabled;
}

// The standard Quit menu and Dock both ask NSApplication to terminate.
// Tao observes applicationWillTerminate, which is too late to wait for IPC.
// Supply only the missing optional decision on the existing app delegate.
#import <AppKit/AppKit.h>
#import <objc/runtime.h>
#include <stdbool.h>

// Values match the Rust Decision discriminants.
static uint8_t (*begin_quit)(void);

void db900_reply_quit(bool allow) {
    if ([NSThread isMainThread]) {
        [NSApp replyToApplicationShouldTerminate:allow];
    } else {
        dispatch_async(dispatch_get_main_queue(), ^{
            [NSApp replyToApplicationShouldTerminate:allow];
        });
    }
}

static NSApplicationTerminateReply shouldTerminate(id self, SEL command, NSApplication *sender) {
    (void)self;
    (void)command;
    (void)sender;
    switch (begin_quit()) {
        case 0: return NSTerminateNow;
        case 1: return NSTerminateLater;
        default: return NSTerminateCancel;
    }
}

bool db900_install_quit_guard(uint8_t (*callback)(void)) {
    if (![NSThread isMainThread] || callback == NULL || begin_quit != NULL) {
        return false;
    }
    id<NSApplicationDelegate> delegate = NSApp.delegate;
    SEL decision = @selector(applicationShouldTerminate:);
    struct objc_method_description method =
        protocol_getMethodDescription(@protocol(NSApplicationDelegate), decision, NO, YES);
    if (!delegate || [delegate respondsToSelector:decision] || !method.types ||
        !class_addMethod([delegate class], decision, (IMP)shouldTerminate, method.types)) {
        return false;
    }
    begin_quit = callback;
    // Refresh AppKit's cached optional delegate methods. Keep Tao's delegate
    // and every existing method, including its termination notification.
    NSApp.delegate = nil;
    NSApp.delegate = delegate;
    return true;
}

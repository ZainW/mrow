// What Mrow asks of the Mac around its windows: notifications, the count on the Dock icon, the menu
// bar, light or dark, reduced motion, a folder from the open panel, and to be told when the Dock icon
// is clicked or something asks the app to quit. pkg/desktop/mac.blood binds it.
//
// Everything here runs on the main thread but the notification centre's callbacks, which come on
// queues of its own: they reach the app through `happened`, like the rest, and never touch AppKit.
#if !__has_feature(objc_arc)
#error "pkg/ui/mac requires -fobjc-arc"
#endif
#import <Cocoa/Cocoa.h>
#import <UserNotifications/UserNotifications.h>
#include <math.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <string.h>
#include "ui_abi.h"

static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
// Oldest first, each a letter and its words with a NUL between them (pkg/desktop/mac.blood).
static NSMutableArray<NSData *> *g_happened;
static bool g_started = false;

static NSString *str(const uint8_t *bytes, uint64_t len) {
    if (!bytes || len == 0u) return @"";
    return [[NSString alloc] initWithBytes:bytes length:(NSUInteger)len encoding:NSUTF8StringEncoding] ?: @"";
}

static void happened(char kind, NSArray<NSString *> *words) {
    NSMutableData *said = [NSMutableData dataWithBytes:&kind length:1];
    for (NSUInteger i = 0; i < words.count; i++) {
        if (i > 0) [said appendBytes:"" length:1];
        // A word with a NUL of its own would be read as two.
        NSString *word = [words[i] stringByReplacingOccurrencesOfString:@"\0" withString:@""];
        [said appendData:[word dataUsingEncoding:NSUTF8StringEncoding] ?: [NSData data]];
    }
    pthread_mutex_lock(&g_mu);
    if (!g_happened) g_happened = [NSMutableArray array];
    [g_happened addObject:said];
    pthread_mutex_unlock(&g_mu);
    ui_shell_wake();
}

uint64_t blood_mac_desk_next(uint8_t *out, uint64_t cap) {
    pthread_mutex_lock(&g_mu);
    NSData *said = g_happened.firstObject;
    uint64_t len = said.length;
    if (len > 0u && len <= cap && out) {
        memcpy(out, said.bytes, len);
        [g_happened removeObjectAtIndex:0];
    }
    pthread_mutex_unlock(&g_mu);
    return len;
}

// MARK: Light, dark, motion, the caret

// The system's own setting, whatever this app's appearance is set to.
static bool system_dark(void) {
    NSString *style = [NSUserDefaults.standardUserDefaults stringForKey:@"AppleInterfaceStyle"];
    return [style isKindOfClass:NSString.class] && [style caseInsensitiveCompare:@"Dark"] == NSOrderedSame;
}

static double blink_ms(NSString *key) {
    id set = [NSUserDefaults.standardUserDefaults objectForKey:key];
    return [set respondsToSelector:@selector(doubleValue)] ? [set doubleValue] : 560.0;
}

static void say_blink(void) {
    double on = blink_ms(@"NSTextInsertionPointBlinkPeriodOn");
    double off = blink_ms(@"NSTextInsertionPointBlinkPeriodOff");
    bool blinks = isfinite(on) && isfinite(off) && on > 0.0 && off > 0.0;
    long half = blinks ? lround(fmin(fmax((on + off) / 2.0, 100.0), 60000.0)) : 0;
    happened('b', @[[NSString stringWithFormat:@"%ld", half]]);
}

@interface MrowDesk : NSObject <UNUserNotificationCenterDelegate>
- (void)themeChanged:(NSNotification *)n;
- (void)displayChanged:(NSNotification *)n;
- (void)picked:(NSMenuItem *)item;
- (void)quitAsked:(NSAppleEventDescriptor *)event reply:(NSAppleEventDescriptor *)reply;
@end

static MrowDesk *g_desk;

@implementation MrowDesk
- (void)themeChanged:(NSNotification *)n {
    (void)n;
    happened('d', @[system_dark() ? @"1" : @"0"]);
}
- (void)displayChanged:(NSNotification *)n {
    (void)n;
    happened('r', @[NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion ? @"1" : @"0"]);
}
- (void)picked:(NSMenuItem *)item {
    if ([item.representedObject isKindOfClass:NSString.class]) happened('m', @[item.representedObject]);
}
// The Dock's Quit, a log out, a restart. Answering normally says the app is on its way, where
// refusing to terminate, as -applicationShouldTerminate: would have to, calls the log out off.
- (void)quitAsked:(NSAppleEventDescriptor *)event reply:(NSAppleEventDescriptor *)reply {
    (void)event;
    (void)reply;
    happened('q', @[]);
}
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions))done {
    (void)center;
    (void)notification;
    // Shown even while the app is in front.
    done(UNNotificationPresentationOptionList | UNNotificationPresentationOptionBanner);
}
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
    didReceiveNotificationResponse:(UNNotificationResponse *)response
             withCompletionHandler:(void (^)(void))done {
    (void)center;
    if ([response.actionIdentifier isEqualToString:UNNotificationDefaultActionIdentifier]) {
        happened('c', @[response.notification.request.identifier]);
    }
    done();
}
@end

// MARK: Notifications

// macOS shows notifications for an app in a bundle, and the centre throws outside one.
static bool bundled(void) {
    NSBundle *b = NSBundle.mainBundle;
    return b.bundleIdentifier.length > 0 && [b.bundlePath hasSuffix:@".app"];
}

// The newest post of each request, and of a request closed since: permission is asked for with
// each post and answered later, and a post that something newer replaced isn't shown.
static NSMutableDictionary<NSString *, NSNumber *> *g_posts;
static uint64_t g_post_seq = 0;

static uint64_t next_post(NSString *request) {
    pthread_mutex_lock(&g_mu);
    if (!g_posts) g_posts = [NSMutableDictionary dictionary];
    uint64_t seq = ++g_post_seq;
    g_posts[request] = @(seq);
    pthread_mutex_unlock(&g_mu);
    return seq;
}

void blood_mac_desk_post(const uint8_t *request, uint64_t request_len, const uint8_t *title, uint64_t title_len,
                         const uint8_t *body, uint64_t body_len) {
    if (!g_started || !bundled()) return;
    @autoreleasepool {
        NSString *rid = str(request, request_len);
        UNMutableNotificationContent *content = [[UNMutableNotificationContent alloc] init];
        content.title = str(title, title_len);
        content.body = str(body, body_len);
        uint64_t seq = next_post(rid);
        UNUserNotificationCenter *center = UNUserNotificationCenter.currentNotificationCenter;
        // The badge is asked for with them, or macOS may hide the count the Dock icon carries.
        [center requestAuthorizationWithOptions:UNAuthorizationOptionBadge | UNAuthorizationOptionAlert
                              completionHandler:^(BOOL granted, NSError *error) {
            (void)error;
            if (!granted) return;
            pthread_mutex_lock(&g_mu);
            // Added under the lock, so a close can't land between the look and the post.
            if (g_posts[rid].unsignedLongLongValue == seq) {
                [g_posts removeObjectForKey:rid];
                [center addNotificationRequest:[UNNotificationRequest requestWithIdentifier:rid content:content trigger:nil]
                         withCompletionHandler:nil];
            }
            pthread_mutex_unlock(&g_mu);
        }];
    }
}

void blood_mac_desk_close(const uint8_t *request, uint64_t len) {
    if (!g_started || !bundled()) return;
    @autoreleasepool {
        NSString *rid = str(request, len);
        UNUserNotificationCenter *center = UNUserNotificationCenter.currentNotificationCenter;
        pthread_mutex_lock(&g_mu);
        [g_posts removeObjectForKey:rid];
        [center removePendingNotificationRequestsWithIdentifiers:@[rid]];
        [center removeDeliveredNotificationsWithIdentifiers:@[rid]];
        pthread_mutex_unlock(&g_mu);
    }
}

float blood_mac_desk_main_height(void) {
    @autoreleasepool {
        return (float)NSScreen.screens.firstObject.frame.size.height;
    }
}

void blood_mac_desk_badge(uint64_t count) {
    if (!g_started) return;
    @autoreleasepool {
        NSApp.dockTile.badgeLabel = count > 0u ? [NSString stringWithFormat:@"%llu", count] : nil;
    }
}

// MARK: A folder

static NSMutableDictionary<NSString *, NSOpenPanel *> *g_panels;

void blood_mac_desk_pick(const uint8_t *request, uint64_t request_len, const uint8_t *title, uint64_t title_len,
                         const uint8_t *folder, uint64_t folder_len) {
    if (!g_started) return;
    @autoreleasepool {
        NSString *rid = str(request, request_len);
        if (!g_panels) g_panels = [NSMutableDictionary dictionary];
        if (g_panels[rid]) {
            [g_panels[rid] makeKeyAndOrderFront:nil];
            return;
        }
        NSOpenPanel *panel = [NSOpenPanel openPanel];
        panel.canChooseFiles = NO;
        panel.canChooseDirectories = YES;
        panel.canCreateDirectories = YES;
        panel.allowsMultipleSelection = NO;
        // An open panel's title bar isn't drawn, so the words go over the list too.
        panel.title = str(title, title_len);
        panel.message = panel.title;
        NSString *at = str(folder, folder_len);
        if (at.length > 0) panel.directoryURL = [NSURL fileURLWithPath:at isDirectory:YES];
        g_panels[rid] = panel;
        void (^done)(NSModalResponse) = ^(NSModalResponse response) {
            // One stopped is out of the table already, and says nothing.
            if (!g_panels[rid]) return;
            [g_panels removeObjectForKey:rid];
            NSString *path = panel.URL.path;
            if (response != NSModalResponseOK) happened('x', @[rid]);
            else if (path.length == 0) happened('e', @[rid]);
            else happened('f', @[rid, path]);
        };
        NSWindow *over = NSApp.keyWindow ?: NSApp.mainWindow;
        if (over && !over.attachedSheet) [panel beginSheetModalForWindow:over completionHandler:done];
        else [panel beginWithCompletionHandler:done];
    }
}

void blood_mac_desk_stop_picking(const uint8_t *request, uint64_t len) {
    @autoreleasepool {
        NSString *rid = str(request, len);
        NSOpenPanel *panel = g_panels[rid];
        [g_panels removeObjectForKey:rid];
        [panel cancel:nil];
    }
}

// MARK: The menu bar

static NSMenu *g_app_menu;
static NSMenu *g_edit;
static NSMenu *g_window;

static NSString *app_name(void) {
    for (NSString *key in @[@"CFBundleDisplayName", @"CFBundleName"]) {
        id name = [NSBundle.mainBundle objectForInfoDictionaryKey:key];
        if ([name isKindOfClass:NSString.class] && [name length] > 0) return name;
    }
    return NSProcessInfo.processInfo.processName;
}

// The character AppKit matches and draws for a key of the app's (`key_in` in app/actions.blood).
static NSString *equivalent(NSString *key) {
    static NSDictionary<NSString *, NSString *> *named;
    if (!named) {
        named = @{
            @"bracketleft": @"[", @"bracketright": @"]", @"comma": @",", @"period": @".", @"slash": @"/",
            @"backslash": @"\\", @"minus": @"-", @"equal": @"=", @"semicolon": @";", @"quote": @"'", @"backquote": @"`",
            @"tab": @"\t", @"space": @" ", @"enter": @"\r", @"escape": @"\033", @"backspace": @"\b", @"delete": @"\uF728",
            @"home": @"\uF729", @"end": @"\uF72B", @"pageup": @"\uF72C", @"pagedown": @"\uF72D",
            @"up": @"\uF700", @"down": @"\uF701", @"left": @"\uF702", @"right": @"\uF703",
        };
    }
    NSString *known = named[key];
    if (known) return known;
    if (key.length > 1 && [key characterAtIndex:0] == 'f') {
        NSInteger n = [key substringFromIndex:1].integerValue;
        if (n >= 1 && n <= 24) return [NSString stringWithFormat:@"%C", (unichar)(NSF1FunctionKey + n - 1)];
    }
    return key.length == 1 ? key : @"";
}

static void set_keys(NSMenuItem *item, NSString *keys) {
    if (keys.length == 0) return;
    NSArray<NSString *> *parts = [keys componentsSeparatedByString:@"+"];
    NSEventModifierFlags mask = 0;
    for (NSUInteger i = 0; i + 1 < parts.count; i++) {
        if ([parts[i] isEqualToString:@"super"]) mask |= NSEventModifierFlagCommand;
        else if ([parts[i] isEqualToString:@"shift"]) mask |= NSEventModifierFlagShift;
        else if ([parts[i] isEqualToString:@"alt"]) mask |= NSEventModifierFlagOption;
        else if ([parts[i] isEqualToString:@"ctrl"]) mask |= NSEventModifierFlagControl;
    }
    item.keyEquivalent = equivalent(parts.lastObject);
    item.keyEquivalentModifierMask = mask;
}

static NSMenuItem *add(NSMenu *menu, NSString *title, SEL action, NSString *keys) {
    NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:action keyEquivalent:@""];
    set_keys(item, keys);
    [menu addItem:item];
    return item;
}

static NSMenu *top(NSMenu *bar, NSString *title) {
    for (NSMenuItem *item in bar.itemArray) {
        if ([item.submenu.title isEqualToString:title]) return item.submenu;
    }
    NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:nil keyEquivalent:@""];
    item.submenu = [[NSMenu alloc] initWithTitle:title];
    [bar addItem:item];
    return item.submenu;
}

static void hang(NSMenu *bar, NSMenu *menu) {
    for (NSMenuItem *old in menu.supermenu.itemArray) {
        if (old.submenu == menu) { old.submenu = nil; break; }
    }
    NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:menu.title action:nil keyEquivalent:@""];
    item.submenu = menu;
    [bar addItem:item];
}

static NSMenu *edit_menu(void) {
    if (g_edit) return g_edit;
    // Kept from one bar to the next: AppKit adds AutoFill, Dictation and Emoji & Symbols to the Edit
    // menu there is when the app finishes launching, and to no later one.
    g_edit = [[NSMenu alloc] initWithTitle:@"Edit"];
    add(g_edit, @"Undo", @selector(undo:), @"super+z");
    add(g_edit, @"Redo", @selector(redo:), @"shift+super+z");
    [g_edit addItem:NSMenuItem.separatorItem];
    add(g_edit, @"Cut", @selector(cut:), @"super+x");
    add(g_edit, @"Copy", @selector(copy:), @"super+c");
    add(g_edit, @"Paste", @selector(paste:), @"super+v");
    add(g_edit, @"Select All", @selector(selectAll:), @"super+a");
    return g_edit;
}

// The whole bar, from the app's own items in the order they stand: records with a newline after
// each, and in a record the menu (empty for the app's own), the id (empty for a separator), the
// title and the keys, with a NUL between them.
void blood_mac_desk_menu(const uint8_t *items, uint64_t len) {
    if (!g_started) return;
    @autoreleasepool {
        NSArray<NSString *> *records = [str(items, len) componentsSeparatedByString:@"\n"];
        NSString *name = app_name();
        NSMenu *bar = [[NSMenu alloc] init];

        NSMenu *old_app = g_app_menu;
        g_app_menu = [[NSMenu alloc] initWithTitle:name];
        (void)old_app;
        hang(bar, g_app_menu);
        add(g_app_menu, [@"About " stringByAppendingString:name], @selector(orderFrontStandardAboutPanel:), @"");

        NSMutableArray<NSArray<NSString *> *> *mine = [NSMutableArray array];
        for (NSString *record in records) {
            NSArray<NSString *> *f = [record componentsSeparatedByString:@"\0"];
            if (f.count == 4) [mine addObject:f];
        }
        // File comes before Edit, and Window after everything of the app's.
        top(bar, @"File");
        hang(bar, edit_menu());
        for (NSArray<NSString *> *f in mine) {
            if (f[0].length > 0 && ![f[0] isEqualToString:@"Window"]) (void)top(bar, f[0]);
        }
        g_window = top(bar, @"Window");
        add(g_window, @"Minimize", @selector(performMiniaturize:), @"super+m");
        add(g_window, @"Zoom", @selector(performZoom:), @"");
        // Without keys: Command-W is Close Tab's, which closes the window once no tab is left.
        add(g_window, @"Close", @selector(performClose:), @"");
        [g_window addItem:NSMenuItem.separatorItem];
        add(g_window, @"Bring All to Front", @selector(arrangeInFront:), @"");
        for (NSArray<NSString *> *f in mine) {
            NSMenu *menu = f[0].length > 0 ? top(bar, f[0]) : g_app_menu;
            if (f[1].length == 0) {
                [menu addItem:NSMenuItem.separatorItem];
                continue;
            }
            NSMenuItem *item = add(menu, f[2], @selector(picked:), f[3]);
            item.target = g_desk;
            item.representedObject = f[1];
        }
        NSMenu *view = top(bar, @"View");
        [view addItem:NSMenuItem.separatorItem];
        add(view, @"Enter Full Screen", @selector(toggleFullScreen:), @"ctrl+super+f");

        [g_app_menu addItem:NSMenuItem.separatorItem];
        NSMenu *services = [[NSMenu alloc] initWithTitle:@"Services"];
        add(g_app_menu, @"Services", nil, @"").submenu = services;
        [g_app_menu addItem:NSMenuItem.separatorItem];
        add(g_app_menu, [@"Hide " stringByAppendingString:name], @selector(hide:), @"super+h");
        add(g_app_menu, @"Hide Others", @selector(hideOtherApplications:), @"alt+super+h");
        add(g_app_menu, @"Show All", @selector(unhideAllApplications:), @"");
        [g_app_menu addItem:NSMenuItem.separatorItem];
        add(g_app_menu, [@"Quit " stringByAppendingString:name], @selector(cmdQuit:), @"super+q");

        ui_shell_own_menus(bar, g_edit);
        NSApp.servicesMenu = services;
        NSApp.windowsMenu = g_window;
    }
}

// MARK: The app

bool ui_mac_desk_running(void) { return g_started; }

void ui_mac_desk_reopened(void) { happened('a', @[]); }

void ui_mac_desk_quit(void) { happened('q', @[]); }

// The faces the first picture is set in: a newline after each, and in it the file and the weight with a
// NUL between them. AppKit takes a while to start, much of it waiting, and they're ready by then. One
// thread does them in turn: CoreText reads them under one lock.
void blood_mac_desk_warm(const uint8_t *faces, uint64_t len) {
    @autoreleasepool {
        NSArray<NSString *> *each = [str(faces, len) componentsSeparatedByString:@"\n"];
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INTERACTIVE, 0), ^{
            for (NSString *face in each) {
                @autoreleasepool {
                    NSArray<NSString *> *f = [face componentsSeparatedByString:@"\0"];
                    if (f.count != 2) continue;
                    const char *path = f[0].fileSystemRepresentation;
                    ui_metal_warm_face((const uint8_t *)path, strlen(path), (uint32_t)f[1].intValue);
                }
            }
        });
    }
}

void blood_mac_desk_start(void) {
    if (g_started) return;
    g_started = true;
    @autoreleasepool {
        (void)NSApplication.sharedApplication;
        g_desk = [[MrowDesk alloc] init];
        [NSDistributedNotificationCenter.defaultCenter addObserver:g_desk
                                                          selector:@selector(themeChanged:)
                                                              name:@"AppleInterfaceThemeChangedNotification"
                                                            object:nil
                                                suspensionBehavior:NSNotificationSuspensionBehaviorDeliverImmediately];
        [NSWorkspace.sharedWorkspace.notificationCenter addObserver:g_desk
                                                           selector:@selector(displayChanged:)
                                                               name:NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification
                                                             object:nil];
        // Before the app finishes launching, which is when a click that launched it is handed over.
        if (bundled()) UNUserNotificationCenter.currentNotificationCenter.delegate = g_desk;
        [g_desk themeChanged:nil];
        [g_desk displayChanged:nil];
        say_blink();
    }
}

// AppKit puts its own quit handler in as the app finishes launching, so this goes in after.
void ui_mac_desk_launched(void) {
    if (!g_started) return;
    [NSAppleEventManager.sharedAppleEventManager setEventHandler:g_desk
                                                     andSelector:@selector(quitAsked:reply:)
                                                   forEventClass:kCoreEventClass
                                                      andEventID:kAEQuitApplication];
}

void blood_mac_desk_wait(uint64_t ms) {
    if (!g_started) return;
    ui_shell_launch();
    @autoreleasepool {
        NSDate *until = [NSDate dateWithTimeIntervalSinceNow:(double)ms / 1000.0];
        for (;;) {
            NSEvent *e = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:until inMode:NSDefaultRunLoopMode dequeue:YES];
            if (!e) return;
            [NSApp sendEvent:e];
        }
    }
}

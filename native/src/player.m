#import <AppKit/AppKit.h>
#import <AVKit/AVKit.h>
#import <AVFoundation/AVFoundation.h>
#include <math.h>

// This view observes pointer motion without intercepting AVKit's clicks.
@interface FloatingVideoContent : NSView
@property (weak) NSView *tools;
@end

@implementation FloatingVideoContent
- (void)showTools {
    self.tools.hidden = NO;
    [NSObject cancelPreviousPerformRequestsWithTarget:self selector:@selector(hideTools) object:nil];
    [self performSelector:@selector(hideTools) withObject:nil afterDelay:2.5];
}
- (void)hideTools {
    NSPoint point = [self convertPoint:self.window.mouseLocationOutsideOfEventStream fromView:nil];
    NSView *focused = [self.window.firstResponder isKindOfClass:NSView.class] ? (NSView *)self.window.firstResponder : nil;
    if (!self.window || NSPointInRect(point, self.tools.frame)) return;
    if ([focused isDescendantOf:self.tools]) {
        [self performSelector:@selector(hideTools) withObject:nil afterDelay:2.5];
        return;
    }
    self.tools.hidden = YES;
}
- (void)mouseMoved:(NSEvent *)event { [self showTools]; [super mouseMoved:event]; }
- (void)mouseEntered:(NSEvent *)event { [self showTools]; }
- (void)mouseExited:(NSEvent *)event { [self hideTools]; }
@end

@interface MediathekPlayer : NSView <NSWindowDelegate>
@property (strong) AVPlayerView *video;
@property (strong) NSButton *speedReset;
@property (strong) NSButton *zoomToggle;
@property (strong) NSTextField *statusLabel;
@property (strong) NSTextField *caption;
@property (strong) NSButton *captionToggle;
@property (strong) NSButton *floatToggle;
@property (strong) NSStackView *controls;
@property (strong) NSStackView *floatingPlaceholder;
@property (strong) NSPanel *overlayPanel;
@property (strong) NSView *overlayVideoHost;
@property (strong) NSSlider *alphaSlider;
@property (strong) NSTextField *alphaLabel;
@property (strong) NSArray<NSLayoutConstraint *> *videoConstraints;
@property (strong) NSArray<NSDictionary *> *cues;
@property (strong) NSURLSessionDataTask *subtitleTask;
@property (strong) id timeObserver;
@property NSUInteger lastCueIndex;
@property double pendingResume;
@property BOOL restoringPosition;
@property BOOL isFloating;
@property BOOL closingOverlayProgrammatically;
@property BOOL playbackEnded;
@property BOOL captionsEnabled;
@property BOOL zoomFill;
@property (strong) id endObserver;
@property (strong) AVURLAsset *pendingAsset;
@property NSUInteger loadGeneration;
@property BOOL assetLoadFailed;
@property BOOL startPaused;
@property double overlayAlpha;
@property float currentRate;
@property float lastSavedVolume;
@property BOOL lastSavedMuted;
- (void)seekBy:(double)offset;
- (void)applyRate:(float)rate;
- (void)applyZoom:(BOOL)fill;
- (void)applyCaptionsEnabled:(BOOL)on;
- (void)enterFloatingOverlay;
- (void)exitFloatingOverlay;
- (void)toggleFloating:(id)sender;
- (void)loadMediaURL:(NSURL *)url resume:(double)resume subtitleURL:(NSURL *)subtitleURL;
@end

static NSString *const SubtitlesKey = @"MyMediathekSubtitles";
static NSString *const OverlayFrameKey = @"MyMediathekOverlayFrame";
static NSString *const OverlayAlphaKey = @"MyMediathekOverlayAlpha";
static NSString *const PlayerRateKey = @"MyMediathekPlayerRate";
static NSString *const PlayerFloatingKey = @"MyMediathekPlayerFloating";
static NSString *const PlayerZoomKey = @"MyMediathekPlayerZoomFill";
static NSString *const PlayerVolumeKey = @"MyMediathekPlayerVolume";
static NSString *const PlayerMutedKey = @"MyMediathekPlayerMuted";

static NSButton *makeIconButton(NSString *symbol, NSString *fallback, NSString *tooltip, id target, SEL action) {
    NSButton *btn = [[NSButton alloc] init];
    btn.bezelStyle = NSBezelStyleRecessed;
    btn.buttonType = NSButtonTypeMomentaryPushIn;
    btn.bordered = YES;
    btn.target = target;
    btn.action = action;
    btn.toolTip = tooltip;
    btn.controlSize = NSControlSizeRegular;
    NSImage *img = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:tooltip];
    if (img) {
        NSImageSymbolConfiguration *cfg = [NSImageSymbolConfiguration configurationWithPointSize:13 weight:NSFontWeightMedium];
        btn.image = [img imageWithSymbolConfiguration:cfg] ?: img;
        btn.imagePosition = NSImageOnly;
    } else {
        btn.title = fallback;
    }
    return btn;
}

static void styleToggleButton(NSButton *btn, BOOL active, NSString *onSymbol, NSString *offSymbol, NSString *tooltip) {
    btn.contentTintColor = active ? NSColor.controlAccentColor : [NSColor colorWithWhite:0.88 alpha:1.0];
    btn.state = active ? NSControlStateValueOn : NSControlStateValueOff;
    NSString *sym = active ? onSymbol : offSymbol;
    if (sym.length) {
        NSImage *img = [NSImage imageWithSystemSymbolName:sym accessibilityDescription:tooltip];
        if (img) {
            NSImageSymbolConfiguration *cfg = [NSImageSymbolConfiguration configurationWithPointSize:13 weight:NSFontWeightMedium];
            btn.image = [img imageWithSymbolConfiguration:cfg] ?: img;
        }
    }
}

static NSURL *parseWebURL(const char *raw) {
    if (!raw || !*raw) return nil;
    NSString *str = [NSString stringWithUTF8String:raw];
    if (!str.length) return nil;
    NSURL *url = [NSURL URLWithString:str];
    if (!url) {
        NSString *encoded = [str stringByAddingPercentEncodingWithAllowedCharacters:
                             NSCharacterSet.URLFragmentAllowedCharacterSet];
        url = encoded ? [NSURL URLWithString:encoded] : nil;
    }
    NSString *scheme = url.scheme.lowercaseString;
    return ([scheme isEqualToString:@"https"] || [scheme isEqualToString:@"http"]) ? url : nil;
}

static NSURL *parseMediaURL(const char *raw) {
    if (!raw || !*raw) return nil;
    NSString *str = [NSString stringWithUTF8String:raw];
    if (!str.length) return nil;
    if ([str hasPrefix:@"/"]) {
        if ([NSFileManager.defaultManager fileExistsAtPath:str]) {
            return [NSURL fileURLWithPath:str];
        }
        return nil;
    }
    if ([str.lowercaseString hasPrefix:@"file://"]) {
        NSURL *u = [NSURL URLWithString:str];
        if (!u) {
            NSString *rawPath = [str substringFromIndex:7];
            NSString *decoded = rawPath.stringByRemovingPercentEncoding ?: rawPath;
            if ([NSFileManager.defaultManager fileExistsAtPath:decoded]) {
                return [NSURL fileURLWithPath:decoded];
            }
            return nil;
        }
        if (u.isFileURL && [NSFileManager.defaultManager fileExistsAtPath:u.path]) {
            return u;
        }
        return nil;
    }
    return parseWebURL(raw);
}

// "00:01:02.345", "00:01:02:12" (frames, 25 fps), "62.3s", "1:02.5"
static double parseClock(NSString *value) {
    value = [value stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
    if ([value hasSuffix:@"ms"] && ![value containsString:@":"]) return value.doubleValue / 1000.0;
    if ([value hasSuffix:@"s"] && ![value containsString:@":"]) return value.doubleValue;
    NSArray<NSString *> *parts = [[value stringByReplacingOccurrencesOfString:@"," withString:@"."] componentsSeparatedByString:@":"];
    double seconds = 0;
    if (parts.count == 4) {
        seconds = parts[0].doubleValue * 3600 + parts[1].doubleValue * 60 + parts[2].doubleValue + parts[3].doubleValue / 25.0;
    } else {
        for (NSString *part in parts) seconds = seconds * 60 + part.doubleValue;
    }
    return seconds;
}

static void collectText(NSXMLNode *node, NSMutableString *out) {
    for (NSXMLNode *child in node.children) {
        if (child.kind == NSXMLTextKind) [out appendString:child.stringValue];
        else if ([child.localName isEqualToString:@"br"]) [out appendString:@"\n"];
        else collectText(child, out);
    }
}

// TTML (as used by ARD/ZDF, supporting both end and dur) or WebVTT/SRT into {start, end, text} cues.
static NSArray<NSDictionary *> *parseSubtitles(NSData *data) {
    NSMutableArray *cues = [NSMutableArray array];
    NSString *text = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] ?: @"";
    if ([text containsString:@"<tt"] || [text containsString:@"<?xml"]) {
        NSXMLDocument *document = [[NSXMLDocument alloc] initWithData:data
                                                              options:NSXMLNodeLoadExternalEntitiesNever
                                                                error:nil];
        NSArray *nodes = [document nodesForXPath:@"//*[local-name()='p']" error:nil];
        for (NSXMLElement *p in nodes) {
            NSString *begin = [p attributeForName:@"begin"].stringValue;
            NSString *end = [p attributeForName:@"end"].stringValue;
            NSString *dur = [p attributeForName:@"dur"].stringValue;
            if (!begin || (!end && !dur)) continue;
            double startSec = parseClock(begin);
            double endSec = end ? parseClock(end) : (startSec + parseClock(dur));
            if (!(endSec > startSec)) continue;
            NSMutableString *line = [NSMutableString string];
            collectText(p, line);
            NSString *clean = [line stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
            if (clean.length) [cues addObject:@{@"start": @(startSec), @"end": @(endSec), @"text": clean}];
        }
    } else {
        NSArray<NSString *> *lines = [[text stringByReplacingOccurrencesOfString:@"\r" withString:@""] componentsSeparatedByString:@"\n"];
        NSRegularExpression *tags = [NSRegularExpression regularExpressionWithPattern:@"<[^>]+>" options:0 error:nil];
        for (NSUInteger i = 0; i < lines.count; i++) {
            NSRange arrow = [lines[i] rangeOfString:@"-->"];
            if (arrow.location == NSNotFound) continue;
            NSString *start = [lines[i] substringToIndex:arrow.location];
            NSString *rest = [[lines[i] substringFromIndex:arrow.location + 3] stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
            NSString *end = [rest componentsSeparatedByString:@" "].firstObject;
            NSMutableArray *body = [NSMutableArray array];
            while (i + 1 < lines.count && lines[i + 1].length) [body addObject:lines[++i]];
            NSString *joined = [body componentsJoinedByString:@"\n"];
            if (tags) {
                joined = [tags stringByReplacingMatchesInString:joined options:0 range:NSMakeRange(0, joined.length) withTemplate:@""];
            }
            if (joined.length) [cues addObject:@{@"start": @(parseClock(start)), @"end": @(parseClock(end)), @"text": joined}];
        }
    }
    // Broadcast subtitles often count from 10:00:00.
    double first = cues.count ? [cues.firstObject[@"start"] doubleValue] : 0;
    if (first >= 36000) {
        NSMutableArray *shifted = [NSMutableArray arrayWithCapacity:cues.count];
        for (NSDictionary *cue in cues) {
            [shifted addObject:@{
                @"start": @([cue[@"start"] doubleValue] - 36000),
                @"end": @([cue[@"end"] doubleValue] - 36000),
                @"text": cue[@"text"]
            }];
        }
        return shifted;
    }
    return cues;
}

@implementation MediathekPlayer
- (void)seekBy:(double)offset {
    AVPlayer *player = self.video.player;
    double current = CMTimeGetSeconds(player.currentTime);
    double duration = CMTimeGetSeconds(player.currentItem.duration);
    if (!isfinite(current)) return;
    double target = fmax(0, current + offset);
    if (isfinite(duration)) target = fmin(target, duration);
    self.playbackEnded = NO;
    self.lastCueIndex = 0;
    [player seekToTime:CMTimeMakeWithSeconds(target, 600) toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero];
}
- (void)back:(id)sender { [self seekBy:-10]; }
- (void)forward:(id)sender { [self seekBy:10]; }
- (void)applyRate:(float)rate {
    rate = fmaxf(0.5f, fminf(3.0f, roundf(rate * 20.0f) / 20.0f));
    self.currentRate = rate;
    [NSUserDefaults.standardUserDefaults setDouble:rate forKey:PlayerRateKey];
    AVPlayer *player = self.video.player;
    if (@available(macOS 13.0, *)) {
        player.defaultRate = rate;
    }
    if (player.rate != 0) player.rate = rate;
    NSString *title = [[NSString stringWithFormat:@"%g×", rate] stringByReplacingOccurrencesOfString:@"." withString:@","];
    self.speedReset.title = title;
    self.speedReset.contentTintColor = (fabsf(rate - 1.0f) > 0.001f) ? NSColor.controlAccentColor : [NSColor colorWithWhite:0.92 alpha:1.0];
}
- (void)resetSpeed:(id)sender { [self applyRate:1.0f]; }
- (void)slower:(id)sender {
    float rate = self.currentRate;
    [self applyRate:rate > 2 ? (ceilf(rate * 4) - 1) / 4 : rate - 0.1f];
}
- (void)faster:(id)sender {
    float rate = self.currentRate;
    [self applyRate:rate >= 2 ? (floorf(rate * 4) + 1) / 4 : fminf(2, rate + 0.1f)];
}
- (void)applyZoom:(BOOL)fill {
    self.zoomFill = fill;
    self.video.videoGravity = fill ? AVLayerVideoGravityResizeAspectFill : AVLayerVideoGravityResizeAspect;
    [NSUserDefaults.standardUserDefaults setBool:fill forKey:PlayerZoomKey];
    styleToggleButton(self.zoomToggle, fill, @"arrow.down.right.and.arrow.up.left", @"aspectratio",
                      fill ? @"Bild einpassen" : @"Bild ausfüllen (Zoom)");
    self.zoomToggle.toolTip = fill ? @"Bildformat: Ausfüllen (klicken für Einpassen)" : @"Bildformat: Einpassen (klicken für Zoom)";
}
- (void)toggleZoom:(id)sender {
    [self applyZoom:!self.zoomFill];
}
- (void)applyCaptionsEnabled:(BOOL)on {
    self.captionsEnabled = on;
    [NSUserDefaults.standardUserDefaults setBool:on forKey:SubtitlesKey];
    styleToggleButton(self.captionToggle, on, @"captions.bubble.fill", @"captions.bubble",
                      @"Untertitel im Bild einblenden");
    [self updateCaption];
}
- (void)toggleCaptions:(id)sender {
    [self applyCaptionsEnabled:!self.captionsEnabled];
}
- (void)persistAudioStateIfChanged {
    AVPlayer *player = self.video.player;
    if (!player) return;
    // AVKit's speed picker changes defaultRate, even while paused. The transient
    // rate can be zero or a scrubbing speed and must never become a preference.
    if (@available(macOS 13.0, *)) {
        float preferred = player.defaultRate;
        if (preferred >= 0.5f && preferred <= 3.0f && fabsf(preferred - self.currentRate) > 0.001f) {
            [self applyRate:preferred];
        }
    } else if (player.rate == 1.0f && self.currentRate != 1.0f) {
        // Before macOS 13 native Play resumes at 1x, without a defaultRate property.
        player.rate = self.currentRate;
    }
    if (fabsf(player.volume - self.lastSavedVolume) > 0.01f) {
        self.lastSavedVolume = player.volume;
        [NSUserDefaults.standardUserDefaults setFloat:player.volume forKey:PlayerVolumeKey];
    }
    if (player.muted != self.lastSavedMuted) {
        self.lastSavedMuted = player.muted;
        [NSUserDefaults.standardUserDefaults setBool:player.muted forKey:PlayerMutedKey];
    }
}
- (void)updateCaption {
    [self persistAudioStateIfChanged];
    BOOL on = self.captionsEnabled;
    NSString *line = @"";
    NSUInteger count = self.cues.count;
    if (on && count) {
        double now = CMTimeGetSeconds(self.video.player.currentTime);
        if (isfinite(now)) {
            NSUInteger idx = self.lastCueIndex < count ? self.lastCueIndex : 0;
            if (idx > 0 && now < [self.cues[idx][@"start"] doubleValue]) {
                idx = 0;
            }
            while (idx < count) {
                NSDictionary *cue = self.cues[idx];
                double start = [cue[@"start"] doubleValue];
                double end = [cue[@"end"] doubleValue];
                if (now >= start && now < end) {
                    line = cue[@"text"];
                    self.lastCueIndex = idx;
                    break;
                }
                if (now < start) {
                    self.lastCueIndex = idx;
                    break;
                }
                idx++;
            }
        }
    }
    if (![self.caption.stringValue isEqualToString:line]) self.caption.stringValue = line;
    self.caption.hidden = line.length == 0;
}
- (void)attachVideoToHost:(NSView *)host bottomAnchor:(NSLayoutYAxisAnchor *)bottomAnchor {
    if (self.videoConstraints.count) {
        [NSLayoutConstraint deactivateConstraints:self.videoConstraints];
        self.videoConstraints = nil;
    }
    [self.video removeFromSuperview];
    [self.statusLabel removeFromSuperview];
    [self.caption removeFromSuperview];
    // Keep the loading message and captions above the video.
    [host addSubview:self.video positioned:NSWindowBelow relativeTo:nil];
    [host addSubview:self.statusLabel positioned:NSWindowAbove relativeTo:self.video];
    [host addSubview:self.caption positioned:NSWindowAbove relativeTo:self.video];
    NSArray<NSLayoutConstraint *> *constraints = @[
        [self.video.leadingAnchor constraintEqualToAnchor:host.leadingAnchor],
        [self.video.trailingAnchor constraintEqualToAnchor:host.trailingAnchor],
        [self.video.topAnchor constraintEqualToAnchor:host.topAnchor constant:(host == self ? 36 : 0)],
        [self.video.bottomAnchor constraintEqualToAnchor:bottomAnchor],
        [self.statusLabel.centerXAnchor constraintEqualToAnchor:self.video.centerXAnchor],
        [self.statusLabel.centerYAnchor constraintEqualToAnchor:self.video.centerYAnchor],
        [self.caption.centerXAnchor constraintEqualToAnchor:self.video.centerXAnchor],
        [self.caption.bottomAnchor constraintEqualToAnchor:self.video.bottomAnchor constant:-64],
        [self.caption.widthAnchor constraintLessThanOrEqualToAnchor:self.video.widthAnchor multiplier:0.88]
    ];
    [NSLayoutConstraint activateConstraints:constraints];
    self.videoConstraints = constraints;
}
- (void)applyOverlayAlpha:(double)alpha {
    double clamped = fmax(0.20, fmin(1.0, alpha));
    self.overlayAlpha = clamped;
    if (self.overlayPanel) {
        self.overlayPanel.alphaValue = clamped;
    }
    if (self.alphaLabel) {
        self.alphaLabel.stringValue = [NSString stringWithFormat:@"%d %%", (int)llround(clamped * 100.0)];
    }
    [NSUserDefaults.standardUserDefaults setDouble:clamped forKey:OverlayAlphaKey];
}
- (void)alphaChanged:(id)sender {
    [self applyOverlayAlpha:self.alphaSlider.doubleValue];
}
- (void)enterFloatingOverlay {
    if (self.isFloating) {
        [self.overlayPanel orderFrontRegardless];
        return;
    }
    NSRect frame = NSMakeRect(0, 0, 520, 326);
    NSString *savedFrame = [NSUserDefaults.standardUserDefaults stringForKey:OverlayFrameKey];
    if (savedFrame.length) {
        NSRect parsed = NSRectFromString(savedFrame);
        if (parsed.size.width >= 260 && parsed.size.height >= 160) {
            frame = parsed;
        }
    } else if (NSScreen.mainScreen) {
        NSRect vis = NSScreen.mainScreen.visibleFrame;
        frame.origin.x = NSMaxX(vis) - frame.size.width - 40;
        frame.origin.y = NSMaxY(vis) - frame.size.height - 60;
    }
    NSWindowStyleMask mask = NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
        NSWindowStyleMaskResizable | NSWindowStyleMaskFullSizeContentView |
        NSWindowStyleMaskUtilityWindow | NSWindowStyleMaskNonactivatingPanel;
    NSPanel *panel = [[NSPanel alloc] initWithContentRect:frame
                                                styleMask:mask
                                                  backing:NSBackingStoreBuffered
                                                    defer:NO];
    panel.title = @"MyMediathek";
    panel.titleVisibility = NSWindowTitleHidden;
    panel.titlebarAppearsTransparent = YES;
    panel.movableByWindowBackground = YES;
    panel.floatingPanel = YES;
    panel.level = NSFloatingWindowLevel;
    panel.hidesOnDeactivate = NO;
    panel.opaque = NO;
    panel.hasShadow = YES;
    panel.minSize = NSMakeSize(260, 160);
    panel.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    panel.backgroundColor = NSColor.clearColor;
    panel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
        NSWindowCollectionBehaviorFullScreenAuxiliary;
    panel.delegate = self;

    // Keep the video full size, including the area behind the floating controls.
    FloatingVideoContent *content = [[FloatingVideoContent alloc] init];
    content.wantsLayer = YES;
    content.layer.backgroundColor = NSColor.blackColor.CGColor;
    content.layer.cornerRadius = 10;
    content.layer.masksToBounds = YES;
    panel.contentView = content;

    NSView *videoHost = [[NSView alloc] init];
    videoHost.translatesAutoresizingMaskIntoConstraints = NO;
    [content addSubview:videoHost];

    NSButton *dockBtn = makeIconButton(@"pip.exit", @"Im Fenster", @"Video zurück ins Hauptfenster holen", self, @selector(exitFloatingOverlay));

    NSImageView *eye = nil;
    if (@available(macOS 11.0, *)) {
        NSImage *img = [NSImage imageWithSystemSymbolName:@"circle.lefthalf.filled" accessibilityDescription:@"Deckkraft"];
        if (img) {
            eye = [NSImageView imageViewWithImage:img];
            eye.contentTintColor = [NSColor colorWithWhite:0.9 alpha:1.0];
            eye.toolTip = @"Deckkraft";
        }
    }

    NSSlider *slider = [NSSlider sliderWithValue:self.overlayAlpha
                                        minValue:0.20
                                        maxValue:1.00
                                          target:self
                                          action:@selector(alphaChanged:)];
    slider.continuous = YES;
    slider.controlSize = NSControlSizeSmall;
    slider.toolTip = @"Deckkraft des Schwebefensters (20 % – 100 %)";
    NSLayoutConstraint *sliderWidth = [slider.widthAnchor constraintEqualToConstant:75];
    sliderWidth.priority = NSLayoutPriorityDefaultLow - 1;
    sliderWidth.active = YES;
    [slider.widthAnchor constraintGreaterThanOrEqualToConstant:40].active = YES;
    [slider setContentCompressionResistancePriority:NSLayoutPriorityDefaultLow
                                    forOrientation:NSLayoutConstraintOrientationHorizontal];

    NSTextField *pct = [NSTextField labelWithString:[NSString stringWithFormat:@"%d %%", (int)llround(self.overlayAlpha * 100.0)]];
    pct.font = [NSFont monospacedDigitSystemFontOfSize:11 weight:NSFontWeightMedium];
    pct.textColor = [NSColor colorWithWhite:0.9 alpha:1.0];
    [pct.widthAnchor constraintEqualToConstant:42].active = YES;

    NSMutableArray<NSView *> *barViews = [NSMutableArray arrayWithObject:dockBtn];
    if (eye) [barViews addObject:eye];
    [barViews addObjectsFromArray:@[slider, pct]];
    NSStackView *bar = [NSStackView stackViewWithViews:barViews];
    bar.orientation = NSUserInterfaceLayoutOrientationHorizontal;
    bar.alignment = NSLayoutAttributeCenterY;
    bar.spacing = 4;
    bar.edgeInsets = NSEdgeInsetsMake(3, 6, 3, 6);
    bar.translatesAutoresizingMaskIntoConstraints = NO;

    NSVisualEffectView *pill = [[NSVisualEffectView alloc] init];
    pill.material = NSVisualEffectMaterialHUDWindow;
    pill.blendingMode = NSVisualEffectBlendingModeWithinWindow;
    pill.state = NSVisualEffectStateActive;
    pill.wantsLayer = YES;
    pill.layer.cornerRadius = 12;
    pill.layer.masksToBounds = YES;
    pill.translatesAutoresizingMaskIntoConstraints = NO;
    [pill addSubview:bar];

    [content addSubview:pill positioned:NSWindowAbove relativeTo:videoHost];
    content.tools = pill;
    panel.acceptsMouseMovedEvents = YES;
    [content addTrackingArea:[[NSTrackingArea alloc] initWithRect:NSZeroRect
        options:NSTrackingInVisibleRect | NSTrackingActiveAlways | NSTrackingMouseEnteredAndExited | NSTrackingMouseMoved
        owner:content userInfo:nil]];
    [NSLayoutConstraint activateConstraints:@[
        [videoHost.leadingAnchor constraintEqualToAnchor:content.leadingAnchor],
        [videoHost.trailingAnchor constraintEqualToAnchor:content.trailingAnchor],
        [videoHost.topAnchor constraintEqualToAnchor:content.topAnchor],
        [videoHost.bottomAnchor constraintEqualToAnchor:content.bottomAnchor],
        [bar.leadingAnchor constraintEqualToAnchor:pill.leadingAnchor],
        [bar.trailingAnchor constraintEqualToAnchor:pill.trailingAnchor],
        [bar.topAnchor constraintEqualToAnchor:pill.topAnchor],
        [bar.bottomAnchor constraintEqualToAnchor:pill.bottomAnchor],
        [pill.widthAnchor constraintLessThanOrEqualToAnchor:content.widthAnchor constant:-12],
        // AVKit reserves the top right for volume and the bottom edge for playback.
        [pill.topAnchor constraintEqualToAnchor:content.topAnchor constant:72],
        [pill.trailingAnchor constraintEqualToAnchor:content.trailingAnchor constant:-6],
        [pill.heightAnchor constraintEqualToConstant:32]
    ]];

    self.overlayPanel = panel;
    self.overlayVideoHost = videoHost;
    self.alphaSlider = slider;
    self.alphaLabel = pct;
    self.isFloating = YES;
    [NSUserDefaults.standardUserDefaults setBool:YES forKey:PlayerFloatingKey];
    self.floatingPlaceholder.hidden = NO;
    styleToggleButton(self.floatToggle, YES, @"pip.exit", @"pip.enter", @"Video zurück ins Hauptfenster holen");
    self.floatToggle.toolTip = @"Video zurück ins Hauptfenster holen";
    [self attachVideoToHost:videoHost bottomAnchor:videoHost.bottomAnchor];
    [self applyOverlayAlpha:self.overlayAlpha];
    panel.hasShadow = YES;
    [panel invalidateShadow];
    [panel orderFrontRegardless];
    [content showTools];
}
- (void)exitFloatingOverlay {
    if (!self.isFloating) return;
    self.isFloating = NO;
    [NSUserDefaults.standardUserDefaults setBool:NO forKey:PlayerFloatingKey];
    self.floatingPlaceholder.hidden = YES;
    styleToggleButton(self.floatToggle, NO, @"pip.exit", @"pip.enter", @"Frei platzierbares, transparentes Schwebefenster");
    self.floatToggle.toolTip = @"Frei platzierbares, skalierbares Overlay-Fenster mit einstellbarer Transparenz";
    if (self.overlayPanel) {
        [NSUserDefaults.standardUserDefaults setObject:NSStringFromRect(self.overlayPanel.frame)
                                                forKey:OverlayFrameKey];
        self.closingOverlayProgrammatically = YES;
        self.overlayPanel.delegate = nil;
        [self.overlayPanel close];
        self.closingOverlayProgrammatically = NO;
        self.overlayPanel = nil;
        self.overlayVideoHost = nil;
        self.alphaSlider = nil;
        self.alphaLabel = nil;
    }
    [self attachVideoToHost:self bottomAnchor:self.bottomAnchor];
}
- (void)toggleFloating:(id)sender {
    if (self.isFloating) [self exitFloatingOverlay];
    else [self enterFloatingOverlay];
}
- (void)windowDidMove:(NSNotification *)notification {
    if (self.overlayPanel) {
        [NSUserDefaults.standardUserDefaults setObject:NSStringFromRect(self.overlayPanel.frame)
                                                forKey:OverlayFrameKey];
    }
}
- (void)windowDidResize:(NSNotification *)notification {
    if (self.overlayPanel) {
        [NSUserDefaults.standardUserDefaults setObject:NSStringFromRect(self.overlayPanel.frame)
                                                forKey:OverlayFrameKey];
    }
}
- (void)loadMediaURL:(NSURL *)url resume:(double)resume subtitleURL:(NSURL *)subtitleURL {
    [self persistAudioStateIfChanged];
    self.loadGeneration += 1;
    NSUInteger gen = self.loadGeneration;
    if (self.pendingAsset) {
        [self.pendingAsset cancelLoading];
        self.pendingAsset = nil;
    }
    if (self.endObserver) {
        [NSNotificationCenter.defaultCenter removeObserver:self.endObserver];
        self.endObserver = nil;
    }
    [self.subtitleTask cancel];
    self.subtitleTask = nil;
    self.cues = @[];
    self.lastCueIndex = 0;
    self.caption.stringValue = @"";
    self.caption.hidden = YES;
    self.captionToggle.enabled = NO;
    self.playbackEnded = NO;
    self.restoringPosition = NO;
    self.assetLoadFailed = NO;
    self.startPaused = NO;
    self.pendingResume = resume;

    // Cancel and release any previous in-flight HTTP asset off the main thread so slow
    // remote servers (e.g. archive.org) can never trigger the macOS spinning beachball.
    AVPlayerItem *oldItem = self.video.player.currentItem;
    if (oldItem) {
        [oldItem.asset cancelLoading];
        [self.video.player pause];
        [self.video.player replaceCurrentItemWithPlayerItem:nil];
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
            (void)oldItem;
        });
    }

    self.statusLabel.stringValue = @"Video wird geladen …";
    self.statusLabel.hidden = NO;

    __weak MediathekPlayer *weakView = self;
    AVURLAsset *asset = [AVURLAsset URLAssetWithURL:url
                                            options:@{AVURLAssetPreferPreciseDurationAndTimingKey: @NO}];
    self.pendingAsset = asset;
    [asset loadValuesAsynchronouslyForKeys:@[@"playable"] completionHandler:^{
        NSError *err = nil;
        AVKeyValueStatus status = [asset statusOfValueForKey:@"playable" error:&err];
        dispatch_async(dispatch_get_main_queue(), ^{
            MediathekPlayer *strongView = weakView;
            if (!strongView || strongView.loadGeneration != gen) {
                [asset cancelLoading];
                return;
            }
            strongView.pendingAsset = nil;
            if (status != AVKeyValueStatusLoaded || !asset.playable) {
                strongView.assetLoadFailed = YES;
                strongView.statusLabel.stringValue = @"Dieses Video konnte nicht geladen werden.";
                strongView.statusLabel.hidden = NO;
                return;
            }
            AVPlayerItem *item = [AVPlayerItem playerItemWithAsset:asset];
            item.audioTimePitchAlgorithm = AVAudioTimePitchAlgorithmTimeDomain;
            item.preferredForwardBufferDuration = 5.0;
            if (strongView.video.player) {
                [strongView.video.player replaceCurrentItemWithPlayerItem:item];
            } else {
                strongView.video.player = [AVPlayer playerWithPlayerItem:item];
            }
            if (@available(macOS 13.0, *)) {
                strongView.video.player.defaultRate = strongView.currentRate;
            }
            strongView.endObserver = [NSNotificationCenter.defaultCenter
                addObserverForName:AVPlayerItemDidPlayToEndTimeNotification
                            object:item
                             queue:NSOperationQueue.mainQueue
                        usingBlock:^(NSNotification *note) {
                            MediathekPlayer *inner = weakView;
                            if (inner && inner.loadGeneration == gen && note.object == inner.video.player.currentItem) {
                                inner.playbackEnded = YES;
                            }
                        }];
            if (strongView.pendingResume <= 0 && !strongView.startPaused) {
                [strongView.video.player play];
                if (strongView.currentRate > 0) strongView.video.player.rate = strongView.currentRate;
            }
        });
    }];

    if (subtitleURL) {
        NSURLSessionDataTask *task = [NSURLSession.sharedSession dataTaskWithURL:subtitleURL completionHandler:^(NSData *data, NSURLResponse *response, NSError *error) {
            if (error) return;
            NSArray *cues = data ? parseSubtitles(data) : @[];
            dispatch_async(dispatch_get_main_queue(), ^{
                MediathekPlayer *strongView = weakView;
                if (!strongView || strongView.loadGeneration != gen) return;
                strongView.cues = cues;
                strongView.lastCueIndex = 0;
                strongView.captionToggle.enabled = cues.count > 0;
            });
        }];
        self.subtitleTask = task;
        [task resume];
    }
}
- (void)windowWillClose:(NSNotification *)notification {
    if (!self.closingOverlayProgrammatically && self.isFloating) {
        [self exitFloatingOverlay];
    }
}
@end

static MediathekPlayer *playerView;

void mediathek_appearance(void *handle, int mode) {
    if (!handle) return;
    NSView *parent = (__bridge NSView *)handle;
    if (!parent.window) return;
    parent.window.appearance = mode == 0 ? nil : [NSAppearance appearanceNamed:
        mode == 1 ? NSAppearanceNameAqua : NSAppearanceNameDarkAqua];
}

void mediathek_player_close(void) {
    if (!playerView) return;
    playerView.loadGeneration += 1;
    if (playerView.pendingAsset) {
        [playerView.pendingAsset cancelLoading];
        playerView.pendingAsset = nil;
    }
    [playerView persistAudioStateIfChanged];
    if (playerView.overlayPanel) {
        [NSUserDefaults.standardUserDefaults setObject:NSStringFromRect(playerView.overlayPanel.frame)
                                                forKey:OverlayFrameKey];
        playerView.closingOverlayProgrammatically = YES;
        playerView.overlayPanel.delegate = nil;
        [playerView.overlayPanel close];
        playerView.overlayPanel = nil;
    }
    if (playerView.endObserver) {
        [NSNotificationCenter.defaultCenter removeObserver:playerView.endObserver];
        playerView.endObserver = nil;
    }
    [playerView.subtitleTask cancel];
    playerView.subtitleTask = nil;
    AVPlayer *oldPlayer = playerView.video.player;
    AVPlayerItem *oldItem = oldPlayer.currentItem;
    if (playerView.timeObserver && oldPlayer) {
        [oldPlayer removeTimeObserver:playerView.timeObserver];
    }
    playerView.timeObserver = nil;
    [oldItem.asset cancelLoading];
    [oldPlayer pause];
    [oldPlayer replaceCurrentItemWithPlayerItem:nil];
    playerView.video.player = nil;
    [playerView removeFromSuperview];
    playerView = nil;
    if (oldPlayer || oldItem) {
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
            (void)oldPlayer;
            (void)oldItem;
        });
    }
}

bool mediathek_player_failed(void) {
    if (!playerView) return false;
    if (playerView.assetLoadFailed) return true;
    AVPlayer *player = playerView.video.player;
    return player.status == AVPlayerStatusFailed ||
        player.currentItem.status == AVPlayerItemStatusFailed;
}

bool mediathek_player_ended(void) {
    if (!playerView || !playerView.playbackEnded) return false;
    // Native replay and scrubbing need not go through our restart button.
    AVPlayer *player = playerView.video.player;
    double duration = CMTimeGetSeconds(player.currentItem.duration);
    double position = CMTimeGetSeconds(player.currentTime);
    if (player.rate != 0 || (isfinite(duration) && position + 0.5 < duration)) {
        playerView.playbackEnded = NO;
    }
    return playerView.playbackEnded;
}

bool mediathek_player_switch(const char *link, double resume, const char *subtitles) {
    if (!playerView) return false;
    NSURL *url = parseMediaURL(link);
    if (!url) return false;
    [playerView loadMediaURL:url resume:resume subtitleURL:parseWebURL(subtitles)];
    return true;
}

bool mediathek_player_is_paused(void) {
    if (!playerView || !playerView.video.player) return true;
    AVPlayer *player = playerView.video.player;
    return player.timeControlStatus == AVPlayerTimeControlStatusPaused && playerView.pendingResume <= 0;
}

void mediathek_player_set_paused(bool paused) {
    if (!playerView || !playerView.video.player) return;
    AVPlayer *player = playerView.video.player;
    playerView.startPaused = paused ? YES : NO;
    if (paused) {
        playerView.pendingResume = 0;
        [player pause];
    } else {
        [player play];
        if (playerView.currentRate > 0) player.rate = playerView.currentRate;
    }
}

bool mediathek_player_is_floating(void) {
    return playerView && playerView.isFloating;
}

void mediathek_player_toggle_floating(void) {
    if (!playerView) return;
    [playerView toggleFloating:nil];
}

bool mediathek_player_is_zoom_fill(void) {
    return playerView && playerView.zoomFill;
}

void mediathek_player_toggle_zoom(void) {
    if (!playerView) return;
    [playerView toggleZoom:nil];
}

bool mediathek_player_has_captions(void) {
    return playerView && playerView.cues.count > 0;
}

bool mediathek_player_captions_enabled(void) {
    return playerView && playerView.captionsEnabled;
}

void mediathek_player_toggle_captions(void) {
    if (!playerView) return;
    [playerView toggleCaptions:nil];
}

double mediathek_player_position(void) {
    if (!playerView || playerView.pendingResume > 0 || playerView.restoringPosition) return -1;
    AVPlayer *player = playerView.video.player;
    if (player.currentItem.status != AVPlayerItemStatusReadyToPlay) return -1;
    double position = CMTimeGetSeconds(player.currentTime);
    double duration = CMTimeGetSeconds(player.currentItem.duration);
    return isfinite(duration) && duration - position < 2 ? 0 : position;
}

bool mediathek_player_open_mode(void *handle, const char *link, double resume, const char *subtitles, bool restore_floating) {
    if (!handle) return false;
    NSView *parent = (__bridge NSView *)handle;
    NSURL *url = parseMediaURL(link);
    if (!parent || !url) return false;
    mediathek_player_close();
    playerView = [[MediathekPlayer alloc] init];
    playerView.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    AVPlayerView *video = [[AVPlayerView alloc] init];
    video.controlsStyle = AVPlayerViewControlsStyleInline;
    if (@available(macOS 13.0, *)) {
        NSMutableArray<AVPlaybackSpeed *> *speeds = [NSMutableArray array];
        for (AVPlaybackSpeed *speed in AVPlaybackSpeed.systemDefaultSpeeds) {
            if (speed.rate < 2) [speeds addObject:speed];
        }
        for (int quarter = 8; quarter <= 12; ++quarter) {
            float rate = quarter / 4.0f;
            NSString *name = [[NSString stringWithFormat:@"%g×", rate] stringByReplacingOccurrencesOfString:@"." withString:@","];
            [speeds addObject:[[AVPlaybackSpeed alloc] initWithRate:rate localizedName:name]];
        }
        video.speeds = speeds;
    }
    video.showsFullScreenToggleButton = YES;
    video.allowsPictureInPicturePlayback = NO;
    video.player = [[AVPlayer alloc] init];
    NSUserDefaults *defaults = NSUserDefaults.standardUserDefaults;
    float savedVol = ([defaults objectForKey:PlayerVolumeKey] != nil)
        ? fmaxf(0.0f, fminf(1.0f, [defaults floatForKey:PlayerVolumeKey]))
        : 1.0f;
    BOOL savedMuted = [defaults boolForKey:PlayerMutedKey];
    video.player.volume = savedVol;
    video.player.muted = savedMuted;
    playerView.lastSavedVolume = savedVol;
    playerView.lastSavedMuted = savedMuted;
    playerView.video = video;
    [playerView addSubview:video];

    NSButton *back = makeIconButton(@"gobackward.10", @"−10 s", @"10 Sekunden zurück", playerView, @selector(back:));
    NSButton *forward = makeIconButton(@"goforward.10", @"+10 s", @"10 Sekunden vor", playerView, @selector(forward:));
    NSButton *slower = makeIconButton(@"minus", @"−", @"Langsamer (über 2× in 0,25er-Schritten)", playerView, @selector(slower:));
    NSButton *speedReset = [NSButton buttonWithTitle:@"1×" target:playerView action:@selector(resetSpeed:)];
    speedReset.bezelStyle = NSBezelStyleRecessed;
    speedReset.toolTip = @"Aktuelles Tempo (klicken für 1×)";
    speedReset.font = [NSFont monospacedDigitSystemFontOfSize:12 weight:NSFontWeightSemibold];
    playerView.speedReset = speedReset;
    NSButton *faster = makeIconButton(@"plus", @"+", @"Schneller (ab 2× in 0,25er-Schritten bis 3×)", playerView, @selector(faster:));

    NSButton *zoomBtn = makeIconButton(@"aspectratio", @"Zoom", @"Bildformat: Einpassen / Ausfüllen", playerView, @selector(toggleZoom:));
    playerView.zoomToggle = zoomBtn;

    NSButton *captions = makeIconButton(@"captions.bubble", @"UT", @"Untertitel im Bild einblenden", playerView, @selector(toggleCaptions:));
    captions.enabled = NO;
    playerView.captionToggle = captions;

    NSButton *floatBtn = makeIconButton(@"pip.enter", @"Schweben", @"Frei platzierbares, skalierbares Overlay-Fenster mit einstellbarer Transparenz", playerView, @selector(toggleFloating:));
    playerView.floatToggle = floatBtn;

    double savedAlpha = [defaults doubleForKey:OverlayAlphaKey];
    playerView.overlayAlpha = (savedAlpha >= 0.20 && savedAlpha <= 1.0) ? savedAlpha : 1.0;
    double savedRate = [defaults doubleForKey:PlayerRateKey];
    [playerView applyRate:(savedRate >= 0.5 && savedRate <= 3.0) ? (float)savedRate : 1.0f];
    [playerView applyZoom:[defaults boolForKey:PlayerZoomKey]];
    NSNumber *savedSubs = [defaults objectForKey:SubtitlesKey];
    [playerView applyCaptionsEnabled:(savedSubs == nil || savedSubs.boolValue)];

    // Permanent, separate transport and view groups. AVKit owns the full video area.
    NSStackView *controls = [NSStackView stackViewWithViews:@[back, forward, slower, speedReset, faster]];
    controls.alignment = NSLayoutAttributeCenterY;
    controls.spacing = 4;
    controls.translatesAutoresizingMaskIntoConstraints = NO;
    playerView.controls = controls;
    [playerView addSubview:controls];
    NSStackView *tools = [NSStackView stackViewWithViews:@[zoomBtn, captions, floatBtn]];
    tools.alignment = NSLayoutAttributeCenterY;
    tools.spacing = 4;
    tools.translatesAutoresizingMaskIntoConstraints = NO;
    [playerView addSubview:tools];
    [NSLayoutConstraint activateConstraints:@[
        [controls.leadingAnchor constraintEqualToAnchor:playerView.leadingAnchor constant:6],
        [controls.centerYAnchor constraintEqualToAnchor:playerView.topAnchor constant:18],
        [tools.trailingAnchor constraintEqualToAnchor:playerView.trailingAnchor constant:-6],
        [tools.centerYAnchor constraintEqualToAnchor:controls.centerYAnchor]
    ]];

    NSTextField *placeholderText = [NSTextField labelWithString:@"Video läuft im frei platzierbaren Schwebefenster"];
    placeholderText.textColor = [NSColor colorWithWhite:0.85 alpha:1.0];
    placeholderText.font = [NSFont systemFontOfSize:14 weight:NSFontWeightMedium];
    NSButton *returnBtn = [NSButton buttonWithTitle:@"Zurück ins Fenster holen" target:playerView action:@selector(exitFloatingOverlay)];
    NSStackView *placeholder = [NSStackView stackViewWithViews:@[placeholderText, returnBtn]];
    placeholder.orientation = NSUserInterfaceLayoutOrientationVertical;
    placeholder.alignment = NSLayoutAttributeCenterX;
    placeholder.spacing = 10;
    placeholder.translatesAutoresizingMaskIntoConstraints = NO;
    placeholder.hidden = YES;
    playerView.floatingPlaceholder = placeholder;
    [playerView addSubview:placeholder];

    video.translatesAutoresizingMaskIntoConstraints = NO;
    NSTextField *statusLabel = [NSTextField labelWithString:@"Video wird geladen …"];
    statusLabel.textColor = NSColor.whiteColor;
    statusLabel.translatesAutoresizingMaskIntoConstraints = NO;
    statusLabel.font = [NSFont systemFontOfSize:14 weight:NSFontWeightMedium];
    playerView.statusLabel = statusLabel;
    NSTextField *caption = [NSTextField wrappingLabelWithString:@""];
    caption.alignment = NSTextAlignmentCenter;
    caption.textColor = NSColor.whiteColor;
    caption.font = [NSFont systemFontOfSize:20 weight:NSFontWeightSemibold];
    caption.drawsBackground = YES;
    caption.backgroundColor = [NSColor colorWithWhite:0 alpha:0.62];
    caption.translatesAutoresizingMaskIntoConstraints = NO;
    caption.hidden = YES;
    playerView.caption = caption;
    [NSLayoutConstraint activateConstraints:@[
        [placeholder.centerXAnchor constraintEqualToAnchor:playerView.centerXAnchor],
        [placeholder.centerYAnchor constraintEqualToAnchor:playerView.centerYAnchor constant:-16]
    ]];
    [playerView attachVideoToHost:playerView bottomAnchor:playerView.bottomAnchor];
    __weak MediathekPlayer *weakView = playerView;
    playerView.timeObserver = [video.player addPeriodicTimeObserverForInterval:CMTimeMakeWithSeconds(0.1, 600)
                                                                         queue:dispatch_get_main_queue()
                                                                    usingBlock:^(CMTime time) { [weakView updateCaption]; }];
    playerView.wantsLayer = YES;
    playerView.layer.backgroundColor = NSColor.blackColor.CGColor;
    [parent addSubview:playerView positioned:NSWindowAbove relativeTo:nil];
    [playerView loadMediaURL:url resume:resume subtitleURL:parseWebURL(subtitles)];
    if (restore_floating && [defaults boolForKey:PlayerFloatingKey]) {
        [playerView enterFloatingOverlay];
    }
    return true;
}

bool mediathek_player_open(void *handle, const char *link, double resume, const char *subtitles) {
    return mediathek_player_open_mode(handle, link, resume, subtitles, true);
}

void mediathek_player_layout(double x, double y, double width, double height, double scale) {
    if (!playerView) return;
    NSView *parent = playerView.superview;
    double backing = parent.window.backingScaleFactor;
    if (!parent || !isfinite(backing) || backing <= 0.0 || !isfinite(scale) || scale <= 0.0) return;
    double factor = scale / backing;
    NSRect bounds = parent.bounds;
    double originY = parent.isFlipped ? y * factor : NSHeight(bounds) - (y + height) * factor;
    NSRect frame = NSMakeRect(NSMinX(bounds) + x * factor, NSMinY(bounds) + originY,
                              fmax(0.0, width * factor), fmax(0.0, height * factor));
    // TV guide previews can be only 290 points wide. Keep the native transport
    // and the three view tools there, without squeezing two button groups together.
    playerView.controls.hidden = NSWidth(frame) < 420;
    if (!NSEqualRects(playerView.frame, frame)) playerView.frame = frame;
}

void mediathek_player_update(void) {
    if (!playerView) return;
    [playerView persistAudioStateIfChanged];
    AVPlayer *player = playerView.video.player;
    if (playerView.pendingResume > 0 && player.currentItem.status == AVPlayerItemStatusReadyToPlay) {
        double resume = playerView.pendingResume;
        double duration = CMTimeGetSeconds(player.currentItem.duration);
        if (isfinite(duration) && duration > 10.0) {
            resume = fmin(resume, fmax(0.0, duration - 5.0));
        }
        playerView.pendingResume = 0;
        playerView.restoringPosition = YES;
        __weak MediathekPlayer *view = playerView;
        NSUInteger generation = playerView.loadGeneration;
        CMTime tol = CMTimeMakeWithSeconds(2.0, 600);
        [player seekToTime:CMTimeMakeWithSeconds(resume, 600)
             toleranceBefore:tol toleranceAfter:tol
             completionHandler:^(BOOL finished) {
            dispatch_async(dispatch_get_main_queue(), ^{
                MediathekPlayer *strongView = view;
                if (!strongView || strongView.loadGeneration != generation) return;
                strongView.restoringPosition = NO;
                if (finished && strongView.superview) {
                    [strongView.video.player play];
                    if (strongView.currentRate > 0) strongView.video.player.rate = strongView.currentRate;
                }
            });
        }];
    }
    BOOL failed = playerView.assetLoadFailed || player.status == AVPlayerStatusFailed ||
        player.currentItem.status == AVPlayerItemStatusFailed;
    BOOL loading = playerView.pendingAsset != nil ||
        player.currentItem == nil ||
        player.currentItem.status == AVPlayerItemStatusUnknown ||
        player.timeControlStatus == AVPlayerTimeControlStatusWaitingToPlayAtSpecifiedRate;
    NSString *message = failed ? @"Dieses Video konnte nicht geladen werden." : @"Video wird geladen …";
    if (![playerView.statusLabel.stringValue isEqualToString:message]) {
        playerView.statusLabel.stringValue = message;
    }
    playerView.statusLabel.hidden = !(failed || loading);
}

void mediathek_player_restart(void) {
    if (!playerView) return;
    playerView.pendingResume = 0;
    playerView.restoringPosition = NO;
    playerView.playbackEnded = NO;
    playerView.lastCueIndex = 0;
    __weak MediathekPlayer *view = playerView;
    NSUInteger generation = playerView.loadGeneration;
    [playerView.video.player seekToTime:kCMTimeZero
                        toleranceBefore:kCMTimeZero
                         toleranceAfter:kCMTimeZero
                      completionHandler:^(BOOL finished) {
        dispatch_async(dispatch_get_main_queue(), ^{
            MediathekPlayer *strongView = view;
            if (finished && strongView.superview && strongView.loadGeneration == generation) {
                [strongView.video.player play];
                if (strongView.currentRate > 0) strongView.video.player.rate = strongView.currentRate;
            }
        });
    }];
}

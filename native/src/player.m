#import <AppKit/AppKit.h>
#import <AVKit/AVKit.h>
#import <AVFoundation/AVFoundation.h>
#include <math.h>

@interface MediathekPlayer : NSView
@property (strong) AVPlayerView *video;
@property (strong) NSPopUpButton *speed;
@property (strong) NSTextField *statusLabel;
@property (strong) NSTextField *caption;
@property (strong) NSButton *captionToggle;
@property (strong) NSArray<NSDictionary *> *cues;
@property (strong) NSURLSessionDataTask *subtitleTask;
@property (strong) id timeObserver;
@property NSUInteger lastCueIndex;
@property double pendingResume;
@property BOOL restoringPosition;
@property float currentRate;
- (void)seekBy:(double)offset;
- (void)applyRate:(float)rate;
@end

static NSString *const SubtitlesKey = @"MyMediathekSubtitles";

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
        NSXMLDocument *document = [[NSXMLDocument alloc] initWithData:data options:0 error:nil];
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
    self.lastCueIndex = 0;
    [player seekToTime:CMTimeMakeWithSeconds(target, 600) toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero];
}
- (void)back:(id)sender { [self seekBy:-10]; }
- (void)forward:(id)sender { [self seekBy:10]; }
- (void)applyRate:(float)rate {
    rate = fmaxf(0.5f, fminf(3.0f, roundf(rate * 20.0f) / 20.0f));
    self.currentRate = rate;
    AVPlayer *player = self.video.player;
    player.defaultRate = rate;
    if (player.rate != 0) player.rate = rate;
    // Rebuild the menu so the current speed is always one of its entries.
    NSMutableArray<NSNumber *> *rates = [@[@0.5, @0.75, @1.0, @1.25, @1.5, @1.75, @2.0, @2.25, @2.5, @3.0] mutableCopy];
    if (![rates containsObject:@(rate)]) [rates addObject:@(rate)];
    [rates sortUsingSelector:@selector(compare:)];
    [self.speed removeAllItems];
    for (NSNumber *value in rates) {
        NSString *title = [[NSString stringWithFormat:@"%g×", value.floatValue] stringByReplacingOccurrencesOfString:@"." withString:@","];
        [self.speed addItemWithTitle:title];
        self.speed.lastItem.representedObject = value;
        if (fabsf(value.floatValue - rate) < 0.001f) [self.speed selectItem:self.speed.lastItem];
    }
}
- (void)changeSpeed:(id)sender {
    [self applyRate:[self.speed.selectedItem.representedObject floatValue]];
}
- (void)slower:(id)sender { [self applyRate:self.currentRate - 0.1f]; }
- (void)faster:(id)sender { [self applyRate:self.currentRate + 0.1f]; }
- (void)toggleCaptions:(id)sender {
    BOOL on = self.captionToggle.state == NSControlStateValueOn;
    [NSUserDefaults.standardUserDefaults setBool:on forKey:SubtitlesKey];
    [self updateCaption];
}
- (void)updateCaption {
    BOOL on = self.captionToggle.state == NSControlStateValueOn;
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
    [playerView.subtitleTask cancel];
    playerView.subtitleTask = nil;
    if (playerView.timeObserver) [playerView.video.player removeTimeObserver:playerView.timeObserver];
    playerView.timeObserver = nil;
    [playerView.video.player pause];
    [playerView removeFromSuperview];
    playerView = nil;
}

double mediathek_player_position(void) {
    if (!playerView || playerView.pendingResume > 0 || playerView.restoringPosition) return -1;
    AVPlayer *player = playerView.video.player;
    if (player.currentItem.status != AVPlayerItemStatusReadyToPlay) return -1;
    double position = CMTimeGetSeconds(player.currentTime);
    double duration = CMTimeGetSeconds(player.currentItem.duration);
    return isfinite(duration) && duration - position < 2 ? 0 : position;
}

bool mediathek_player_open(void *handle, const char *link, double resume, const char *subtitles) {
    if (!handle) return false;
    NSView *parent = (__bridge NSView *)handle;
    NSURL *url = parseWebURL(link);
    if (!parent || !url) return false;
    mediathek_player_close();
    playerView = [[MediathekPlayer alloc] init];
    playerView.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    AVPlayerView *video = [[AVPlayerView alloc] init];
    video.controlsStyle = AVPlayerViewControlsStyleFloating;
    video.showsFullScreenToggleButton = YES;
    // Bild-in-Bild: the video floats above other apps, movable and resizable.
    video.allowsPictureInPicturePlayback = YES;
    AVPlayerItem *item = [AVPlayerItem playerItemWithURL:url];
    item.audioTimePitchAlgorithm = AVAudioTimePitchAlgorithmSpectral;
    video.player = [AVPlayer playerWithPlayerItem:item];
    playerView.video = video;
    [playerView addSubview:video];

    NSButton *back = [NSButton buttonWithTitle:@"−10 s" target:playerView action:@selector(back:)];
    NSButton *forward = [NSButton buttonWithTitle:@"+10 s" target:playerView action:@selector(forward:)];
    NSButton *slower = [NSButton buttonWithTitle:@"−" target:playerView action:@selector(slower:)];
    slower.toolTip = @"Langsamer (0,1er-Schritte)";
    NSButton *faster = [NSButton buttonWithTitle:@"+" target:playerView action:@selector(faster:)];
    faster.toolTip = @"Schneller (0,1er-Schritte)";
    NSPopUpButton *speed = [[NSPopUpButton alloc] init];
    speed.toolTip = @"Wiedergabegeschwindigkeit";
    speed.target = playerView;
    speed.action = @selector(changeSpeed:);
    playerView.speed = speed;
    [playerView applyRate:1.0f];
    NSButton *captions = [NSButton checkboxWithTitle:@"Untertitel" target:playerView action:@selector(toggleCaptions:)];
    captions.toolTip = @"Untertitel im Bild einblenden";
    NSNumber *saved = [NSUserDefaults.standardUserDefaults objectForKey:SubtitlesKey];
    captions.state = (saved == nil || saved.boolValue) ? NSControlStateValueOn : NSControlStateValueOff;
    captions.enabled = NO;
    playerView.captionToggle = captions;
    NSStackView *controls = [NSStackView stackViewWithViews:@[back, forward, slower, speed, faster, captions]];
    controls.edgeInsets = NSEdgeInsetsMake(4, 8, 4, 8);
    controls.translatesAutoresizingMaskIntoConstraints = NO;
    [playerView addSubview:controls];
    video.translatesAutoresizingMaskIntoConstraints = NO;
    NSTextField *statusLabel = [NSTextField labelWithString:@"Video wird geladen …"];
    statusLabel.textColor = NSColor.whiteColor;
    statusLabel.translatesAutoresizingMaskIntoConstraints = NO;
    statusLabel.font = [NSFont systemFontOfSize:14 weight:NSFontWeightMedium];
    playerView.statusLabel = statusLabel;
    [playerView addSubview:statusLabel];
    NSTextField *caption = [NSTextField wrappingLabelWithString:@""];
    caption.alignment = NSTextAlignmentCenter;
    caption.textColor = NSColor.whiteColor;
    caption.font = [NSFont systemFontOfSize:20 weight:NSFontWeightSemibold];
    caption.drawsBackground = YES;
    caption.backgroundColor = [NSColor colorWithWhite:0 alpha:0.62];
    caption.translatesAutoresizingMaskIntoConstraints = NO;
    caption.hidden = YES;
    playerView.caption = caption;
    [playerView addSubview:caption positioned:NSWindowAbove relativeTo:video];
    [NSLayoutConstraint activateConstraints:@[
        [video.leadingAnchor constraintEqualToAnchor:playerView.leadingAnchor],
        [video.trailingAnchor constraintEqualToAnchor:playerView.trailingAnchor],
        [video.topAnchor constraintEqualToAnchor:playerView.topAnchor],
        [video.bottomAnchor constraintEqualToAnchor:controls.topAnchor],
        [controls.centerXAnchor constraintEqualToAnchor:playerView.centerXAnchor],
        [controls.bottomAnchor constraintEqualToAnchor:playerView.bottomAnchor],
        [statusLabel.centerXAnchor constraintEqualToAnchor:video.centerXAnchor],
        [statusLabel.centerYAnchor constraintEqualToAnchor:video.centerYAnchor],
        [caption.centerXAnchor constraintEqualToAnchor:video.centerXAnchor],
        [caption.bottomAnchor constraintEqualToAnchor:video.bottomAnchor constant:-72],
        [caption.widthAnchor constraintLessThanOrEqualToAnchor:video.widthAnchor multiplier:0.86]
    ]];
    __weak MediathekPlayer *weakView = playerView;
    playerView.timeObserver = [video.player addPeriodicTimeObserverForInterval:CMTimeMakeWithSeconds(0.1, 600)
                                                                         queue:dispatch_get_main_queue()
                                                                    usingBlock:^(CMTime time) { [weakView updateCaption]; }];
    NSURL *subtitleURL = parseWebURL(subtitles);
    if (subtitleURL) {
        NSURLSessionDataTask *task = [NSURLSession.sharedSession dataTaskWithURL:subtitleURL completionHandler:^(NSData *data, NSURLResponse *response, NSError *error) {
            if (error) return;
            NSArray *cues = data ? parseSubtitles(data) : @[];
            dispatch_async(dispatch_get_main_queue(), ^{
                MediathekPlayer *strongView = weakView;
                if (!strongView) return;
                strongView.cues = cues;
                strongView.lastCueIndex = 0;
                strongView.captionToggle.enabled = cues.count > 0;
                strongView.captionToggle.toolTip = cues.count ? @"Untertitel im Bild einblenden" : @"Für diese Sendung gibt es keine Untertitel";
            });
        }];
        playerView.subtitleTask = task;
        [task resume];
    } else {
        captions.toolTip = @"Für diese Sendung gibt es keine Untertitel";
    }
    playerView.wantsLayer = YES;
    playerView.layer.backgroundColor = NSColor.blackColor.CGColor;
    [parent addSubview:playerView positioned:NSWindowAbove relativeTo:nil];
    playerView.pendingResume = resume;
    if (resume <= 0) [video.player play];
    return true;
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
    if (!NSEqualRects(playerView.frame, frame)) playerView.frame = frame;
    AVPlayer *player = playerView.video.player;
    if (playerView.pendingResume > 0 && player.currentItem.status == AVPlayerItemStatusReadyToPlay) {
        double resume = playerView.pendingResume;
        playerView.pendingResume = 0;
        playerView.restoringPosition = YES;
        __weak MediathekPlayer *view = playerView;
        [player seekToTime:CMTimeMakeWithSeconds(resume, 600)
             toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero
             completionHandler:^(BOOL finished) {
            dispatch_async(dispatch_get_main_queue(), ^{
                MediathekPlayer *strongView = view;
                if (!strongView) return;
                strongView.restoringPosition = NO;
                if (finished && strongView.superview) [strongView.video.player play];
            });
        }];
    }
    BOOL failed = player.status == AVPlayerStatusFailed ||
        player.currentItem.status == AVPlayerItemStatusFailed;
    BOOL loading = player.currentItem.status == AVPlayerItemStatusUnknown ||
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
    playerView.lastCueIndex = 0;
    [playerView.video.player seekToTime:kCMTimeZero
                        toleranceBefore:kCMTimeZero
                         toleranceAfter:kCMTimeZero
                      completionHandler:^(BOOL finished) {
        dispatch_async(dispatch_get_main_queue(), ^{
            if (finished && playerView.superview) [playerView.video.player play];
        });
    }];
}

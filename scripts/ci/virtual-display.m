// A second display for a Mac that has none (CI): macOS has classes for it, but no header.
//
//     clang -fobjc-arc -framework Foundation -framework CoreGraphics virtual-display.m -o vd && ./vd &
//
// The display is there as long as the program runs. For tests only; phase itself does not use it.
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>

@interface CGVirtualDisplayDescriptor : NSObject
@property(retain, nonatomic) dispatch_queue_t queue;
@property(retain, nonatomic) NSString *name;
@property(nonatomic) unsigned int maxPixelsWide, maxPixelsHigh, serialNum, productID, vendorID;
@property(nonatomic) CGSize sizeInMillimeters;
@property(nonatomic) CGPoint redPrimary, greenPrimary, bluePrimary, whitePoint;
@end
@interface CGVirtualDisplayMode : NSObject
- (instancetype)initWithWidth:(unsigned int)w height:(unsigned int)h refreshRate:(double)hz;
@end
@interface CGVirtualDisplaySettings : NSObject
@property(retain, nonatomic) NSArray *modes;
@property(nonatomic) unsigned int hiDPI;
@end
@interface CGVirtualDisplay : NSObject
@property(readonly, nonatomic) unsigned int displayID;
- (instancetype)initWithDescriptor:(CGVirtualDisplayDescriptor *)d;
- (BOOL)applySettings:(CGVirtualDisplaySettings *)s;
@end

int main(void) {
    @autoreleasepool {
        CGVirtualDisplayDescriptor *d = [CGVirtualDisplayDescriptor new];
        d.queue = dispatch_get_main_queue();
        d.name = @"phase test";
        d.maxPixelsWide = 1280;
        d.maxPixelsHigh = 800;
        d.sizeInMillimeters = CGSizeMake(340, 212);
        d.serialNum = 1;
        d.productID = 0x1234;
        d.vendorID = 0x3456;
        d.redPrimary = CGPointMake(0.64, 0.33);
        d.greenPrimary = CGPointMake(0.30, 0.60);
        d.bluePrimary = CGPointMake(0.15, 0.06);
        d.whitePoint = CGPointMake(0.3127, 0.3290);
        static CGVirtualDisplay *display;
        display = [[CGVirtualDisplay alloc] initWithDescriptor:d];
        CGVirtualDisplaySettings *s = [CGVirtualDisplaySettings new];
        s.hiDPI = 0;
        s.modes = @[ [[CGVirtualDisplayMode alloc] initWithWidth:1280 height:800 refreshRate:60] ];
        BOOL ok = display && [display applySettings:s];
        // beside the main one, not a copy of it
        CGDisplayConfigRef c;
        if (ok && CGBeginDisplayConfiguration(&c) == kCGErrorSuccess) {
            CGConfigureDisplayMirrorOfDisplay(c, display.displayID, kCGNullDirectDisplay);
            CGConfigureDisplayOrigin(c, display.displayID, (int32_t)CGDisplayBounds(CGMainDisplayID()).size.width, 0);
            CGCompleteDisplayConfiguration(c, kCGConfigureForSession);
        }
        [NSThread sleepForTimeInterval:1];
        uint32_t ids[8], n = 0;
        CGGetActiveDisplayList(8, ids, &n);
        for (uint32_t i = 0; i < n; i++) {
            CGRect b = CGDisplayBounds(ids[i]);
            printf("display %u: %.0fx%.0f at %.0f,%.0f\n", ids[i], b.size.width, b.size.height, b.origin.x, b.origin.y);
        }
        printf("%s\n", ok && n > 1 ? "two displays" : "no second display");
        fflush(stdout);
        if (!ok || n < 2) return 1;
        dispatch_main();
    }
}

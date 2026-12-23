// Asks CoreUI for the icons of an Assets.car as iOS's IconServices does, then for its images and
// colors. CoreUI aborts on a catalog it does not expect: then this program dies of SIGABRT, as
// iconservicesagent did on an iPhone.
//
// usage: check-assets-car <Assets.car> <what>...
//   icon:<name>             in every size, idiom, scale and appearance; one for each device
//   image:<name>, color:<name>
//
// Exit: 0 all found, 1 something is missing, 2 CoreUI does not have what this program calls.

#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <dlfcn.h>
#import <objc/runtime.h>

@interface CUICatalog : NSObject
- (instancetype)initWithURL:(NSURL *)url error:(NSError **)error;
- (id)iconImageWithName:(NSString *)name
            scaleFactor:(double)scale
            deviceIdiom:(NSInteger)idiom
          deviceSubtype:(NSUInteger)subtype
           displayGamut:(NSInteger)gamut
        layoutDirection:(NSInteger)direction
    sizeClassHorizontal:(NSInteger)horizontal
      sizeClassVertical:(NSInteger)vertical
            desiredSize:(CGSize)size
         appearanceName:(NSString *)appearance;
- (id)imageWithName:(NSString *)name scaleFactor:(double)scale;
- (id)colorWithName:(NSString *)name displayGamut:(NSInteger)gamut;
@end

@interface CUINamedImage : NSObject
- (CGImageRef)image;
@end

static int missing = 0;

static void need(BOOL found, NSString *what) {
    if (!found) {
        missing++;
        printf("missing: %s\n", what.UTF8String);
    }
}

// Makes CoreUI decode the pixels too.
static BOOL draws(id image) {
    if (![image respondsToSelector:@selector(image)]) return NO;
    CGImageRef picture = [(CUINamedImage *)image image];
    if (!picture) return NO;
    CFDataRef data = CGDataProviderCopyData(CGImageGetDataProvider(picture));
    BOOL full = data && CFDataGetLength(data) > 0;
    if (data) CFRelease(data);
    return full;
}

static void icon(CUICatalog *catalog, NSString *name) {
    int asked = 0;
    NSArray *appearances = @[ NSNull.null, @"UIAppearanceAny", @"UIAppearanceLight",
                              @"UIAppearanceDark", @"ISAppearanceTintable" ];
    // 0 first: IconServices starts with it, to see if there is an icon at all.
    double sizes[] = {0, 20, 29, 38, 40, 60, 64, 68, 76, 83.5, 1024, 2048};
    for (NSInteger idiom = 0; idiom <= 6; idiom++) {
        BOOL found = NO;
        for (int scale = 0; scale <= 3; scale++) {
            for (size_t n = 0; n < sizeof sizes / sizeof *sizes; n++) {
                for (id appearance in appearances) {
                    for (NSInteger gamut = 0; gamut <= 1; gamut++) {
                        for (NSInteger direction = 0; direction <= 4; direction += 4) {
                            id image = [catalog iconImageWithName:name
                                                      scaleFactor:scale
                                                      deviceIdiom:idiom
                                                    deviceSubtype:0
                                                     displayGamut:gamut
                                                  layoutDirection:direction
                                              sizeClassHorizontal:0
                                                sizeClassVertical:0
                                                      desiredSize:CGSizeMake(sizes[n], sizes[n])
                                                   appearanceName:appearance == NSNull.null
                                                                      ? nil
                                                                      : appearance];
                            asked++;
                            // Once for each size: decoding is slow.
                            if (image && gamut == 0 && direction == 0) found |= draws(image);
                        }
                    }
                }
            }
        }
        if (idiom == 1 || idiom == 2)
            need(found, [NSString stringWithFormat:@"icon %@ for the idiom %ld", name, (long)idiom]);
    }
    printf("icon %s: asked %d times\n", name.UTF8String, asked);
}

int main(int count, char **arguments) {
    @autoreleasepool {
        if (count < 2) return 2;
        if (!dlopen("/System/Library/PrivateFrameworks/CoreUI.framework/CoreUI", RTLD_NOW)) {
            fprintf(stderr, "CoreUI: %s\n", dlerror());
            return 2;
        }
        Class class = NSClassFromString(@"CUICatalog");
        SEL calls[] = {
            @selector(initWithURL:error:),
            @selector(iconImageWithName:scaleFactor:deviceIdiom:deviceSubtype:displayGamut:layoutDirection:sizeClassHorizontal:sizeClassVertical:desiredSize:appearanceName:),
            @selector(imageWithName:scaleFactor:),
            @selector(colorWithName:displayGamut:),
        };
        for (size_t n = 0; n < sizeof calls / sizeof *calls; n++) {
            if (![class instancesRespondToSelector:calls[n]]) {
                fprintf(stderr, "this CoreUI has no %s\n", sel_getName(calls[n]));
                return 2;
            }
        }
        NSError *error = nil;
        CUICatalog *catalog = [[class alloc] initWithURL:[NSURL fileURLWithPath:@(arguments[1])]
                                                   error:&error];
        if (!catalog) {
            printf("not opened: %s\n", error.description.UTF8String);
            return 1;
        }
        for (int n = 2; n < count; n++) {
            NSArray<NSString *> *what = [@(arguments[n]) componentsSeparatedByString:@":"];
            if (what.count != 2) return 2;
            if ([what[0] isEqual:@"icon"]) {
                icon(catalog, what[1]);
            } else if ([what[0] isEqual:@"image"]) {
                for (int scale = 1; scale <= 3; scale++)
                    need(draws([catalog imageWithName:what[1] scaleFactor:scale]),
                         [NSString stringWithFormat:@"image %@ at %dx", what[1], scale]);
            } else if ([what[0] isEqual:@"color"]) {
                for (NSInteger gamut = 0; gamut <= 1; gamut++)
                    need([catalog colorWithName:what[1] displayGamut:gamut] != nil,
                         [NSString stringWithFormat:@"color %@", what[1]]);
            } else {
                return 2;
            }
        }
        fflush(stdout);
        return missing ? 1 : 0;
    }
}

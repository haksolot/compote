#import "LegacyAnswer.h"

#if !__has_feature(objc_arc)
#error "ARC is off"
#endif

@implementation LegacyAnswer
+ (NSInteger)answer {
    return LEGACY_ANSWER;
}
@end

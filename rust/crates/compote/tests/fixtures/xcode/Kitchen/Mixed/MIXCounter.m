#import "MIXCounter.h"
#import "Mixed-Swift.h"

@implementation MIXCounter {
    NSInteger _value;
}

- (NSInteger)next {
    _value += [MixedStep step];
    return _value;
}
@end

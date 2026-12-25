#import <UIKit/UIKit.h>

NS_ASSUME_NONNULL_BEGIN

/// One small AdMob banner, 320 x 50 points.
@interface AdBanner : NSObject

/// The banner, once an ad has loaded and until `remove` is called.
@property(nonatomic, readonly, nullable) UIView *view;
/// Whether the user must be able to change their ad privacy choices.
@property(nonatomic, readonly) BOOL needsPrivacyOptions;

/// Loads an ad, after asking for consent where that is needed. Call on the main thread.
- (void)loadUnit:(NSString *)unitID
            from:(UIViewController *)controller
      completion:(void (^)(BOOL loaded))completion;
- (void)remove;
- (void)showPrivacyOptionsFrom:(UIViewController *)controller completion:(void (^)(void))completion;

@end

NS_ASSUME_NONNULL_END

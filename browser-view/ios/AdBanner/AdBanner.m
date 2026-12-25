#import "AdBanner.h"

// Tauri builds this package with `swift build`, which takes it for a Mac package and so cannot use
// Google's iOS-only SDK. The Xcode project links the SDK instead (see src-tauri/ios-project.yml).
// Until then, these are the parts of its headers that are used here, and the classes are looked up
// by name so that nothing refers to them before that last step.

typedef struct {
  CGSize size;
  NSUInteger flags;
} GADAdSize;

@interface GADMobileAds : NSObject
+ (GADMobileAds *)sharedInstance;
- (void)startWithCompletionHandler:(void (^)(id status))completion;
@end

@interface GADRequest : NSObject
+ (instancetype)request;
@end

@interface GADBannerView : UIView
- (instancetype)initWithAdSize:(GADAdSize)adSize;
@property(nonatomic, copy) NSString *adUnitID;
@property(nonatomic, weak) UIViewController *rootViewController;
@property(nonatomic, weak) id delegate;
- (void)loadRequest:(GADRequest *)request;
@end

@interface UMPRequestParameters : NSObject
@end

@interface UMPConsentInformation : NSObject
+ (UMPConsentInformation *)sharedInstance;
@property(nonatomic, readonly) BOOL canRequestAds;
@property(nonatomic, readonly) NSInteger privacyOptionsRequirementStatus;
- (void)requestConsentInfoUpdateWithParameters:(UMPRequestParameters *)parameters
                             completionHandler:(void (^)(NSError *error))handler;
@end

@interface UMPConsentForm : NSObject
+ (void)loadAndPresentIfRequiredFromViewController:(UIViewController *)controller
                                 completionHandler:(void (^)(NSError *error))handler;
+ (void)presentPrivacyOptionsFormFromViewController:(UIViewController *)controller
                                  completionHandler:(void (^)(NSError *error))handler;
@end

static const NSInteger UMPPrivacyOptionsRequired = 1;
static NSString *const kTestUnits = @"ca-app-pub-3940256099942544/";

#define SDK(name) ((Class)NSClassFromString(@ #name))

@implementation AdBanner {
  GADBannerView *_banner;
  void (^_completion)(BOOL);
  NSUInteger _attempt;
}

- (UIView *)view {
  return _completion ? nil : _banner;
}

- (BOOL)needsPrivacyOptions {
  UMPConsentInformation *consent = [SDK(UMPConsentInformation) sharedInstance];
  return consent.privacyOptionsRequirementStatus == UMPPrivacyOptionsRequired;
}

- (void)loadUnit:(NSString *)unitID
            from:(UIViewController *)controller
      completion:(void (^)(BOOL))completion {
  [self remove];
  if (!SDK(GADBannerView)) {
    completion(NO);
    return;
  }
  _completion = [completion copy];
  NSUInteger attempt = _attempt;
  void (^request)(void) = ^{
    // Removed while the user was answering.
    if (self->_attempt != attempt) return;
    [[SDK(GADMobileAds) sharedInstance] startWithCompletionHandler:nil];
    GADAdSize size = {.size = CGSizeMake(320, 50), .flags = 0};
    self->_banner = [[SDK(GADBannerView) alloc] initWithAdSize:size];
    self->_banner.adUnitID = unitID;
    self->_banner.rootViewController = controller;
    self->_banner.delegate = self;
    [self->_banner loadRequest:[SDK(GADRequest) request]];
  };
  // Google's test ads need no consent, and have no form to ask for it.
  if ([unitID hasPrefix:kTestUnits]) {
    request();
    return;
  }
  UMPConsentInformation *consent = [SDK(UMPConsentInformation) sharedInstance];
  [consent requestConsentInfoUpdateWithParameters:[[SDK(UMPRequestParameters) alloc] init]
                                completionHandler:^(NSError *error) {
    [SDK(UMPConsentForm) loadAndPresentIfRequiredFromViewController:controller
                                                  completionHandler:^(NSError *formError) {
      if (consent.canRequestAds) request();
      else if (self->_attempt == attempt) [self finish:NO];
    }];
  }];
}

- (void)remove {
  _attempt++;
  [_banner removeFromSuperview];
  _banner.delegate = nil;
  _banner = nil;
  [self finish:NO];
}

- (void)showPrivacyOptionsFrom:(UIViewController *)controller completion:(void (^)(void))completion {
  [SDK(UMPConsentForm) presentPrivacyOptionsFormFromViewController:controller
                                                 completionHandler:^(NSError *error) {
    completion();
  }];
}

- (void)finish:(BOOL)loaded {
  void (^completion)(BOOL) = _completion;
  _completion = nil;
  if (completion) completion(loaded);
}

// GADBannerViewDelegate. Also called each time Google replaces the ad.

- (void)bannerViewDidReceiveAd:(GADBannerView *)bannerView {
  [self finish:YES];
}

- (void)bannerView:(GADBannerView *)bannerView didFailToReceiveAdWithError:(NSError *)error {
  NSLog(@"LeanBrowser: no AdMob ad: %@", error.localizedDescription);
  if (_completion) [self remove];
}

@end

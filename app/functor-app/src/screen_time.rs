//! Screen Time, off in the app's web views (macOS).
//!
//! WebKit has a web view on an http page observe the user's Screen Time
//! settings, which arrive on another thread. One freed as they arrive throws
//! `Cannot remove an observer <WKScreenTimeConfigurationObserver …>` and takes
//! the app down (https://bugs.webkit.org/show_bug.cgi?id=303024). Only the
//! app's own page loads here, so there is nothing for Screen Time to limit.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, sel, ClassType, MainThreadMarker};
use objc2_foundation::{ns_string, NSArray, NSString};
use objc2_web_kit::{WKPreferences, WKWebViewConfiguration};
use wry::{WebView, WebViewExtMacOS};

/// A web view configuration with Screen Time off; the default one if this
/// WebKit has no such switch (it isn't public API).
pub(crate) fn off() -> Retained<WKWebViewConfiguration> {
    let main = MainThreadMarker::new().expect("windows open on the main thread");
    // SAFETY: on the main thread, and each private method is called only if
    // WebKit has it, with the types it declares.
    unsafe {
        let configuration = WKWebViewConfiguration::new(main);
        let preferences = configuration.preferences();
        let set = sel!(_setEnabled:forFeature:);
        let class = WKPreferences::class();
        if class.class_method(sel!(_features)).is_some() && class.instance_method(set).is_some() {
            let features: Retained<NSArray<AnyObject>> = msg_send![class, _features];
            for feature in features {
                if !feature.class().responds_to(sel!(key)) {
                    break;
                }
                let key: Retained<NSString> = msg_send![&feature, key];
                if key.isEqualToString(ns_string!("ScreenTimeEnabled")) {
                    let _: () = msg_send![&preferences, _setEnabled: false, forFeature: &*feature];
                }
            }
        }
        configuration
    }
}

/// Whether `webview` observes Screen Time's settings (`--window-smoke`).
pub(crate) fn observed(webview: &WebView) -> bool {
    let webview = webview.webview();
    let object: &AnyObject = &webview;
    let Some(observer) = object.class().instance_variable(c"_screenTimeConfigurationObserver") else {
        return false;
    };
    // SAFETY: the ivar is one pointer (WebKit's `RetainPtr`) at its offset in
    // a live object, read on the main thread, which sets it.
    unsafe {
        !std::ptr::from_ref(object)
            .byte_offset(observer.offset())
            .cast::<*const AnyObject>()
            .read()
            .is_null()
    }
}

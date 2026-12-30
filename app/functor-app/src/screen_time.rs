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

/// `--window-smoke`'s check that `webview`, once its page has loaded, doesn't
/// observe Screen Time's settings: freeing one that does can abort the app.
pub(crate) fn smoke(webview: &WebView, which: &str) -> bool {
    let observed = observed(webview);
    eprintln!(
        "[functor-app] window smoke: {which} {}",
        match observed {
            Some(false) => "doesn't observe Screen Time",
            Some(true) => "observes Screen Time, so closing it can abort the app",
            None => "can't be checked for Screen Time: this WebKit has no such field",
        }
    );
    observed != Some(true)
}

/// Whether `webview` observes Screen Time's settings; `None` if this WebKit
/// doesn't keep that where we look.
fn observed(webview: &WebView) -> Option<bool> {
    let webview = webview.webview();
    let object: &AnyObject = &webview;
    let observer = object.class().instance_variable(c"_screenTimeConfigurationObserver")?;
    // SAFETY: the ivar is one pointer (WebKit's `RetainPtr`) at its offset in
    // a live object, read on the main thread, which sets it.
    let observer = unsafe {
        std::ptr::from_ref(object)
            .byte_offset(observer.offset())
            .cast::<*const AnyObject>()
            .read()
    };
    Some(!observer.is_null())
}

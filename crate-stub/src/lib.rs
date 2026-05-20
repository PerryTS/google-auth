//! Stub for `perry-google-auth` on platforms without a first-party
//! Google Sign In SDK (Linux, Windows, tvOS, watchOS, visionOS).
//! Every entry point resolves immediately with
//! `{ success: false, error: "unsupported-platform" }` so callers
//! can fall back to a system-browser OAuth flow without
//! special-casing the binding's presence.

use perry_ffi::{JsPromise, Promise};

fn resolved_with(msg: &str) -> *mut Promise {
    let promise = JsPromise::new();
    let raw = promise.as_raw();
    promise.resolve_string(msg);
    raw
}

const UNSUPPORTED: &str = "{\"success\":false,\"error\":\"unsupported-platform\"}";

#[no_mangle]
pub extern "C" fn js_google_auth_sign_in() -> *mut Promise {
    resolved_with(UNSUPPORTED)
}

#[no_mangle]
pub extern "C" fn js_google_auth_silent_sign_in() -> *mut Promise {
    resolved_with(UNSUPPORTED)
}

#[no_mangle]
pub extern "C" fn js_google_auth_sign_out() -> *mut Promise {
    resolved_with(UNSUPPORTED)
}

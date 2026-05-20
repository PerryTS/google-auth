//! Google Sign In bindings for Perry on Apple platforms — closes
//! PerryTS/perry#1138 (follow-up to #674).
//!
//! Same shim shape as `@perryts/storekit`: every exported
//! `js_google_auth_*` function allocates a [`JsPromise`], hands the
//! underlying `*mut Promise` to a Swift `@_cdecl` entry point as the
//! callback context, and returns the same pointer to the perry
//! runtime. The Swift bridge runs the SDK flow on the main thread
//! (UIKit / AppKit requirement) and invokes [`google_auth_callback`]
//! once with a JSON-stringified `GoogleSignInResult`. The perry-ffi
//! resolution machinery queues the actual fulfillment back onto
//! perry's main thread.
//!
//! Configuration (`GIDClientID`, `GIDServerClientID`, `GIDDefaultScopes`)
//! is read by the Swift side from `Bundle.main.infoDictionary` — perry's
//! compile pipeline writes those keys into the produced `Info.plist`
//! from `[google_auth]` in `perry.toml`.

use perry_ffi::{JsPromise, Promise};
use std::os::raw::{c_char, c_void};

extern "C" {
    fn perry_google_auth_bridge_sign_in(
        ctx: *mut c_void,
        callback: extern "C" fn(*mut c_void, *const c_char),
    );

    fn perry_google_auth_bridge_silent_sign_in(
        ctx: *mut c_void,
        callback: extern "C" fn(*mut c_void, *const c_char),
    );

    fn perry_google_auth_bridge_sign_out(
        ctx: *mut c_void,
        callback: extern "C" fn(*mut c_void, *const c_char),
    );
}

/// Called by the Swift bridge exactly once per outstanding promise.
/// Reconstructs the `JsPromise` from the raw pointer the FFI entry
/// passed in as `context`, resolves it with the Swift-built JSON
/// string, and lets the perry runtime carry the result back to the
/// awaiter.
extern "C" fn google_auth_callback(context: *mut c_void, result: *const c_char) {
    let promise = unsafe { JsPromise::from_raw(context as *mut Promise) };
    let result_str = if result.is_null() {
        "{\"success\":false,\"error\":\"null-result-from-bridge\"}"
    } else {
        unsafe { std::ffi::CStr::from_ptr(result) }
            .to_str()
            .unwrap_or("{\"success\":false,\"error\":\"non-utf8-result-from-bridge\"}")
    };
    promise.resolve_string(result_str);
}

/// `js_google_auth_sign_in(): Promise<string>` — interactive Google
/// Sign In. Resolves to a JSON-stringified `GoogleSignInResult`.
/// The promise never rejects.
#[no_mangle]
pub extern "C" fn js_google_auth_sign_in() -> *mut Promise {
    let promise = JsPromise::new();
    let raw = promise.as_raw();
    unsafe { perry_google_auth_bridge_sign_in(raw as *mut c_void, google_auth_callback) };
    raw
}

/// `js_google_auth_silent_sign_in(): Promise<string>` — restore a
/// previous sign-in via `restorePreviousSignIn`. Resolves
/// `{ success: false, error: "no-cached-session" }` when there is no
/// stored credential.
#[no_mangle]
pub extern "C" fn js_google_auth_silent_sign_in() -> *mut Promise {
    let promise = JsPromise::new();
    let raw = promise.as_raw();
    unsafe { perry_google_auth_bridge_silent_sign_in(raw as *mut c_void, google_auth_callback) };
    raw
}

/// `js_google_auth_sign_out(): Promise<string>` — clear cached
/// credentials. Resolves to a `GoogleSignInResult` with
/// `success: true` and empty token fields.
#[no_mangle]
pub extern "C" fn js_google_auth_sign_out() -> *mut Promise {
    let promise = JsPromise::new();
    let raw = promise.as_raw();
    unsafe { perry_google_auth_bridge_sign_out(raw as *mut c_void, google_auth_callback) };
    raw
}

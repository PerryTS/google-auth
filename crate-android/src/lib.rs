//! Google Sign In bindings for Perry on Android — closes
//! PerryTS/perry#1138 (follow-up to #674).
//!
//! Flow per call:
//!   1. `js_google_auth_sign_in()` allocates a [`JsPromise`], stashes
//!      it in [`PENDING`] keyed by a monotonic id, and returns the
//!      raw `*mut Promise` so perry's async runtime hands the
//!      `Promise<string>` to the JS side.
//!   2. Same call invokes `com.perryts.googleauth.PerryGoogleAuth
//!      .signIn(id)` via JNI. The Kotlin side runs
//!      `CredentialManager.getCredential` with `GetGoogleIdOption`
//!      on the main scope.
//!   3. When Kotlin completes (success, cancel, no credential, or
//!      error) it invokes
//!      [`Java_com_perryts_googleauth_PerryGoogleAuth_nativeResolveResult`]
//!      with the same `id` and a JSON `GoogleSignInResult`. This
//!      drains [`PENDING`] and resolves the matching `JsPromise`.
//!
//! The JavaVM pointer comes from a weak host-supplied symbol
//! ([`perry_android_jvm`]). `perry-ui-android` exports that symbol
//! from its `JNI_OnLoad`; standalone test/CI builds that don't
//! link perry-ui-android leave it unresolved and every entry point
//! resolves with `{"success":false,"error":"jvm-unavailable"}`
//! instead of crashing.

use perry_ffi::{JsPromise, Promise};
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex, OnceLock,
};

// `jni` crate types — only meaningful on android, but the crate compiles
// on every target (cargo workspaces probe all features), so the FFI
// declarations live at the top level.
use jni::objects::{JObject, JString, JValue};
use jni::sys::JavaVM as RawJavaVM;
use jni::JavaVM;

extern "C" {
    /// Provided by `perry-ui-android`. Returns the cached
    /// `JavaVM*` that the Android runtime handed to perry on
    /// `JNI_OnLoad`. Declared as a weak symbol via the linker
    /// (--undefined behaviour: null if perry-ui-android isn't in
    /// the link). Standalone unit-test builds that don't link
    /// perry-ui-android route through the null-check in
    /// [`with_env`] and resolve `{"error":"jvm-unavailable"}`.
    fn perry_android_jvm() -> *mut RawJavaVM;
}

/// Wrapper making the stashed `*mut Promise` `Send`, which the
/// `static` below needs (`Mutex<T>` is only `Sync` when `T: Send`,
/// and raw pointers are `!Send`).
struct PendingPromise(*mut Promise);

// SAFETY: the pointer is an opaque handle from
// `JsPromise::new().as_raw()` and is never dereferenced while it
// sits in the map. It leaves the map exactly once (`take`) and is
// rebuilt via `JsPromise::from_raw` on whichever thread resolves
// it — cross-thread resolution is the crate's design, since the
// Kotlin credential callback arrives on a JNI thread.
unsafe impl Send for PendingPromise {}

/// Map from monotonic id → pending JsPromise. The id flows through
/// Kotlin as a `Long`; on callback we look the entry up here.
static PENDING: OnceLock<Mutex<HashMap<u64, PendingPromise>>> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn pending() -> &'static Mutex<HashMap<u64, PendingPromise>> {
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

fn enqueue(promise: *mut Promise) -> u64 {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    pending().lock().unwrap().insert(id, PendingPromise(promise));
    id
}

fn take(id: u64) -> Option<*mut Promise> {
    pending().lock().unwrap().remove(&id).map(|p| p.0)
}

fn resolve_immediately(promise_raw: *mut Promise, json: &str) {
    let promise = unsafe { JsPromise::from_raw(promise_raw) };
    promise.resolve_string(json);
}

/// Run `f` with an attached JNIEnv, or resolve the pending promise
/// with `error_json` if the JavaVM isn't available.
fn with_env<F>(promise_id: u64, error_json: &'static str, f: F)
where
    F: FnOnce(&mut jni::JNIEnv) -> Result<(), jni::errors::Error>,
{
    let raw = unsafe { perry_android_jvm() };
    if raw.is_null() {
        if let Some(p) = take(promise_id) {
            resolve_immediately(p, error_json);
        }
        return;
    }
    let vm = match unsafe { JavaVM::from_raw(raw) } {
        Ok(v) => v,
        Err(_) => {
            if let Some(p) = take(promise_id) {
                resolve_immediately(p, error_json);
            }
            return;
        }
    };
    let mut env = match vm.attach_current_thread() {
        Ok(e) => e,
        Err(_) => {
            if let Some(p) = take(promise_id) {
                resolve_immediately(p, error_json);
            }
            return;
        }
    };
    if let Err(_) = f(&mut env) {
        if let Some(p) = take(promise_id) {
            resolve_immediately(p, error_json);
        }
    }
}

fn call_kotlin(promise_id: u64, method: &str) {
    with_env(
        promise_id,
        "{\"success\":false,\"error\":\"jvm-unavailable\"}",
        |env| {
            let cls = env.find_class("com/perryts/googleauth/PerryGoogleAuth")?;
            env.call_static_method(cls, method, "(J)V", &[JValue::Long(promise_id as i64)])?;
            Ok(())
        },
    );
}

// JsPromise is a `#[repr(transparent)]` newtype over `*mut Promise`
// with no `Drop` impl — the raw pointer in `PENDING` stays valid
// after the local `promise` value goes out of scope. Resolution
// rebuilds the promise via `JsPromise::from_raw` exactly once
// inside `resolve_immediately`.

#[no_mangle]
pub extern "C" fn js_google_auth_sign_in() -> *mut Promise {
    let raw = JsPromise::new().as_raw();
    let id = enqueue(raw);
    call_kotlin(id, "signIn");
    raw
}

#[no_mangle]
pub extern "C" fn js_google_auth_silent_sign_in() -> *mut Promise {
    let raw = JsPromise::new().as_raw();
    let id = enqueue(raw);
    call_kotlin(id, "silentSignIn");
    raw
}

#[no_mangle]
pub extern "C" fn js_google_auth_sign_out() -> *mut Promise {
    let raw = JsPromise::new().as_raw();
    let id = enqueue(raw);
    call_kotlin(id, "signOut");
    raw
}

/// Kotlin-callable JNI entry. The Kotlin `external fun
/// nativeResolveResult(promiseId: Long, jsonResult: String)` binds
/// to this symbol. Reconstructs the stashed `JsPromise` and resolves
/// it with the JSON result.
#[no_mangle]
pub extern "system" fn Java_com_perryts_googleauth_PerryGoogleAuth_nativeResolveResult<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: JObject<'local>,
    promise_id: jni::sys::jlong,
    json_result: JString<'local>,
) {
    let id = promise_id as u64;
    let Some(promise_raw) = take(id) else { return };

    let json: String = match env.get_string(&json_result) {
        Ok(s) => s.into(),
        Err(_) => "{\"success\":false,\"error\":\"non-utf8-result-from-bridge\"}".to_string(),
    };
    resolve_immediately(promise_raw, &json);
}

//! Compile the Swift Google Sign In bridge into a static library on
//! Apple targets so the bridge symbols are visible to the Rust FFI
//! layer and to the perry-compile linker stage. On non-Apple targets
//! this is a no-op.
//!
//! The Swift source uses `#if canImport(GoogleSignIn)` so it compiles
//! cleanly with or without the SDK on the framework search path:
//! without it, the bridge entry points return
//! `{"success":false,"error":"framework-not-linked"}` and no
//! GoogleSignIn symbols are referenced at link time. Apps that opt
//! in to real Sign In set `PERRY_GOOGLE_SIGN_IN_FRAMEWORK_DIR` to
//! the directory containing `GoogleSignIn.framework`; build.rs
//! forwards that to swiftc via `-F` and to the link line via
//! `cargo:rustc-link-search=framework`.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    let swift_source = Path::new(&manifest_dir).join("swift/google_auth_bridge.swift");
    println!("cargo:rerun-if-changed={}", swift_source.display());
    println!("cargo:rerun-if-env-changed=PERRY_GOOGLE_SIGN_IN_FRAMEWORK_DIR");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "ios" && target_os != "macos" && target_os != "tvos" && target_os != "watchos"
    {
        // Non-Apple — Swift bridge is irrelevant; the Rust side
        // already gates the platform module on cfg(target_os).
        return;
    }

    let target = env::var("TARGET").unwrap_or_default();
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    let (swift_target, sdk_name) = pick_swift_target(&target);

    let sdk_path = match xcrun(&["--sdk", &sdk_name, "--show-sdk-path"]) {
        Some(p) => p,
        None => {
            // xcrun missing — emit a warning but still let the
            // workspace build (the Rust side falls through to the
            // same `framework-not-linked` shape via static guards).
            println!(
                "cargo:warning=perry-ext-google-auth: skipping Swift bridge build (xcrun not found)"
            );
            emit_fallback_stub(&out_dir);
            return;
        }
    };

    let swiftc = xcrun(&["--sdk", &sdk_name, "--find", "swiftc"]).unwrap_or_else(|| {
        println!("cargo:warning=perry-ext-google-auth: swiftc not found via xcrun, using `swiftc` from PATH");
        "swiftc".to_string()
    });

    let output_lib = out_dir.join("libperry_google_auth_bridge.a");

    let mut cmd = Command::new(&swiftc);
    cmd.args([
        "-emit-library",
        "-static",
        "-module-name",
        "PerryGoogleAuthBridge",
        "-target",
        &swift_target,
        "-sdk",
        &sdk_path,
        "-O",
    ]);
    // Opt-in real-SDK path: pass `-F` so `canImport(GoogleSignIn)` resolves.
    if let Ok(fw_dir) = env::var("PERRY_GOOGLE_SIGN_IN_FRAMEWORK_DIR") {
        cmd.args(["-F", &fw_dir]);
        println!("cargo:rustc-link-search=framework={}", fw_dir);
        println!("cargo:rustc-link-lib=framework=GoogleSignIn");
    }
    cmd.arg("-o")
        .arg(&output_lib)
        .arg(&swift_source);

    let status = match cmd.status() {
        Ok(s) => s,
        Err(e) => {
            println!(
                "cargo:warning=perry-ext-google-auth: swiftc failed to spawn ({}); shipping fallback stub",
                e
            );
            emit_fallback_stub(&out_dir);
            return;
        }
    };
    if !status.success() {
        println!(
            "cargo:warning=perry-ext-google-auth: swiftc returned {} compiling google_auth_bridge.swift; shipping fallback stub",
            status
        );
        emit_fallback_stub(&out_dir);
        return;
    }

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=perry_google_auth_bridge");

    // Make Swift runtime libraries available to the final link.
    add_swift_runtime_search_paths(&sdk_path, &sdk_name);
}

fn pick_swift_target(target: &str) -> (String, String) {
    match target {
        t if t.contains("aarch64-apple-ios") && t.contains("sim") => (
            "arm64-apple-ios17.0-simulator".to_string(),
            "iphonesimulator".to_string(),
        ),
        t if t.contains("aarch64-apple-ios") => (
            "arm64-apple-ios17.0".to_string(),
            "iphoneos".to_string(),
        ),
        t if t.contains("x86_64-apple-ios") => (
            "x86_64-apple-ios17.0-simulator".to_string(),
            "iphonesimulator".to_string(),
        ),
        t if t.contains("aarch64-apple-tvos") && t.contains("sim") => (
            "arm64-apple-tvos17.0-simulator".to_string(),
            "appletvsimulator".to_string(),
        ),
        t if t.contains("aarch64-apple-tvos") => (
            "arm64-apple-tvos17.0".to_string(),
            "appletvos".to_string(),
        ),
        t if t.contains("aarch64-apple-watchos") && t.contains("sim") => (
            "arm64_32-apple-watchos10.0-simulator".to_string(),
            "watchsimulator".to_string(),
        ),
        t if t.contains("aarch64-apple-watchos") => (
            "arm64_32-apple-watchos10.0".to_string(),
            "watchos".to_string(),
        ),
        t if t.contains("aarch64-apple-darwin") => (
            "arm64-apple-macosx13.0".to_string(),
            "macosx".to_string(),
        ),
        t if t.contains("x86_64-apple-darwin") => (
            "x86_64-apple-macosx13.0".to_string(),
            "macosx".to_string(),
        ),
        _ => (
            "arm64-apple-macosx13.0".to_string(),
            "macosx".to_string(),
        ),
    }
}

fn xcrun(args: &[&str]) -> Option<String> {
    let out = Command::new("xcrun").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?;
    Some(s.trim().to_string())
}

fn add_swift_runtime_search_paths(sdk_path: &str, sdk_name: &str) {
    let sdk_swift = format!("{}/usr/lib/swift", sdk_path);
    if Path::new(&sdk_swift).exists() {
        println!("cargo:rustc-link-search=native={}", sdk_swift);
    }
    if let Some(toolchain_swift) = xcrun(&["--toolchain", "default", "--find", "swift"]) {
        let toolchain_dir = Path::new(&toolchain_swift)
            .parent()
            .and_then(|p| p.parent());
        if let Some(td) = toolchain_dir {
            let p = td.join("lib/swift").join(sdk_name);
            if p.exists() {
                println!("cargo:rustc-link-search=native={}", p.display());
            }
        }
    }
}

/// When swiftc isn't available, emit a tiny C stub that provides the
/// three bridge symbols returning `framework-not-linked`. Keeps the
/// final link green on Apple targets even when the swiftc toolchain
/// is broken — same observable result as `canImport(GoogleSignIn)`
/// being false at compile time.
fn emit_fallback_stub(out_dir: &Path) {
    let stub_c = out_dir.join("perry_google_auth_bridge_stub.c");
    let stub_body = r#"
#include <stddef.h>

typedef void (*perry_google_auth_cb)(void *, const char *);

static const char *PERRY_GOOGLE_AUTH_STUB_JSON =
    "{\"success\":false,\"error\":\"framework-not-linked\"}";

void perry_google_auth_bridge_sign_in(void *ctx, perry_google_auth_cb cb) {
    cb(ctx, PERRY_GOOGLE_AUTH_STUB_JSON);
}
void perry_google_auth_bridge_silent_sign_in(void *ctx, perry_google_auth_cb cb) {
    cb(ctx, PERRY_GOOGLE_AUTH_STUB_JSON);
}
void perry_google_auth_bridge_sign_out(void *ctx, perry_google_auth_cb cb) {
    cb(ctx, PERRY_GOOGLE_AUTH_STUB_JSON);
}
"#;
    std::fs::write(&stub_c, stub_body).expect("write stub C");
    cc::Build::new()
        .file(&stub_c)
        .compile("perry_google_auth_bridge");
}

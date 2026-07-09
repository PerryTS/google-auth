// Google Sign In Swift bridge for `@perryts/google-auth` (#1138).
//
// Exposes three `@_cdecl` entry points the Rust side calls. Each
// runs the SDK flow on the main thread (UIKit/AppKit requirement)
// and reports the structured `GoogleSignInResult` back via the
// supplied C callback as a JSON string.
//
// The bridge is conditionally compiled:
//
//   * `#if canImport(GoogleSignIn)` — real SDK path. Requires the
//     `GoogleSignIn` framework to be on the swiftc framework search
//     path at compile time and on the linker search path at app
//     link time. Set `PERRY_GOOGLE_SIGN_IN_FRAMEWORK_DIR` at build
//     time to point at the directory containing
//     `GoogleSignIn.framework` (and its dependency
//     `GTMSessionFetcher.framework` / `GoogleUtilities.framework` /
//     `AppAuth.framework`).
//   * Otherwise — every entry point reports
//     `{ success: false, error: "framework-not-linked" }` so apps
//     that opted in to `@perryts/google-auth` but haven't yet
//     wired the SwiftPM dependency get a clear diagnostic instead
//     of a missing-symbol link error.

import Foundation

#if canImport(GoogleSignIn) && (canImport(UIKit) || canImport(AppKit))
import GoogleSignIn
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

private func emit(
    _ ctx: UnsafeMutableRawPointer?,
    _ callback: @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>) -> Void,
    _ json: String
) {
    json.withCString { ptr in callback(ctx, ptr) }
}

private func serializeUser(_ user: GIDGoogleUser, serverAuthCode: String? = nil) -> String {
    // Hand-rolled JSON to avoid pulling Foundation's JSONSerialization
    // through a wrapper — the field set is fixed and small.
    func escape(_ s: String) -> String {
        var out = ""
        for ch in s.unicodeScalars {
            switch ch {
            case "\"": out += "\\\""
            case "\\": out += "\\\\"
            case "\n": out += "\\n"
            case "\r": out += "\\r"
            case "\t": out += "\\t"
            default:
                if ch.value < 0x20 {
                    out += String(format: "\\u%04x", ch.value)
                } else {
                    out += String(ch)
                }
            }
        }
        return out
    }

    let profile = user.profile
    let idToken = user.idToken?.tokenString ?? ""
    let accessToken = user.accessToken.tokenString
    let scopes = (user.grantedScopes ?? []).map { "\"\(escape($0))\"" }.joined(separator: ",")

    var fields: [String] = [
        "\"success\":true",
        "\"idToken\":\"\(escape(idToken))\"",
        "\"accessToken\":\"\(escape(accessToken))\"",
        "\"userId\":\"\(escape(user.userID ?? ""))\"",
        "\"email\":\"\(escape(profile?.email ?? ""))\"",
        // GIDProfileData has no `emailVerified` flag — Google only
        // emits verified emails through this SDK path, so we always
        // report true. The server-side ID-token verification is the
        // source of truth either way.
        "\"emailVerified\":true",
        "\"grantedScopes\":[\(scopes)]",
    ]
    if let name = profile?.name { fields.append("\"name\":\"\(escape(name))\"") }
    if profile?.hasImage == true,
       let url = profile?.imageURL(withDimension: 256)?.absoluteString {
        fields.append("\"pictureUrl\":\"\(escape(url))\"")
    }
    // Offline-access auth code (present when a serverClientID is configured).
    // The server exchanges it for a refresh token so it can keep calling
    // Google APIs after the access token expires.
    if let code = serverAuthCode, !code.isEmpty {
        fields.append("\"serverAuthCode\":\"\(escape(code))\"")
    }
    return "{\(fields.joined(separator: ","))}"
}

private func failureJson(_ slug: String, cancelled: Bool = false) -> String {
    if cancelled {
        return "{\"success\":false,\"cancelled\":true,\"error\":\"\(slug)\"}"
    }
    return "{\"success\":false,\"error\":\"\(slug)\"}"
}

private func resolvePresentingViewController() -> Any? {
    #if canImport(UIKit)
    if Thread.isMainThread {
        return UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .flatMap { $0.windows }
            .first(where: { $0.isKeyWindow })?
            .rootViewController
    }
    var result: UIViewController?
    DispatchQueue.main.sync {
        result = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .flatMap { $0.windows }
            .first(where: { $0.isKeyWindow })?
            .rootViewController
    }
    return result
    #elseif canImport(AppKit)
    if Thread.isMainThread {
        return NSApplication.shared.keyWindow ?? NSApplication.shared.mainWindow
    }
    var result: NSWindow?
    DispatchQueue.main.sync {
        result = NSApplication.shared.keyWindow ?? NSApplication.shared.mainWindow
    }
    return result
    #else
    return nil
    #endif
}

// Look up `GIDClientID` (and optionally `GIDServerClientID`) from
// the host app's Info.plist. Perry's compile pipeline writes both
// keys from `[google_auth]` in `perry.toml`.
private func loadConfiguration() -> GIDConfiguration? {
    let info = Bundle.main.infoDictionary ?? [:]
    guard let clientID = info["GIDClientID"] as? String, !clientID.isEmpty else {
        return nil
    }
    let serverClientID = info["GIDServerClientID"] as? String
    if let server = serverClientID, !server.isEmpty {
        return GIDConfiguration(clientID: clientID, serverClientID: server)
    }
    return GIDConfiguration(clientID: clientID)
}

private func defaultAdditionalScopes() -> [String] {
    let info = Bundle.main.infoDictionary ?? [:]
    if let arr = info["GIDDefaultScopes"] as? [String] {
        return arr.filter { $0 != "openid" && $0 != "email" && $0 != "profile" }
    }
    return []
}

@_cdecl("perry_google_auth_bridge_sign_in")
public func perry_google_auth_bridge_sign_in(
    _ ctx: UnsafeMutableRawPointer?,
    _ callback: @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>) -> Void
) {
    guard let config = loadConfiguration() else {
        emit(ctx, callback, failureJson("missing-client-id"))
        return
    }
    GIDSignIn.sharedInstance.configuration = config

    let scopes = defaultAdditionalScopes()

    let runFlow = {
        #if canImport(UIKit)
        guard let presenter = resolvePresentingViewController() as? UIViewController else {
            emit(ctx, callback, failureJson("no-presenting-view-controller"))
            return
        }
        GIDSignIn.sharedInstance.signIn(
            withPresenting: presenter,
            hint: nil,
            additionalScopes: scopes
        ) { result, error in
            handleSignInResult(result: result, error: error, ctx: ctx, callback: callback)
        }
        #elseif canImport(AppKit)
        guard let window = resolvePresentingViewController() as? NSWindow else {
            emit(ctx, callback, failureJson("no-presenting-window"))
            return
        }
        GIDSignIn.sharedInstance.signIn(
            withPresenting: window,
            hint: nil,
            additionalScopes: scopes
        ) { result, error in
            handleSignInResult(result: result, error: error, ctx: ctx, callback: callback)
        }
        #endif
    }

    if Thread.isMainThread {
        runFlow()
    } else {
        DispatchQueue.main.async(execute: runFlow)
    }
}

private func handleSignInResult(
    result: GIDSignInResult?,
    error: Error?,
    ctx: UnsafeMutableRawPointer?,
    callback: @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>) -> Void
) {
    if let error = error as NSError? {
        let cancelled = error.domain == kGIDSignInErrorDomain
            && error.code == GIDSignInError.canceled.rawValue
        let slug = cancelled ? "cancelled" : "sign-in-failed"
        emit(ctx, callback, failureJson(slug, cancelled: cancelled))
        return
    }
    guard let user = result?.user else {
        emit(ctx, callback, failureJson("no-user-returned"))
        return
    }
    emit(ctx, callback, serializeUser(user, serverAuthCode: result?.serverAuthCode))
}

@_cdecl("perry_google_auth_bridge_silent_sign_in")
public func perry_google_auth_bridge_silent_sign_in(
    _ ctx: UnsafeMutableRawPointer?,
    _ callback: @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>) -> Void
) {
    guard let config = loadConfiguration() else {
        emit(ctx, callback, failureJson("missing-client-id"))
        return
    }
    GIDSignIn.sharedInstance.configuration = config

    let restore = {
        GIDSignIn.sharedInstance.restorePreviousSignIn { user, error in
            if error != nil {
                emit(ctx, callback, failureJson("no-cached-session"))
                return
            }
            guard let user = user else {
                emit(ctx, callback, failureJson("no-cached-session"))
                return
            }
            emit(ctx, callback, serializeUser(user))
        }
    }

    if Thread.isMainThread {
        restore()
    } else {
        DispatchQueue.main.async(execute: restore)
    }
}

@_cdecl("perry_google_auth_bridge_sign_out")
public func perry_google_auth_bridge_sign_out(
    _ ctx: UnsafeMutableRawPointer?,
    _ callback: @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>) -> Void
) {
    let signOut = {
        GIDSignIn.sharedInstance.signOut()
        // Match the cross-platform shape: a successful sign-out
        // produces `success: true` with no user fields. Callers
        // that need to assert "actually logged out" rely on the
        // bare `success` flag.
        emit(ctx, callback, "{\"success\":true,\"idToken\":\"\",\"accessToken\":\"\",\"userId\":\"\",\"email\":\"\",\"emailVerified\":true,\"grantedScopes\":[]}")
    }
    if Thread.isMainThread {
        signOut()
    } else {
        DispatchQueue.main.async(execute: signOut)
    }
}

#else // GoogleSignIn SDK not available at build time.

@_cdecl("perry_google_auth_bridge_sign_in")
public func perry_google_auth_bridge_sign_in(
    _ ctx: UnsafeMutableRawPointer?,
    _ callback: @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>) -> Void
) {
    let json = "{\"success\":false,\"error\":\"framework-not-linked\"}"
    json.withCString { ptr in callback(ctx, ptr) }
}

@_cdecl("perry_google_auth_bridge_silent_sign_in")
public func perry_google_auth_bridge_silent_sign_in(
    _ ctx: UnsafeMutableRawPointer?,
    _ callback: @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>) -> Void
) {
    let json = "{\"success\":false,\"error\":\"framework-not-linked\"}"
    json.withCString { ptr in callback(ctx, ptr) }
}

@_cdecl("perry_google_auth_bridge_sign_out")
public func perry_google_auth_bridge_sign_out(
    _ ctx: UnsafeMutableRawPointer?,
    _ callback: @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>) -> Void
) {
    let json = "{\"success\":false,\"error\":\"framework-not-linked\"}"
    json.withCString { ptr in callback(ctx, ptr) }
}

#endif

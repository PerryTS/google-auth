// Google Sign In bindings for Perry — FFI surface.
//
// Ambient declarations matching the symbols listed in
// `package.json :: perry.nativeLibrary.functions`. The perry
// compiler resolves imports of these names directly against the
// linked `libperry_google_auth.a` (Swift bridge on Apple, JNI +
// Kotlin bridge on Android, stub elsewhere); there is no JS
// implementation in this file.
//
// Configuration flows from `perry.toml`:
//
//     [google_auth]
//     ios_client_id     = "..."
//     android_client_id = "..."
//     server_client_id  = "..."   # for backend ID-token verification
//     default_scopes    = ["openid", "email", "profile"]
//
// Closes PerryTS/perry#1138 (follow-up to #674).

// ── Native FFI ──────────────────────────────────────────────────────

/**
 * Interactive Google Sign In. Presents the system sign-in sheet
 * on iOS/macOS, dispatches `CredentialManager.getCredential` with
 * `GetGoogleIdOption` on Android. Resolves to a JSON-stringified
 * {@link GoogleSignInResult}. The promise never rejects:
 * cancellation, missing config, and SDK errors all come back via
 * the `{ success: false, ... }` shape.
 */
export declare function js_google_auth_sign_in(): Promise<string>;

/**
 * Restore a previous sign-in without user interaction. Resolves
 * to the same shape as {@link js_google_auth_sign_in}; reports
 * `success: false, error: "no-cached-session"` when no cached
 * session exists.
 */
export declare function js_google_auth_silent_sign_in(): Promise<string>;

/**
 * Clear cached credentials. Resolves to a {@link GoogleSignInResult}
 * with `success: true` and empty token fields on platforms where
 * the SDK reports a clean sign-out.
 */
export declare function js_google_auth_sign_out(): Promise<string>;

// ── Payload types ───────────────────────────────────────────────────

/**
 * The JSON each `js_google_auth_*` promise resolves to.
 * Discriminated by the `success` field.
 */
export type GoogleSignInResult =
  | {
      success: true;
      /** ID token (JWT) — verify against `server_client_id` server-side. */
      idToken: string;
      /** OAuth access token; only present on flows where the user granted scope(s) that require it. */
      accessToken?: string;
      /** One-time server auth code (offline access); present when a serverClientID is configured. Exchange server-side for a refresh token. */
      serverAuthCode?: string;
      /** Stable Google user id (`sub`). */
      userId: string;
      email: string;
      emailVerified: boolean;
      name?: string;
      pictureUrl?: string;
      /** Scopes the user actually granted (intersection of requested + approved). */
      grantedScopes: string[];
    }
  | {
      success: false;
      /** True when the user dismissed the system sign-in sheet. */
      cancelled?: boolean;
      /**
       * Stable error slug. Recognized values:
       *   - "cancelled"                  — user dismissed the sheet (also sets `cancelled: true`).
       *   - "missing-client-id"          — `[google_auth] ios_client_id` / `android_client_id` not set.
       *   - "no-cached-session"          — silent sign-in found no stored credentials.
       *   - "framework-not-linked"       — Apple build done without the GoogleSignIn SDK on path.
       *   - "unsupported-platform"       — Linux/Windows/tvOS/watchOS/visionOS stub.
       *   - "no-presenting-view-controller" / "no-presenting-window"
       *                                  — iOS/macOS bridge couldn't find a key window.
       *   - "no-user-returned"           — SDK returned without error but no GIDGoogleUser.
       *   - "sign-in-failed"             — generic SDK failure (network, server config, etc.).
       *   - "android-credential-failed"  — CredentialManager raised a non-user-cancel error.
       */
      error?: string;
    };

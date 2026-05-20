// Google Sign In bridge for `@perryts/google-auth` (#1138, follow-up
// to #674) on Android.
//
// Uses `androidx.credentials.CredentialManager` with
// `GetGoogleIdOption` — the post-2024 path Google recommends in
// place of the deprecated `GoogleSignInClient`. Token exchange,
// scope grants, and account picker UI all flow through the system
// CredentialManager bottom sheet; nothing here drives an
// `ActivityResultLauncher` or per-result `onActivityResult` plumbing.
//
// The Kotlin side never throws back to Rust — every outcome (success,
// user cancel, no cached credential, network error) is funneled into
// `nativeResolveResult(promiseId, jsonResult)` and the Rust shim
// reads the JSON to fulfill the awaiting `Promise<string>`.
//
// Configuration: the Web (server) client ID is read from
// `R.string.google_auth_server_client_id`. Perry's compile pipeline
// writes that resource from `[google_auth]` in `perry.toml`. If the
// string is missing or empty, `nativeResolveResult` is invoked with
// `{"success":false,"error":"missing-client-id"}`.

package com.perryts.googleauth

import android.content.Context
import androidx.credentials.CredentialManager
import androidx.credentials.CustomCredential
import androidx.credentials.GetCredentialRequest
import androidx.credentials.exceptions.GetCredentialCancellationException
import androidx.credentials.exceptions.GetCredentialException
import androidx.credentials.exceptions.NoCredentialException
import com.google.android.libraries.identity.googleid.GetGoogleIdOption
import com.google.android.libraries.identity.googleid.GoogleIdTokenCredential
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

object PerryGoogleAuth {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    @Volatile private var appContext: Context? = null
    @Volatile private var serverClientId: String? = null

    /**
     * Called once from the host Activity (perry-ui-android's
     * PerryBridge.init) so we can resolve `applicationContext` +
     * read the configured client ID without holding an Activity
     * reference. Safe to call multiple times — last value wins.
     */
    @JvmStatic
    fun install(context: Context) {
        appContext = context.applicationContext
        val resId = context.resources.getIdentifier(
            "google_auth_server_client_id", "string", context.packageName
        )
        serverClientId = if (resId != 0) {
            context.getString(resId).takeIf { it.isNotBlank() }
        } else {
            null
        }
    }

    @JvmStatic
    fun signIn(promiseId: Long) {
        launchFlow(promiseId, filterByAuthorizedAccounts = false)
    }

    @JvmStatic
    fun silentSignIn(promiseId: Long) {
        // `filterByAuthorizedAccounts = true` restricts the picker to
        // accounts that have already authorized this clientID — the
        // closest Credential Manager analog to GIDSignIn's
        // `restorePreviousSignIn`. No UI is shown when an authorized
        // account is already selected; otherwise NoCredentialException
        // surfaces as `no-cached-session`.
        launchFlow(promiseId, filterByAuthorizedAccounts = true)
    }

    @JvmStatic
    fun signOut(promiseId: Long) {
        val ctx = appContext
        if (ctx == null) {
            nativeResolveResult(promiseId,
                "{\"success\":false,\"error\":\"not-installed\"}")
            return
        }
        scope.launch {
            try {
                CredentialManager.create(ctx)
                    .clearCredentialState(
                        androidx.credentials.ClearCredentialStateRequest()
                    )
                nativeResolveResult(promiseId,
                    "{\"success\":true,\"idToken\":\"\",\"accessToken\":\"\"," +
                        "\"userId\":\"\",\"email\":\"\",\"emailVerified\":true," +
                        "\"grantedScopes\":[]}")
            } catch (e: Throwable) {
                nativeResolveResult(promiseId,
                    "{\"success\":false,\"error\":\"sign-out-failed\"}")
            }
        }
    }

    private fun launchFlow(promiseId: Long, filterByAuthorizedAccounts: Boolean) {
        val ctx = appContext
        if (ctx == null) {
            nativeResolveResult(promiseId,
                "{\"success\":false,\"error\":\"not-installed\"}")
            return
        }
        val clientId = serverClientId
        if (clientId.isNullOrBlank()) {
            nativeResolveResult(promiseId,
                "{\"success\":false,\"error\":\"missing-client-id\"}")
            return
        }

        val option = GetGoogleIdOption.Builder()
            .setFilterByAuthorizedAccounts(filterByAuthorizedAccounts)
            .setServerClientId(clientId)
            .setAutoSelectEnabled(filterByAuthorizedAccounts)
            .build()

        val request = GetCredentialRequest.Builder()
            .addCredentialOption(option)
            .build()

        scope.launch {
            try {
                val response = CredentialManager.create(ctx)
                    .getCredential(context = ctx, request = request)
                val cred = response.credential
                if (cred is CustomCredential &&
                    cred.type == GoogleIdTokenCredential.TYPE_GOOGLE_ID_TOKEN_CREDENTIAL) {
                    val google = GoogleIdTokenCredential.createFrom(cred.data)
                    nativeResolveResult(promiseId, serializeSuccess(google))
                } else {
                    nativeResolveResult(promiseId,
                        "{\"success\":false,\"error\":\"unexpected-credential-type\"}")
                }
            } catch (e: GetCredentialCancellationException) {
                nativeResolveResult(promiseId,
                    "{\"success\":false,\"cancelled\":true,\"error\":\"cancelled\"}")
            } catch (e: NoCredentialException) {
                nativeResolveResult(promiseId,
                    "{\"success\":false,\"error\":\"no-cached-session\"}")
            } catch (e: GetCredentialException) {
                nativeResolveResult(promiseId,
                    "{\"success\":false,\"error\":\"android-credential-failed\"}")
            } catch (e: Throwable) {
                nativeResolveResult(promiseId,
                    "{\"success\":false,\"error\":\"android-credential-failed\"}")
            }
        }
    }

    private fun serializeSuccess(c: GoogleIdTokenCredential): String {
        // Hand-rolled JSON to avoid pulling Gson/Moshi/etc. into the
        // user's APK just for one struct. Field set matches the
        // GoogleSignInResult discriminated union in src/index.ts.
        val sb = StringBuilder(512)
        sb.append("{\"success\":true")
        sb.append(",\"idToken\":\"").appendEscaped(c.idToken).append('"')
        sb.append(",\"accessToken\":\"\"")
        sb.append(",\"userId\":\"").appendEscaped(c.id).append('"')
        // CredentialManager's GoogleIdTokenCredential surfaces the
        // user-visible identifier in `id`, which is the email.
        sb.append(",\"email\":\"").appendEscaped(c.id).append('"')
        sb.append(",\"emailVerified\":true")
        c.displayName?.let {
            sb.append(",\"name\":\"").appendEscaped(it).append('"')
        }
        c.profilePictureUri?.let {
            sb.append(",\"pictureUrl\":\"").appendEscaped(it.toString()).append('"')
        }
        // Credential Manager doesn't expose grantedScopes; the
        // server-side ID-token verification reveals scopes if needed.
        sb.append(",\"grantedScopes\":[]")
        sb.append('}')
        return sb.toString()
    }

    private fun StringBuilder.appendEscaped(s: String): StringBuilder {
        for (ch in s) {
            when (ch) {
                '"' -> append("\\\"")
                '\\' -> append("\\\\")
                '\n' -> append("\\n")
                '\r' -> append("\\r")
                '\t' -> append("\\t")
                else -> if (ch.code < 0x20) {
                    append("\\u").append(String.format("%04x", ch.code))
                } else {
                    append(ch)
                }
            }
        }
        return this
    }

    /** Defined in the Rust shim (`crate-android/src/lib.rs`). */
    @JvmStatic
    external fun nativeResolveResult(promiseId: Long, jsonResult: String)
}

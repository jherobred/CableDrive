package com.jhems.cabledrive.data

import android.util.Base64
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.BufferedReader
import java.io.InputStreamReader
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.ServerSocket
import java.net.SocketTimeoutException
import java.net.URL
import java.net.URLDecoder
import java.net.URLEncoder
import java.security.MessageDigest
import java.security.SecureRandom

class GoogleAuthManager(private val vault: TokenVault) {
    private val refreshMutex = Mutex()

    fun getAuthStatus(): AuthStatus {
        val config = vault.loadClientConfig()
        val tokens = vault.loadTokens()
        val hint = config?.clientId?.let { id ->
            if (id.length > 18) "${id.take(12)}...${id.takeLast(6)}" else id
        }
        return AuthStatus(
            configured = config != null,
            signedIn = config != null && tokens != null && tokens.refreshToken.isNotBlank(),
            email = tokens?.accountEmail,
            name = tokens?.accountName,
            clientIdHint = hint
        )
    }

    fun importClientSecretJson(rawJson: String): AuthStatus {
        val parsed = parseClientSecretJson(rawJson)
        vault.saveClientConfig(parsed)
        return getAuthStatus()
    }

    fun saveManualClient(clientId: String, clientSecret: String): AuthStatus {
        val id = clientId.trim()
        val secret = clientSecret.trim()
        require(id.isNotEmpty() && secret.isNotEmpty()) {
            "Both Client ID and Client Secret are required."
        }
        vault.saveClientConfig(OAuthClientConfig(id, secret))
        return getAuthStatus()
    }

    fun signOut(): AuthStatus {
        vault.clearTokens()
        return getAuthStatus()
    }

    fun resetConfig(): AuthStatus {
        vault.clearTokens()
        vault.clearClientConfig()
        return getAuthStatus()
    }

    suspend fun runLoopbackSignIn(openBrowser: (String) -> Unit): AuthStatus =
        withContext(Dispatchers.IO) {
            val config = vault.loadClientConfig()
                ?: throw IllegalStateException("Import client_secret.json or enter Client ID and Secret first.")

            val verifier = generatePkceVerifier()
            val challenge = generatePkceChallenge(verifier)
            val stateToken = generateRandomUrlSafe(24)

            ServerSocket(0, 4, InetAddress.getByName("127.0.0.1")).use { server ->
                server.soTimeout = 180_000
                val port = server.localPort
                val redirectUri = "http://127.0.0.1:$port/callback"
                val authUrl = buildAuthorizeUrl(config.clientId, redirectUri, challenge, stateToken)

                withContext(Dispatchers.Main) {
                    openBrowser(authUrl)
                }

                val code = awaitCallbackCode(server, stateToken)
                val tokenResponse = exchangeAuthorizationCode(config, code, redirectUri, verifier)
                val (email, name) = fetchUserInfo(tokenResponse.accessToken)
                val stored = tokenResponse.copy(accountEmail = email, accountName = name)
                vault.saveTokens(stored)
            }
            getAuthStatus()
        }

    suspend fun ensureValidAccessToken(forceRefresh: Boolean = false): String =
        refreshMutex.withLock {
            withContext(Dispatchers.IO) {
                val config = vault.loadClientConfig()
                    ?: throw IllegalStateException("Google OAuth client is not configured.")
                val current = vault.loadTokens()
                    ?: throw IllegalStateException("Sign in to Google Drive first.")

                val now = System.currentTimeMillis() / 1000L
                if (!forceRefresh && current.accessToken.isNotBlank() && current.expiresAtEpoch > now + 90L) {
                    return@withContext current.accessToken
                }
                if (current.refreshToken.isBlank()) {
                    throw IllegalStateException("Google Drive authentication expired. Sign in again.")
                }

                val refreshed = refreshTokenHttp(config, current)
                vault.saveTokens(refreshed)
                refreshed.accessToken
            }
        }

    private fun awaitCallbackCode(server: ServerSocket, expectedState: String): String {
        val deadline = System.currentTimeMillis() + 180_000L
        while (System.currentTimeMillis() < deadline) {
            val remaining = (deadline - System.currentTimeMillis()).toInt().coerceAtLeast(1000)
            server.soTimeout = remaining
            val socket = try {
                server.accept()
            } catch (_: SocketTimeoutException) {
                throw IllegalStateException("Google sign-in timed out after 3 minutes. Try again.")
            }

            socket.use { client ->
                client.soTimeout = 5_000
                val reader = BufferedReader(InputStreamReader(client.getInputStream(), Charsets.UTF_8))
                val requestLine = reader.readLine() ?: continue
                val parts = requestLine.split(' ')
                if (parts.size < 2) continue
                val target = parts[1]
                if (!target.startsWith("/callback")) {
                    writeHttpHtml(client, 404, "Not found")
                    continue
                }

                val query = target.substringAfter('?', "")
                val params = parseQueryParams(query)
                val error = params["error"]
                if (!error.isNullOrBlank()) {
                    writeHttpHtml(
                        client,
                        200,
                        "Sign-in cancelled ($error). You can return to CableDrive."
                    )
                    throw IllegalStateException("Google sign-in was cancelled or denied: $error")
                }

                val state = params["state"]
                val code = params["code"]
                if (state != expectedState || code.isNullOrBlank()) {
                    writeHttpHtml(client, 400, "Invalid OAuth callback state.")
                    throw IllegalStateException("OAuth state verification failed.")
                }

                writeHttpHtml(
                    client,
                    200,
                    "Signed in to Google Drive. You can close this browser tab and return to CableDrive."
                )
                return code
            }
        }
        throw IllegalStateException("Google sign-in timed out.")
    }

    private fun writeHttpHtml(client: java.net.Socket, status: Int, message: String) {
        val html = """
            <!doctype html><html><body style="background:#0D0F12;color:#F3F5F8;font-family:sans-serif;padding:32px;">
            <h2>CableDrive</h2><p>$message</p></body></html>
        """.trimIndent()
        val bodyBytes = html.toByteArray(Charsets.UTF_8)
        val header = "HTTP/1.1 $status OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: ${bodyBytes.size}\r\nConnection: close\r\n\r\n"
        runCatching {
            client.getOutputStream().write(header.toByteArray(Charsets.US_ASCII))
            client.getOutputStream().write(bodyBytes)
            client.getOutputStream().flush()
        }
    }

    private fun exchangeAuthorizationCode(
        config: OAuthClientConfig,
        code: String,
        redirectUri: String,
        verifier: String
    ): StoredTokens {
        val form = mapOf(
            "code" to code,
            "client_id" to config.clientId,
            "client_secret" to config.clientSecret,
            "redirect_uri" to redirectUri,
            "grant_type" to "authorization_code",
            "code_verifier" to verifier
        )
        val obj = postForm(TOKEN_ENDPOINT, form)
        val access = obj.optString("access_token", "")
        val refresh = obj.optString("refresh_token", "")
        val expiresIn = obj.optLong("expires_in", 3600L)
        if (access.isBlank()) {
            throw IllegalStateException("Google token endpoint did not return an access token.")
        }
        val now = System.currentTimeMillis() / 1000L
        return StoredTokens(
            accessToken = access,
            refreshToken = refresh,
            expiresAtEpoch = now + expiresIn,
            accountEmail = null,
            accountName = null
        )
    }

    private fun refreshTokenHttp(config: OAuthClientConfig, current: StoredTokens): StoredTokens {
        val form = mapOf(
            "client_id" to config.clientId,
            "client_secret" to config.clientSecret,
            "refresh_token" to current.refreshToken,
            "grant_type" to "refresh_token"
        )
        val obj = postForm(TOKEN_ENDPOINT, form)
        val access = obj.optString("access_token", "")
        val expiresIn = obj.optLong("expires_in", 3600L)
        val nextRefresh = obj.optString("refresh_token", "").ifBlank { current.refreshToken }
        if (access.isBlank()) {
            throw IllegalStateException("Google Drive authentication expired. Sign in again.")
        }
        val now = System.currentTimeMillis() / 1000L
        return current.copy(
            accessToken = access,
            refreshToken = nextRefresh,
            expiresAtEpoch = now + expiresIn
        )
    }

    private fun fetchUserInfo(accessToken: String): Pair<String?, String?> {
        return try {
            val conn = (URL(USERINFO_ENDPOINT).openConnection() as HttpURLConnection).apply {
                requestMethod = "GET"
                connectTimeout = 15_000
                readTimeout = 15_000
                setRequestProperty("Authorization", "Bearer $accessToken")
            }
            conn.useDisconnect {
                if (conn.responseCode in 200..299) {
                    val text = conn.inputStream.bufferedReader().use { it.readText() }
                    val obj = JSONObject(text)
                    Pair(
                        obj.optString("email", "").takeIf { it.isNotBlank() },
                        obj.optString("name", "").takeIf { it.isNotBlank() }
                    )
                } else {
                    Pair(null, null)
                }
            }
        } catch (_: Exception) {
            Pair(null, null)
        }
    }

    private fun postForm(endpoint: String, params: Map<String, String>): JSONObject {
        val encoded = params.entries.joinToString("&") { (k, v) ->
            "${URLEncoder.encode(k, "UTF-8")}=${URLEncoder.encode(v, "UTF-8")}"
        }
        val bodyBytes = encoded.toByteArray(Charsets.UTF_8)
        val conn = (URL(endpoint).openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 20_000
            readTimeout = 20_000
            setRequestProperty("Content-Type", "application/x-www-form-urlencoded")
            setFixedLengthStreamingMode(bodyBytes.size)
        }
        return conn.useDisconnect {
            conn.outputStream.use { it.write(bodyBytes) }
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val text = stream?.bufferedReader()?.use { it.readText() }.orEmpty()
            if (code !in 200..299) {
                throw IllegalStateException("Google OAuth error ($code): ${extractErrorText(text)}")
            }
            JSONObject(text)
        }
    }

    companion object {
        const val AUTH_ENDPOINT = "https://accounts.google.com/o/oauth2/v2/auth"
        const val TOKEN_ENDPOINT = "https://oauth2.googleapis.com/token"
        const val USERINFO_ENDPOINT = "https://www.googleapis.com/oauth2/v2/userinfo"
        const val DRIVE_SCOPE = "https://www.googleapis.com/auth/drive email profile"

        fun parseClientSecretJson(rawJson: String): OAuthClientConfig {
            val root = try {
                JSONObject(rawJson)
            } catch (e: Exception) {
                throw IllegalArgumentException("Invalid JSON file: ${e.message}")
            }
            if (root.has("web") && !root.has("installed")) {
                throw IllegalArgumentException(
                    "This JSON is for a Web application client. Create an OAuth client with type 'Desktop app' in Google Cloud Console."
                )
            }
            val installed = root.optJSONObject("installed")
                ?: throw IllegalArgumentException("Expected a Google Desktop OAuth JSON containing an 'installed' object.")
            val clientId = installed.optString("client_id", "").trim()
            val clientSecret = installed.optString("client_secret", "").trim()
            if (clientId.isEmpty() || clientSecret.isEmpty()) {
                throw IllegalArgumentException("client_secret JSON is missing client_id or client_secret.")
            }
            return OAuthClientConfig(clientId, clientSecret)
        }

        fun buildAuthorizeUrl(
            clientId: String,
            redirectUri: String,
            codeChallenge: String,
            state: String
        ): String {
            val query = listOf(
                "client_id" to clientId,
                "redirect_uri" to redirectUri,
                "response_type" to "code",
                "scope" to DRIVE_SCOPE,
                "access_type" to "offline",
                "prompt" to "consent",
                "code_challenge" to codeChallenge,
                "code_challenge_method" to "S256",
                "state" to state
            ).joinToString("&") { (k, v) ->
                "${URLEncoder.encode(k, "UTF-8")}=${URLEncoder.encode(v, "UTF-8")}"
            }
            return "$AUTH_ENDPOINT?$query"
        }

        fun generatePkceVerifier(): String = generateRandomUrlSafe(48)

        fun generatePkceChallenge(verifier: String): String {
            val digest = MessageDigest.getInstance("SHA-256").digest(verifier.toByteArray(Charsets.US_ASCII))
            return Base64.encodeToString(digest, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)
        }

        private fun generateRandomUrlSafe(byteCount: Int): String {
            val bytes = ByteArray(byteCount)
            SecureRandom().nextBytes(bytes)
            return Base64.encodeToString(bytes, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)
        }

        private fun parseQueryParams(query: String): Map<String, String> {
            val map = mutableMapOf<String, String>()
            if (query.isBlank()) return map
            for (part in query.split('&')) {
                val kv = part.split('=', limit = 2)
                if (kv.size == 2) {
                    map[URLDecoder.decode(kv[0], "UTF-8")] = URLDecoder.decode(kv[1], "UTF-8")
                }
            }
            return map
        }

        private fun extractErrorText(raw: String): String {
            return try {
                val obj = JSONObject(raw)
                obj.optString("error_description")
                    .ifBlank { obj.optString("error") }
                    .ifBlank { raw.take(200) }
            } catch (_: Exception) {
                raw.take(200)
            }
        }
    }
}

internal inline fun <T> HttpURLConnection.useDisconnect(block: () -> T): T {
    return try {
        block()
    } finally {
        disconnect()
    }
}

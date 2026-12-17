package com.jhems.cabledrive.data

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import org.json.JSONObject
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Encrypts OAuth client credentials and tokens at rest using Android Keystore AES-256-GCM.
 */
class TokenVault(context: Context) {
    private val vaultDir = File(context.filesDir, "vault").apply { mkdirs() }
    private val tokensFile = File(vaultDir, "tokens.enc")
    private val clientFile = File(vaultDir, "oauth_client.enc")

    private fun getOrCreateKey(): SecretKey {
        val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existing = ks.getKey(KEY_ALIAS, null) as? SecretKey
        if (existing != null) return existing

        val keyGenerator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        keyGenerator.init(spec)
        return keyGenerator.generateKey()
    }

    private fun writeEncrypted(file: File, plaintext: String) {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, getOrCreateKey())
        val iv = cipher.iv
        val ciphertext = cipher.doFinal(plaintext.toByteArray(Charsets.UTF_8))
        val payload = ByteArray(1 + iv.size + ciphertext.size)
        payload[0] = iv.size.toByte()
        System.arraycopy(iv, 0, payload, 1, iv.size)
        System.arraycopy(ciphertext, 0, payload, 1 + iv.size, ciphertext.size)
        val tmp = File(file.parentFile, "${file.name}.tmp")
        tmp.writeBytes(payload)
        if (!tmp.renameTo(file)) {
            file.writeBytes(payload)
            tmp.delete()
        }
    }

    private fun readEncrypted(file: File): String? {
        if (!file.exists()) return null
        return try {
            val payload = file.readBytes()
            if (payload.size < 2) return null
            val ivLen = payload[0].toInt() and 0xFF
            if (payload.size <= 1 + ivLen) return null
            val iv = payload.copyOfRange(1, 1 + ivLen)
            val ciphertext = payload.copyOfRange(1 + ivLen, payload.size)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, getOrCreateKey(), GCMParameterSpec(128, iv))
            String(cipher.doFinal(ciphertext), Charsets.UTF_8)
        } catch (_: Exception) {
            null
        }
    }

    @Synchronized
    fun saveClientConfig(config: OAuthClientConfig) {
        val json = JSONObject()
            .put("clientId", config.clientId)
            .put("clientSecret", config.clientSecret)
        writeEncrypted(clientFile, json.toString())
    }

    @Synchronized
    fun loadClientConfig(): OAuthClientConfig? {
        val raw = readEncrypted(clientFile) ?: return null
        return try {
            val obj = JSONObject(raw)
            val id = obj.optString("clientId", "").trim()
            val secret = obj.optString("clientSecret", "").trim()
            if (id.isEmpty() || secret.isEmpty()) null else OAuthClientConfig(id, secret)
        } catch (_: Exception) {
            null
        }
    }

    @Synchronized
    fun clearClientConfig() {
        clientFile.delete()
    }

    @Synchronized
    fun saveTokens(tokens: StoredTokens) {
        val json = JSONObject()
            .put("accessToken", tokens.accessToken)
            .put("refreshToken", tokens.refreshToken)
            .put("expiresAtEpoch", tokens.expiresAtEpoch)
            .put("accountEmail", tokens.accountEmail ?: JSONObject.NULL)
            .put("accountName", tokens.accountName ?: JSONObject.NULL)
        writeEncrypted(tokensFile, json.toString())
    }

    @Synchronized
    fun loadTokens(): StoredTokens? {
        val raw = readEncrypted(tokensFile) ?: return null
        return try {
            val obj = JSONObject(raw)
            val access = obj.optString("accessToken", "")
            val refresh = obj.optString("refreshToken", "")
            if (access.isEmpty() && refresh.isEmpty()) return null
            StoredTokens(
                accessToken = access,
                refreshToken = refresh,
                expiresAtEpoch = obj.optLong("expiresAtEpoch", 0L),
                accountEmail = obj.optString("accountEmail", "").takeIf { it.isNotBlank() && it != "null" },
                accountName = obj.optString("accountName", "").takeIf { it.isNotBlank() && it != "null" }
            )
        } catch (_: Exception) {
            null
        }
    }

    @Synchronized
    fun clearTokens() {
        tokensFile.delete()
    }

    companion object {
        private const val ANDROID_KEYSTORE = "AndroidKeyStore"
        private const val KEY_ALIAS = "cabledrive_vault_aes256_v1"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
    }
}

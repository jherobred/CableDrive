package com.jhems.cabledrive.data

import android.content.Context
import android.content.Intent
import androidx.core.content.FileProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

object UpdateChecker {
    private const val LATEST_RELEASE_API = "https://api.github.com/repos/jherobred/CableDrive/releases/latest"

    suspend fun checkLatestRelease(currentVersion: String): UpdateInfo = withContext(Dispatchers.IO) {
        val conn = (URL(LATEST_RELEASE_API).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 15_000
            readTimeout = 20_000
            setRequestProperty("Accept", "application/vnd.github+json")
            setRequestProperty("User-Agent", "CableDrive-Android/$currentVersion")
        }
        conn.useDisconnect {
            val code = conn.responseCode
            if (code !in 200..299) {
                throw IllegalStateException("GitHub release check failed (HTTP $code).")
            }
            val text = conn.inputStream.bufferedReader().use { it.readText() }
            parseReleaseJson(text, currentVersion)
        }
    }

    fun parseReleaseJson(rawJson: String, currentVersion: String): UpdateInfo {
        val obj = JSONObject(rawJson)
        val tagName = obj.optString("tag_name", "").trim()
        val latest = tagName.removePrefix("v").removePrefix("V")
        val releaseUrl = obj.optString("html_url", "https://github.com/jherobred/CableDrive/releases")
        val releaseNotes = obj.optString("body", "").takeIf { it.isNotBlank() }

        var apkUrl: String? = null
        var apkName: String? = null
        var checksumUrl: String? = null

        val assets = obj.optJSONArray("assets") ?: JSONArray()
        for (i in 0 until assets.length()) {
            val asset = assets.optJSONObject(i) ?: continue
            val name = asset.optString("name", "")
            val url = asset.optString("browser_download_url", "")
            if (name.endsWith(".apk", ignoreCase = true) && apkUrl == null) {
                apkName = name
                apkUrl = url
            } else if (name.equals("SHA256SUMS.txt", ignoreCase = true)) {
                checksumUrl = url
            }
        }

        val isNewer = isNewerSemVer(currentVersion, latest)
        return UpdateInfo(
            currentVersion = currentVersion,
            latestVersion = latest.ifBlank { currentVersion },
            updateAvailable = isNewer && !apkUrl.isNullOrBlank(),
            releaseUrl = releaseUrl,
            apkUrl = apkUrl,
            apkName = apkName,
            checksumUrl = checksumUrl,
            releaseNotes = releaseNotes
        )
    }

    fun isNewerSemVer(current: String, latest: String): Boolean {
        val c = parseSemVer(current) ?: return false
        val l = parseSemVer(latest) ?: return false
        for (i in 0..2) {
            if (l[i] != c[i]) return l[i] > c[i]
        }
        return false
    }

    private fun parseSemVer(raw: String): IntArray? {
        val clean = raw.trim().removePrefix("v").removePrefix("V").substringBefore('-')
        val parts = clean.split('.')
        if (parts.size < 3) return null
        val major = parts[0].toIntOrNull() ?: return null
        val minor = parts[1].toIntOrNull() ?: return null
        val patch = parts[2].toIntOrNull() ?: return null
        return intArrayOf(major, minor, patch)
    }

    suspend fun downloadAndVerifyApk(
        context: Context,
        info: UpdateInfo,
        onProgress: (UpdateProgress) -> Unit
    ): File = withContext(Dispatchers.IO) {
        val apkUrl = info.apkUrl ?: throw IllegalStateException("Release does not include an APK asset.")
        val apkName = info.apkName ?: "CableDrive-${info.latestVersion}.apk"
        val updatesDir = File(context.cacheDir, "updates").apply { mkdirs() }
        val targetFile = File(updatesDir, apkName)
        val tmpFile = File(updatesDir, "$apkName.tmp")

        val expectedSha = info.checksumUrl?.let { fetchExpectedSha256(it, apkName) }

        val conn = (URL(apkUrl).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 20_000
            readTimeout = 60_000
            instanceFollowRedirects = true
            setRequestProperty("User-Agent", "CableDrive-Android/${info.currentVersion}")
        }
        conn.useDisconnect {
            if (conn.responseCode !in 200..299) {
                throw IllegalStateException("APK download failed (HTTP ${conn.responseCode}).")
            }
            val total = conn.contentLengthLong.takeIf { it > 0L }
            val digest = MessageDigest.getInstance("SHA-256")
            var downloaded = 0L
            conn.inputStream.use { input ->
                tmpFile.outputStream().use { out ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val n = input.read(buf)
                        if (n < 0) break
                        out.write(buf, 0, n)
                        digest.update(buf, 0, n)
                        downloaded += n
                        onProgress(UpdateProgress(downloaded, total, "downloading"))
                    }
                }
            }

            onProgress(UpdateProgress(downloaded, total, "verifying"))
            val actualSha = digest.digest().joinToString("") { "%02x".format(it) }
            if (expectedSha != null && !actualSha.equals(expectedSha, ignoreCase = true)) {
                tmpFile.delete()
                throw IllegalStateException("APK SHA-256 verification failed.")
            }

            if (targetFile.exists()) targetFile.delete()
            if (!tmpFile.renameTo(targetFile)) {
                tmpFile.copyTo(targetFile, overwrite = true)
                tmpFile.delete()
            }
            targetFile
        }
    }

    fun launchApkInstaller(context: Context, apkFile: File) {
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", apkFile)
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        context.startActivity(intent)
    }

    private fun fetchExpectedSha256(checksumUrl: String, assetName: String): String? {
        return runCatching {
            val conn = (URL(checksumUrl).openConnection() as HttpURLConnection).apply {
                requestMethod = "GET"
                connectTimeout = 15_000
                readTimeout = 15_000
                instanceFollowRedirects = true
            }
            conn.useDisconnect {
                if (conn.responseCode !in 200..299) return@useDisconnect null
                val text = conn.inputStream.bufferedReader().use { it.readText() }
                for (line in text.lineSequence()) {
                    val parts = line.trim().split(Regex("\\s+"), limit = 2)
                    if (parts.size == 2 && parts[1].trim().removePrefix("*") == assetName) {
                        return@useDisconnect parts[0].trim()
                    }
                }
                null
            }
        }.getOrNull()
    }
}

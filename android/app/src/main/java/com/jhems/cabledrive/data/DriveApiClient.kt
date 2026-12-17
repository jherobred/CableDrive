package com.jhems.cabledrive.data

import android.content.ContentResolver
import android.net.Uri
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.text.SimpleDateFormat
import java.util.Locale
import java.util.TimeZone

enum class UploadControl {
    RUN,
    PAUSE,
    CANCEL
}

sealed class UploadException(message: String) : Exception(message) {
    class Paused : UploadException("Paused")
    class Cancelled : UploadException("Cancelled")
    class Failed(message: String) : UploadException(message)
}

class DriveApiClient(
    private val auth: GoogleAuthManager,
    private val baseUrl: String = GOOGLE_API_BASE
) {
    private suspend fun <T> withDriveToken(block: (String) -> T): T = withContext(Dispatchers.IO) {
        val token = auth.ensureValidAccessToken(forceRefresh = false)
        try {
            block(token)
        } catch (e: AuthExpiredException) {
            val refreshed = auth.ensureValidAccessToken(forceRefresh = true)
            block(refreshed)
        }
    }

    suspend fun resolveFolder(rawUrl: String): ResolvedFolder {
        val folderId = DriveUrlParser.extractFolderId(rawUrl)
        return withDriveToken { token ->
            val fields = URLEncoder.encode(
                "id,name,mimeType,webViewLink,driveId,capabilities(canAddChildren),trashed",
                "UTF-8"
            )
            val endpoint = "$baseUrl/drive/v3/files/$folderId?supportsAllDrives=true&fields=$fields"
            val obj = getJson(endpoint, token)
            if (obj.optBoolean("trashed", false)) {
                throw IllegalStateException("That Google Drive folder is in the Trash.")
            }
            val mimeType = obj.optString("mimeType", "")
            if (mimeType != FOLDER_MIME) {
                throw IllegalStateException("That link points to a file, not a Google Drive folder.")
            }
            val caps = obj.optJSONObject("capabilities")
            val canAdd = caps?.optBoolean("canAddChildren", true) ?: true
            if (!canAdd) {
                throw IllegalStateException("Your Google account does not have permission to upload into this folder.")
            }
            ResolvedFolder(
                folderId = obj.optString("id", folderId),
                name = obj.optString("name", "Untitled Folder"),
                webViewLink = obj.optString("webViewLink", "").takeIf { it.isNotBlank() },
                isSharedDrive = obj.optString("driveId", "").isNotBlank(),
                canAddChildren = true
            )
        }
    }

    suspend fun findDuplicateInFolder(
        folderId: String,
        filename: String,
        sizeBytes: Long
    ): String? = withDriveToken { token ->
        val escapedName = escapeDriveQueryLiteral(filename)
        val q = "'$folderId' in parents and name = '$escapedName' and trashed = false"
        val endpoint = "$baseUrl/drive/v3/files?supportsAllDrives=true&includeItemsFromAllDrives=true" +
            "&q=${URLEncoder.encode(q, "UTF-8")}" +
            "&fields=${URLEncoder.encode("files(id,name,size)", "UTF-8")}&pageSize=10"
        val obj = getJson(endpoint, token)
        val files = obj.optJSONArray("files") ?: return@withDriveToken null
        for (i in 0 until files.length()) {
            val f = files.optJSONObject(i) ?: continue
            val fSize = f.optString("size", "").toLongOrNull() ?: continue
            if (fSize == sizeBytes) {
                val id = f.optString("id", "")
                if (id.isNotBlank()) return@withDriveToken id
            }
        }
        null
    }

    suspend fun verifyUploadedFile(fileId: String, expectedSize: Long): Boolean =
        withDriveToken { token ->
            val endpoint = "$baseUrl/drive/v3/files/$fileId?supportsAllDrives=true&fields=id,size,trashed"
            val obj = getJson(endpoint, token)
            if (obj.optBoolean("trashed", false)) return@withDriveToken false
            val actualSize = obj.optString("size", "").toLongOrNull() ?: return@withDriveToken false
            obj.optString("id", "") == fileId && actualSize == expectedSize
        }

    suspend fun listFolderMedia(folderId: String, pageToken: String?): DriveMediaPage =
        withDriveToken { token ->
            val q = "'$folderId' in parents and trashed = false and (mimeType contains 'image/' or mimeType contains 'video/')"
            val fields = "nextPageToken,files(id,name,mimeType,size,modifiedTime,thumbnailLink,webViewLink,imageMediaMetadata(width,height),videoMediaMetadata(width,height,durationMillis))"
            val urlBuilder = StringBuilder("$baseUrl/drive/v3/files")
                .append("?supportsAllDrives=true&includeItemsFromAllDrives=true")
                .append("&orderBy=").append(URLEncoder.encode("modifiedTime desc,name", "UTF-8"))
                .append("&pageSize=100")
                .append("&q=").append(URLEncoder.encode(q, "UTF-8"))
                .append("&fields=").append(URLEncoder.encode(fields, "UTF-8"))
            if (!pageToken.isNullOrBlank()) {
                urlBuilder.append("&pageToken=").append(URLEncoder.encode(pageToken, "UTF-8"))
            }
            val obj = getJson(urlBuilder.toString(), token)
            val files = obj.optJSONArray("files") ?: JSONArray()
            val out = ArrayList<DriveMediaItem>(files.length())
            for (i in 0 until files.length()) {
                val f = files.optJSONObject(i) ?: continue
                val id = f.optString("id", "")
                if (id.isBlank()) continue
                val mime = f.optString("mimeType", "application/octet-stream")
                val isVideo = mime.startsWith("video/", ignoreCase = true)
                val imgMeta = f.optJSONObject("imageMediaMetadata")
                val vidMeta = f.optJSONObject("videoMediaMetadata")
                val width = (if (isVideo) vidMeta else imgMeta)?.optInt("width", 0)?.takeIf { it > 0 }
                val height = (if (isVideo) vidMeta else imgMeta)?.optInt("height", 0)?.takeIf { it > 0 }
                val durationMs = vidMeta?.optString("durationMillis", "")?.toLongOrNull()?.takeIf { it >= 0L }
                val rawThumb = f.optString("thumbnailLink", "").takeIf { it.isNotBlank() }
                out.add(
                    DriveMediaItem(
                        id = id,
                        folderId = folderId,
                        filename = f.optString("name", id),
                        mediaType = if (isVideo) MediaType.VIDEO else MediaType.PHOTO,
                        mimeType = mime,
                        sizeBytes = f.optString("size", "0").toLongOrNull() ?: 0L,
                        modifiedEpoch = parseRfc3339Epoch(f.optString("modifiedTime", "")),
                        durationMs = durationMs,
                        width = width,
                        height = height,
                        thumbnailLink = rawThumb?.let(::upgradeDriveThumbnailLink),
                        webViewLink = f.optString("webViewLink", "").takeIf { it.isNotBlank() }
                    )
                )
            }
            DriveMediaPage(
                items = out,
                nextPageToken = obj.optString("nextPageToken", "").takeIf { it.isNotBlank() }
            )
        }

    suspend fun downloadBytesWithAuth(url: String): ByteArray = withDriveToken { token ->
        val conn = (URL(url).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 20_000
            readTimeout = 30_000
            instanceFollowRedirects = true
            setRequestProperty("Authorization", "Bearer $token")
        }
        conn.useDisconnect {
            when (val code = conn.responseCode) {
                401 -> throw AuthExpiredException()
                in 200..299 -> conn.inputStream.use { it.readBytes() }
                else -> throw IllegalStateException("Download failed with HTTP $code")
            }
        }
    }

    suspend fun getAccessToken(): String = auth.ensureValidAccessToken(forceRefresh = false)

    fun driveMediaDownloadUrl(fileId: String): String =
        "$baseUrl/drive/v3/files/$fileId?alt=media&supportsAllDrives=true"

    suspend fun uploadContentUriResumable(
        contentResolver: ContentResolver,
        contentUri: Uri,
        folderId: String,
        filename: String,
        mimeType: String,
        totalBytes: Long,
        existingSessionUri: String?,
        mediaModifiedEpoch: Long? = null,
        controlCheck: () -> UploadControl,
        onSessionUri: (String) -> Unit,
        onProgress: (Long) -> Unit
    ): String = withContext(Dispatchers.IO) {
        var token = auth.ensureValidAccessToken(forceRefresh = false)
        var sessionUri = existingSessionUri
        var offset = 0L

        if (!sessionUri.isNullOrBlank()) {
            when (val probe = probeResumableOffset(sessionUri, totalBytes, token)) {
                is ProbeResult.Offset -> offset = probe.nextOffset
                is ProbeResult.Completed -> return@withContext probe.fileId
                is ProbeResult.Expired -> {
                    sessionUri = null
                    offset = 0L
                }
                is ProbeResult.AuthExpired -> {
                    token = auth.ensureValidAccessToken(forceRefresh = true)
                    when (val retryProbe = probeResumableOffset(sessionUri, totalBytes, token)) {
                        is ProbeResult.Offset -> offset = retryProbe.nextOffset
                        is ProbeResult.Completed -> return@withContext retryProbe.fileId
                        else -> {
                            sessionUri = null
                            offset = 0L
                        }
                    }
                }
            }
        }

        if (sessionUri.isNullOrBlank()) {
            sessionUri = initiateResumableSession(folderId, filename, mimeType, totalBytes, mediaModifiedEpoch, token)
                ?: run {
                    token = auth.ensureValidAccessToken(forceRefresh = true)
                    initiateResumableSession(folderId, filename, mimeType, totalBytes, mediaModifiedEpoch, token)
                        ?: throw UploadException.Failed("Failed to initialize Google Drive upload session.")
                }
            onSessionUri(sessionUri)
            offset = 0L
        }

        val activeSessionUri = sessionUri
        if (totalBytes == 0L) {
            return@withContext uploadSingleEmptyFile(activeSessionUri, mimeType, token)
        }

        val chunkSize = chooseChunkSize(totalBytes)
        val buffer = ByteArray(chunkSize)

        contentResolver.openInputStream(contentUri)?.use { input ->
            skipExact(input, offset)
            onProgress(offset)

            while (offset < totalBytes) {
                when (controlCheck()) {
                    UploadControl.PAUSE -> throw UploadException.Paused()
                    UploadControl.CANCEL -> throw UploadException.Cancelled()
                    UploadControl.RUN -> {}
                }

                val toRead = minOf(chunkSize.toLong(), totalBytes - offset).toInt()
                val readLen = readChunkExact(input, buffer, toRead)
                if (readLen <= 0) {
                    throw UploadException.Failed("Unexpected end of file while reading $filename.")
                }

                val endByte = offset + readLen - 1L
                var attempt = 0
                var chunkDone = false

                while (!chunkDone) {
                    when (controlCheck()) {
                        UploadControl.PAUSE -> throw UploadException.Paused()
                        UploadControl.CANCEL -> throw UploadException.Cancelled()
                        UploadControl.RUN -> {}
                    }

                    val resp = sendChunk(
                        sessionUri = activeSessionUri,
                        mimeType = mimeType,
                        token = token,
                        bytes = buffer,
                        len = readLen,
                        start = offset,
                        end = endByte,
                        totalBytes = totalBytes
                    )
                    when (resp) {
                        is ChunkResponse.Complete -> {
                            onProgress(totalBytes)
                            return@withContext resp.fileId
                        }
                        is ChunkResponse.ResumeIncomplete -> {
                            val next = resp.nextOffset ?: (offset + readLen)
                            offset = next
                            onProgress(offset)
                            chunkDone = true
                        }
                        is ChunkResponse.AuthExpired -> {
                            token = auth.ensureValidAccessToken(forceRefresh = true)
                            attempt++
                            if (attempt > 3) {
                                throw UploadException.Failed("Google Drive authentication expired.")
                            }
                        }
                        is ChunkResponse.Retryable -> {
                            attempt++
                            if (attempt > 5) {
                                throw UploadException.Failed(resp.reason)
                            }
                            delay(minOf(16_000L, 1000L shl (attempt - 1)))
                        }
                        is ChunkResponse.Fatal -> {
                            throw UploadException.Failed(resp.reason)
                        }
                    }
                }
            }
        } ?: throw UploadException.Failed("Could not open phone file for reading: $filename")

        throw UploadException.Failed("Upload ended without a Drive file ID for $filename.")
    }

    private fun initiateResumableSession(
        folderId: String,
        filename: String,
        mimeType: String,
        totalBytes: Long,
        mediaModifiedEpoch: Long?,
        token: String
    ): String? {
        val meta = JSONObject()
            .put("name", filename)
            .put("parents", JSONArray().put(folderId))
        formatRfc3339Epoch(mediaModifiedEpoch)?.let { mediaTime ->
            meta.put("createdTime", mediaTime)
            meta.put("modifiedTime", mediaTime)
        }
        val body = meta.toString().toByteArray(Charsets.UTF_8)
        val endpoint = "$baseUrl/upload/drive/v3/files?uploadType=resumable&supportsAllDrives=true"
        val conn = (URL(endpoint).openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 25_000
            readTimeout = 30_000
            setRequestProperty("Authorization", "Bearer $token")
            setRequestProperty("Content-Type", "application/json; charset=UTF-8")
            setRequestProperty("X-Upload-Content-Type", mimeType)
            setRequestProperty("X-Upload-Content-Length", totalBytes.toString())
            setFixedLengthStreamingMode(body.size)
        }
        return conn.useDisconnect {
            conn.outputStream.use { it.write(body) }
            when (val code = conn.responseCode) {
                401 -> null
                in 200..299 -> conn.getHeaderField("Location")
                    ?: throw UploadException.Failed("Drive did not return a resumable upload session URL.")
                else -> {
                    val err = conn.errorStream?.bufferedReader()?.use { it.readText() }.orEmpty()
                    throw UploadException.Failed("Failed to start upload (HTTP $code): ${err.take(240)}")
                }
            }
        }
    }

    private sealed class ProbeResult {
        data class Offset(val nextOffset: Long) : ProbeResult()
        data class Completed(val fileId: String) : ProbeResult()
        data object Expired : ProbeResult()
        data object AuthExpired : ProbeResult()
    }

    private fun probeResumableOffset(sessionUri: String, totalBytes: Long, token: String): ProbeResult {
        return try {
            val conn = (URL(sessionUri).openConnection() as HttpURLConnection).apply {
                requestMethod = "PUT"
                doOutput = true
                connectTimeout = 20_000
                readTimeout = 20_000
                setRequestProperty("Authorization", "Bearer $token")
                setRequestProperty("Content-Range", "bytes */$totalBytes")
                setFixedLengthStreamingMode(0)
            }
            conn.useDisconnect {
                conn.outputStream.use {}
                when (conn.responseCode) {
                    308 -> ProbeResult.Offset(parseRangeNextOffset(conn.getHeaderField("Range")))
                    200, 201 -> {
                        val body = conn.inputStream.bufferedReader().use { it.readText() }
                        val id = JSONObject(body).optString("id", "")
                        if (id.isNotBlank()) ProbeResult.Completed(id) else ProbeResult.Expired
                    }
                    401 -> ProbeResult.AuthExpired
                    else -> ProbeResult.Expired
                }
            }
        } catch (_: Exception) {
            ProbeResult.Expired
        }
    }

    private fun uploadSingleEmptyFile(sessionUri: String, mimeType: String, token: String): String {
        val conn = (URL(sessionUri).openConnection() as HttpURLConnection).apply {
            requestMethod = "PUT"
            doOutput = true
            connectTimeout = 20_000
            readTimeout = 20_000
            setRequestProperty("Authorization", "Bearer $token")
            setRequestProperty("Content-Type", mimeType)
            setFixedLengthStreamingMode(0)
        }
        return conn.useDisconnect {
            conn.outputStream.use {}
            val code = conn.responseCode
            if (code !in 200..299) {
                throw UploadException.Failed("Empty file upload failed with HTTP $code")
            }
            val body = conn.inputStream.bufferedReader().use { it.readText() }
            JSONObject(body).optString("id", "").ifBlank {
                throw UploadException.Failed("Drive upload response missing file id.")
            }
        }
    }

    private sealed class ChunkResponse {
        data class Complete(val fileId: String) : ChunkResponse()
        data class ResumeIncomplete(val nextOffset: Long?) : ChunkResponse()
        data object AuthExpired : ChunkResponse()
        data class Retryable(val reason: String) : ChunkResponse()
        data class Fatal(val reason: String) : ChunkResponse()
    }

    private fun sendChunk(
        sessionUri: String,
        mimeType: String,
        token: String,
        bytes: ByteArray,
        len: Int,
        start: Long,
        end: Long,
        totalBytes: Long
    ): ChunkResponse {
        return try {
            val conn = (URL(sessionUri).openConnection() as HttpURLConnection).apply {
                requestMethod = "PUT"
                doOutput = true
                connectTimeout = 25_000
                readTimeout = 90_000
                setRequestProperty("Authorization", "Bearer $token")
                setRequestProperty("Content-Type", mimeType)
                setRequestProperty("Content-Range", "bytes $start-$end/$totalBytes")
                setFixedLengthStreamingMode(len)
            }
            conn.useDisconnect {
                conn.outputStream.use { it.write(bytes, 0, len) }
                when (val code = conn.responseCode) {
                    200, 201 -> {
                        val body = conn.inputStream.bufferedReader().use { it.readText() }
                        val id = JSONObject(body).optString("id", "")
                        if (id.isNotBlank()) ChunkResponse.Complete(id)
                        else ChunkResponse.Fatal("Drive returned HTTP $code without file ID.")
                    }
                    308 -> {
                        val range = conn.getHeaderField("Range")
                        val next = if (!range.isNullOrBlank()) parseRangeNextOffset(range) else null
                        ChunkResponse.ResumeIncomplete(next)
                    }
                    401 -> ChunkResponse.AuthExpired
                    408, 429, in 500..599 -> ChunkResponse.Retryable("Transient Drive error (HTTP $code).")
                    else -> {
                        val err = conn.errorStream?.bufferedReader()?.use { it.readText() }.orEmpty()
                        ChunkResponse.Fatal("Drive upload failed (HTTP $code): ${err.take(240)}")
                    }
                }
            }
        } catch (e: Exception) {
            ChunkResponse.Retryable("Network error during upload: ${e.message ?: e.javaClass.simpleName}")
        }
    }

    private fun getJson(endpoint: String, token: String): JSONObject {
        val conn = (URL(endpoint).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 20_000
            readTimeout = 30_000
            setRequestProperty("Authorization", "Bearer $token")
        }
        return conn.useDisconnect {
            val code = conn.responseCode
            if (code == 401) throw AuthExpiredException()
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val text = stream?.bufferedReader()?.use { it.readText() }.orEmpty()
            if (code !in 200..299) {
                throw IllegalStateException("Google Drive API error ($code): ${text.take(240)}")
            }
            JSONObject(text)
        }
    }

    private class AuthExpiredException : Exception("Google Drive authentication expired.")

    companion object {
        const val GOOGLE_API_BASE = "https://www.googleapis.com"
        const val FOLDER_MIME = "application/vnd.google-apps.folder"
        const val CHUNK_STANDARD_BYTES = 8 * 1024 * 1024
        const val CHUNK_LARGE_BYTES = 16 * 1024 * 1024
        const val LARGE_FILE_THRESHOLD_BYTES = 500L * 1024L * 1024L

        fun chooseChunkSize(totalBytes: Long): Int =
            if (totalBytes >= LARGE_FILE_THRESHOLD_BYTES) CHUNK_LARGE_BYTES else CHUNK_STANDARD_BYTES

        fun parseRangeNextOffset(rangeHeader: String?): Long {
            if (rangeHeader.isNullOrBlank()) return 0L
            val dashIdx = rangeHeader.indexOf('-')
            if (dashIdx < 0) return 0L
            val endStr = rangeHeader.substring(dashIdx + 1).trim()
            val endByte = endStr.toLongOrNull() ?: return 0L
            return endByte + 1L
        }

        fun escapeDriveQueryLiteral(raw: String): String =
            raw.replace("\\", "\\\\").replace("'", "\\'")

        fun upgradeDriveThumbnailLink(link: String): String {
            val eqIdx = link.lastIndexOf("=s")
            if (eqIdx > 0 && eqIdx + 2 < link.length) {
                val suffix = link.substring(eqIdx + 2)
                if (suffix.all { it.isDigit() }) {
                    return "${link.substring(0, eqIdx)}=s480"
                }
            }
            return link
        }

        fun formatRfc3339Epoch(epochSeconds: Long?): String? {
            if (epochSeconds == null || epochSeconds <= 0L) return null
            val fmt = SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss'Z'", Locale.US).apply {
                timeZone = TimeZone.getTimeZone("UTC")
            }
            return fmt.format(java.util.Date(epochSeconds * 1000L))
        }

        fun parseRfc3339Epoch(raw: String): Long {
            if (raw.isBlank()) return 0L
            val patterns = arrayOf(
                "yyyy-MM-dd'T'HH:mm:ss.SSS'Z'",
                "yyyy-MM-dd'T'HH:mm:ss'Z'"
            )
            for (pattern in patterns) {
                try {
                    val fmt = SimpleDateFormat(pattern, Locale.US).apply {
                        timeZone = TimeZone.getTimeZone("UTC")
                    }
                    val date = fmt.parse(raw)
                    if (date != null) return date.time / 1000L
                } catch (_: Exception) {
                }
            }
            return 0L
        }

        private fun skipExact(input: InputStream, bytesToSkip: Long) {
            var remaining = bytesToSkip
            val discard = ByteArray(64 * 1024)
            while (remaining > 0L) {
                val skipped = input.skip(remaining)
                if (skipped > 0L) {
                    remaining -= skipped
                } else {
                    val r = input.read(discard, 0, minOf(discard.size.toLong(), remaining).toInt())
                    if (r < 0) break
                    remaining -= r
                }
            }
        }

        private fun readChunkExact(input: InputStream, buffer: ByteArray, target: Int): Int {
            var total = 0
            while (total < target) {
                val n = input.read(buffer, total, target - total)
                if (n < 0) break
                total += n
            }
            return total
        }
    }
}

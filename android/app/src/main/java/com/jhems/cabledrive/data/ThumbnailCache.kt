package com.jhems.cabledrive.data

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.util.LruCache
import android.util.Size
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.security.MessageDigest

class ThumbnailCache(
    private val context: Context,
    private val driveClient: DriveApiClient
) {
    private val diskDir = File(context.cacheDir, "thumbs_v2").apply { mkdirs() }
    private val previewDir = File(context.cacheDir, "previews").apply { mkdirs() }

    private val memoryCache = object : LruCache<String, Bitmap>(28 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap): Int = value.byteCount
    }

    suspend fun getLocalThumbnail(item: LocalMediaItem): Bitmap? = withContext(Dispatchers.IO) {
        val key = sha256("local:${item.contentUri}:${item.sizeBytes}:${item.modifiedEpoch}")
        memoryCache.get(key)?.let { return@withContext it }

        val diskFile = File(diskDir, "$key.jpg")
        if (diskFile.exists()) {
            BitmapFactory.decodeFile(diskFile.absolutePath)?.let { bmp ->
                memoryCache.put(key, bmp)
                return@withContext bmp
            }
        }

        val uri = Uri.parse(item.contentUri)
        val decoded: Bitmap? = runCatching {
            context.contentResolver.loadThumbnail(uri, Size(384, 384), null)
        }.getOrNull() ?: if (item.mediaType == MediaType.VIDEO) {
            extractVideoFrame(uri)
        } else {
            decodeImageFallback(uri, 384)
        }

        if (decoded != null) {
            saveBitmapToDisk(diskFile, decoded, 84)
            memoryCache.put(key, decoded)
        }
        decoded
    }

    suspend fun getDriveThumbnail(item: DriveMediaItem): Bitmap? = withContext(Dispatchers.IO) {
        val key = sha256("drive:${item.id}:${item.sizeBytes}:${item.modifiedEpoch}")
        memoryCache.get(key)?.let { return@withContext it }

        val diskFile = File(diskDir, "$key.jpg")
        if (diskFile.exists()) {
            BitmapFactory.decodeFile(diskFile.absolutePath)?.let { bmp ->
                memoryCache.put(key, bmp)
                return@withContext bmp
            }
        }

        val thumbUrl = item.thumbnailLink ?: return@withContext null
        val bytes = runCatching { driveClient.downloadBytesWithAuth(thumbUrl) }.getOrNull()
            ?: return@withContext null
        val bmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: return@withContext null
        saveBitmapToDisk(diskFile, bmp, 84)
        memoryCache.put(key, bmp)
        bmp
    }

    suspend fun loadFullLocalPhoto(item: LocalMediaItem): Bitmap? = withContext(Dispatchers.IO) {
        decodeImageFallback(Uri.parse(item.contentUri), 2048)
    }

    suspend fun loadFullDrivePhoto(item: DriveMediaItem): Bitmap? = withContext(Dispatchers.IO) {
        val key = sha256("drive_photo:${item.id}:${item.sizeBytes}:${item.modifiedEpoch}")
        val cached = File(previewDir, "$key.bin")
        if (!cached.exists()) {
            val bytes = driveClient.downloadBytesWithAuth(driveClient.driveMediaDownloadUrl(item.id))
            cached.writeBytes(bytes)
        }
        runCatching {
            val source = ImageDecoder.createSource(cached)
            ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
                val maxDim = maxOf(info.size.width, info.size.height)
                if (maxDim > 2048) {
                    val ratio = 2048f / maxDim.toFloat()
                    decoder.setTargetSize(
                        (info.size.width * ratio).toInt().coerceAtLeast(1),
                        (info.size.height * ratio).toInt().coerceAtLeast(1)
                    )
                }
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
        }.getOrElse {
            BitmapFactory.decodeFile(cached.absolutePath)
        }
    }

    suspend fun clearAll(): Long = withContext(Dispatchers.IO) {
        memoryCache.evictAll()
        var freed = 0L
        for (dir in arrayOf(diskDir, previewDir)) {
            dir.listFiles()?.forEach { file ->
                freed += file.length()
                file.delete()
            }
        }
        freed
    }

    private fun extractVideoFrame(uri: Uri): Bitmap? {
        val retriever = MediaMetadataRetriever()
        return try {
            retriever.setDataSource(context, uri)
            retriever.getScaledFrameAtTime(
                1_000_000L,
                MediaMetadataRetriever.OPTION_CLOSEST_SYNC,
                384,
                384
            ) ?: retriever.frameAtTime
        } catch (_: Exception) {
            null
        } finally {
            runCatching { retriever.release() }
        }
    }

    private fun decodeImageFallback(uri: Uri, maxEdge: Int): Bitmap? {
        return runCatching {
            val source = ImageDecoder.createSource(context.contentResolver, uri)
            ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
                val maxDim = maxOf(info.size.width, info.size.height)
                if (maxDim > maxEdge) {
                    val ratio = maxEdge.toFloat() / maxDim.toFloat()
                    decoder.setTargetSize(
                        (info.size.width * ratio).toInt().coerceAtLeast(1),
                        (info.size.height * ratio).toInt().coerceAtLeast(1)
                    )
                }
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
        }.getOrNull()
    }

    private fun saveBitmapToDisk(file: File, bmp: Bitmap, quality: Int) {
        runCatching {
            val tmp = File(file.parentFile, "${file.name}.tmp")
            tmp.outputStream().use { out ->
                bmp.compress(Bitmap.CompressFormat.JPEG, quality, out)
            }
            if (!tmp.renameTo(file)) {
                tmp.delete()
            }
        }
    }

    private fun sha256(text: String): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(text.toByteArray(Charsets.UTF_8))
        return digest.joinToString("") { "%02x".format(it) }
    }
}

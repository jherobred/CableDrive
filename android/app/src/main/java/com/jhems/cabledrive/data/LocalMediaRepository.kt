package com.jhems.cabledrive.data

import android.content.ContentUris
import android.content.Context
import android.provider.MediaStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

class LocalMediaRepository(private val context: Context) {
    /**
     * Streams discovered images and videos in live batches of 60 so the gallery renders
     * immediately instead of waiting for the entire device MediaStore query to finish.
     */
    suspend fun scanStreaming(
        onBatch: (batch: List<LocalMediaItem>, totalScanned: Int, label: String) -> Unit
    ): List<LocalMediaItem> = withContext(Dispatchers.IO) {
        val all = mutableListOf<LocalMediaItem>()
        scanCollection(
            uri = MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
            mediaType = MediaType.PHOTO,
            label = "Photos",
            all = all,
            onBatch = onBatch
        )
        scanCollection(
            uri = MediaStore.Video.Media.EXTERNAL_CONTENT_URI,
            mediaType = MediaType.VIDEO,
            label = "Videos",
            all = all,
            onBatch = onBatch
        )
        all.sortWith(
            compareByDescending<LocalMediaItem> { it.modifiedEpoch }
                .thenBy { it.filename.lowercase() }
        )
        all
    }

    private fun scanCollection(
        uri: android.net.Uri,
        mediaType: MediaType,
        label: String,
        all: MutableList<LocalMediaItem>,
        onBatch: (List<LocalMediaItem>, Int, String) -> Unit
    ) {
        val projection = if (mediaType == MediaType.VIDEO) {
            arrayOf(
                MediaStore.MediaColumns._ID,
                MediaStore.MediaColumns.DISPLAY_NAME,
                MediaStore.MediaColumns.BUCKET_DISPLAY_NAME,
                MediaStore.MediaColumns.MIME_TYPE,
                MediaStore.MediaColumns.SIZE,
                MediaStore.MediaColumns.DATE_TAKEN,
                MediaStore.MediaColumns.DATE_MODIFIED,
                MediaStore.MediaColumns.WIDTH,
                MediaStore.MediaColumns.HEIGHT,
                MediaStore.Video.VideoColumns.DURATION
            )
        } else {
            arrayOf(
                MediaStore.MediaColumns._ID,
                MediaStore.MediaColumns.DISPLAY_NAME,
                MediaStore.MediaColumns.BUCKET_DISPLAY_NAME,
                MediaStore.MediaColumns.MIME_TYPE,
                MediaStore.MediaColumns.SIZE,
                MediaStore.MediaColumns.DATE_TAKEN,
                MediaStore.MediaColumns.DATE_MODIFIED,
                MediaStore.MediaColumns.WIDTH,
                MediaStore.MediaColumns.HEIGHT
            )
        }

        val sortOrder = "${MediaStore.MediaColumns.DATE_TAKEN} DESC, ${MediaStore.MediaColumns.DATE_MODIFIED} DESC"
        val batch = ArrayList<LocalMediaItem>(BATCH_SIZE)

        context.contentResolver.query(uri, projection, null, null, sortOrder)?.use { cursor ->
            val idCol = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns._ID)
            val nameCol = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.DISPLAY_NAME)
            val bucketCol = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.BUCKET_DISPLAY_NAME)
            val mimeCol = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.MIME_TYPE)
            val sizeCol = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.SIZE)
            val takenCol = cursor.getColumnIndex(MediaStore.MediaColumns.DATE_TAKEN)
            val dateCol = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.DATE_MODIFIED)
            val widthCol = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.WIDTH)
            val heightCol = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.HEIGHT)
            val durCol = if (mediaType == MediaType.VIDEO) {
                cursor.getColumnIndex(MediaStore.Video.VideoColumns.DURATION)
            } else {
                -1
            }

            while (cursor.moveToNext()) {
                val mediaId = cursor.getLong(idCol)
                val size = cursor.getLong(sizeCol)
                if (size <= 0L) continue
                val filename = cursor.getString(nameCol) ?: continue
                if (filename.startsWith(".")) continue
                val album = cursor.getString(bucketCol)?.takeIf { it.isNotBlank() } ?: "Other"
                val mime = cursor.getString(mimeCol)
                    ?: if (mediaType == MediaType.VIDEO) "video/mp4" else "image/jpeg"
                val dateTakenSec = if (takenCol >= 0 && !cursor.isNull(takenCol)) {
                    cursor.getLong(takenCol).takeIf { it > 0L }?.div(1000L)
                } else {
                    null
                }
                val modified = dateTakenSec ?: cursor.getLong(dateCol)
                val width = cursor.getInt(widthCol).takeIf { it > 0 }
                val height = cursor.getInt(heightCol).takeIf { it > 0 }
                val durationMs = if (durCol >= 0) cursor.getLong(durCol).takeIf { it >= 0L } else null
                val itemUri = ContentUris.withAppendedId(uri, mediaId).toString()

                val item = LocalMediaItem(
                    id = "${mediaType.name.lowercase()}-$mediaId",
                    contentUri = itemUri,
                    filename = filename,
                    album = album,
                    mediaType = mediaType,
                    mimeType = mime,
                    sizeBytes = size,
                    modifiedEpoch = modified,
                    durationMs = durationMs,
                    width = width,
                    height = height
                )
                all.add(item)
                batch.add(item)
                if (batch.size >= BATCH_SIZE) {
                    onBatch(ArrayList(batch), all.size, label)
                    batch.clear()
                }
            }
        }

        if (batch.isNotEmpty()) {
            onBatch(ArrayList(batch), all.size, label)
        }
    }

    companion object {
        private const val BATCH_SIZE = 60
    }
}

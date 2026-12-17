package com.jhems.cabledrive.data

import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

enum class MediaType {
    PHOTO,
    VIDEO
}

enum class MediaFilter {
    ALL,
    VIDEO,
    PHOTO
}

enum class MediaSortBy {
    NEWEST,
    LARGEST,
    NAME
}

data class LocalMediaItem(
    val id: String,
    val contentUri: String,
    val filename: String,
    val album: String,
    val mediaType: MediaType,
    val mimeType: String,
    val sizeBytes: Long,
    val modifiedEpoch: Long,
    val durationMs: Long? = null,
    val width: Int? = null,
    val height: Int? = null
)

data class DriveMediaItem(
    val id: String,
    val folderId: String,
    val filename: String,
    val mediaType: MediaType,
    val mimeType: String,
    val sizeBytes: Long,
    val modifiedEpoch: Long,
    val durationMs: Long? = null,
    val width: Int? = null,
    val height: Int? = null,
    val thumbnailLink: String? = null,
    val webViewLink: String? = null
)

data class DriveMediaPage(
    val items: List<DriveMediaItem>,
    val nextPageToken: String?
)

data class Destination(
    val id: String,
    val folderId: String,
    val driveName: String,
    val customLabel: String?,
    val url: String,
    val isSharedDrive: Boolean,
    val pinned: Boolean,
    val lastUsedAt: Long?,
    val createdAt: Long
) {
    val displayName: String
        get() = customLabel?.takeIf { it.isNotBlank() } ?: driveName
}

data class ResolvedFolder(
    val folderId: String,
    val name: String,
    val webViewLink: String?,
    val isSharedDrive: Boolean,
    val canAddChildren: Boolean
)

enum class TransferState(val wire: String) {
    QUEUED("queued"),
    UPLOADING("uploading"),
    PAUSED("paused"),
    VERIFYING("verifying"),
    COMPLETED("completed"),
    SKIPPED("skipped"),
    FAILED("failed"),
    CANCELLED("cancelled");

    val isActive: Boolean
        get() = this == QUEUED || this == UPLOADING || this == VERIFYING

    val isPausable: Boolean
        get() = this == QUEUED || this == UPLOADING

    val isCancellable: Boolean
        get() = this == QUEUED || this == UPLOADING || this == PAUSED

    val isBulkCancellable: Boolean
        get() = isCancellable || this == FAILED

    val isFinished: Boolean
        get() = this == COMPLETED || this == SKIPPED || this == CANCELLED

    companion object {
        fun fromWire(value: String): TransferState =
            entries.firstOrNull { it.wire == value } ?: FAILED
    }
}

data class TransferTask(
    val id: String,
    val contentUri: String,
    val filename: String,
    val mimeType: String,
    val totalBytes: Long,
    val destinationFolderId: String,
    val destinationName: String,
    val sessionUri: String?,
    val bytesUploaded: Long,
    val driveFileId: String?,
    val state: TransferState,
    val errorMessage: String?,
    val deleteAfterUpload: Boolean,
    val mediaModifiedEpoch: Long? = null,
    val createdAt: Long,
    val updatedAt: Long
)

data class TransferSpeedEntry(
    val speedBps: Long,
    val etaSeconds: Long?
)

data class OAuthClientConfig(
    val clientId: String,
    val clientSecret: String
)

data class StoredTokens(
    val accessToken: String,
    val refreshToken: String,
    val expiresAtEpoch: Long,
    val accountEmail: String?,
    val accountName: String?
)

data class AuthStatus(
    val configured: Boolean = false,
    val signedIn: Boolean = false,
    val email: String? = null,
    val name: String? = null,
    val clientIdHint: String? = null
)

data class AppSettings(
    val maxConcurrency: Int = 2,
    val skipDuplicates: Boolean = true,
    val groupByDate: Boolean = true
)

data class UpdateInfo(
    val currentVersion: String,
    val latestVersion: String,
    val updateAvailable: Boolean,
    val releaseUrl: String,
    val apkUrl: String?,
    val apkName: String?,
    val checksumUrl: String?,
    val releaseNotes: String?
)

data class UpdateProgress(
    val downloadedBytes: Long,
    val totalBytes: Long?,
    val status: String
)

private val SPECIAL_PHOTO_EXTENSIONS = setOf(
    "dng", "heic", "heif", "raw", "arw", "cr2", "cr3", "nef", "orf", "raf", "rw2", "tif", "tiff"
)

fun formatBytes(bytes: Long): String {
    if (bytes <= 0L) return "0 B"
    val units = arrayOf("B", "KB", "MB", "GB", "TB")
    var value = bytes.toDouble()
    var unitIndex = 0
    while (value >= 1024.0 && unitIndex < units.lastIndex) {
        value /= 1024.0
        unitIndex++
    }
    return when (unitIndex) {
        0 -> "${value.toLong()} B"
        1 -> if (value < 10.0) String.format(Locale.US, "%.1f KB", value) else "${value.toLong()} KB"
        else -> String.format(Locale.US, "%.1f %s", value, units[unitIndex])
    }
}

fun formatDuration(durationMs: Long?): String {
    if (durationMs == null || durationMs < 0L) return ""
    val totalSeconds = durationMs / 1000L
    val hours = totalSeconds / 3600L
    val minutes = (totalSeconds % 3600L) / 60L
    val seconds = totalSeconds % 60L
    return if (hours > 0L) {
        String.format(Locale.US, "%d:%02d:%02d", hours, minutes, seconds)
    } else {
        String.format(Locale.US, "%02d:%02d", minutes, seconds)
    }
}

fun formatSpeed(bps: Long): String = if (bps <= 0L) "0 B/s" else "${formatBytes(bps)}/s"

fun formatEta(seconds: Long?): String {
    if (seconds == null || seconds < 0L) return ""
    if (seconds < 60L) return "${seconds}s"
    val hours = seconds / 3600L
    val mins = (seconds % 3600L) / 60L
    val rem = seconds % 60L
    return if (hours > 0L) {
        String.format(Locale.US, "%dh %02dm", hours, mins)
    } else {
        String.format(Locale.US, "%dm %02ds", mins, rem)
    }
}

fun getMediaDateKey(epochSeconds: Long): String {
    if (epochSeconds <= 0L) return "unknown"
    val fmt = SimpleDateFormat("yyyy-MM-dd", Locale.US)
    return fmt.format(Date(epochSeconds * 1000L))
}

fun formatDateHeading(epochSeconds: Long): String {
    if (epochSeconds <= 0L) return "Unknown Date"
    val fmt = SimpleDateFormat("MMM d, yyyy", Locale.US)
    return fmt.format(Date(epochSeconds * 1000L))
}

fun formatDateTime(epochSeconds: Long): String {
    if (epochSeconds <= 0L) return "Unknown"
    val fmt = SimpleDateFormat("MMM d, yyyy h:mm a", Locale.US)
    return fmt.format(Date(epochSeconds * 1000L))
}

fun getFileExtension(filename: String): String {
    val base = filename.substringAfterLast('/').substringAfterLast('\\')
    val dot = base.lastIndexOf('.')
    if (dot <= 0 || dot == base.lastIndex) return ""
    return base.substring(dot + 1).trim().lowercase(Locale.US)
}

fun getSpecialPhotoFormatBadge(mediaType: MediaType, filename: String): String? {
    if (mediaType != MediaType.PHOTO) return null
    val ext = getFileExtension(filename)
    return if (ext in SPECIAL_PHOTO_EXTENSIONS) ext.uppercase(Locale.US) else null
}

fun getMediaFormatLabel(filename: String, mimeType: String): String {
    val ext = getFileExtension(filename)
    return if (ext.isNotEmpty()) ext.uppercase(Locale.US) else mimeType.ifBlank { "Unknown" }
}

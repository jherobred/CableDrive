package com.jhems.cabledrive.data

import java.net.URI
import java.net.URLDecoder

object DriveUrlParser {
    private val FOLDER_ID_REGEX = Regex("^[A-Za-z0-9_-]{10,128}$")
    private val FOLDERS_SEGMENT_REGEX = Regex("/folders/([A-Za-z0-9_-]{10,128})")

    fun extractFolderId(raw: String): String {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) {
            throw IllegalArgumentException("Paste a Google Drive folder link or folder ID first.")
        }

        if (FOLDER_ID_REGEX.matches(trimmed)) {
            return trimmed
        }

        val normalized = if (trimmed.startsWith("http://", true) || trimmed.startsWith("https://", true)) {
            trimmed
        } else {
            "https://$trimmed"
        }

        val uri = try {
            URI(normalized)
        } catch (_: Exception) {
            throw IllegalArgumentException("Could not parse Google Drive folder URL.")
        }

        val host = uri.host?.lowercase() ?: ""
        if (host != "drive.google.com" && host != "docs.google.com") {
            throw IllegalArgumentException("Link must be a Google Drive folder URL or raw folder ID.")
        }

        val path = uri.path ?: ""
        FOLDERS_SEGMENT_REGEX.find(path)?.groupValues?.getOrNull(1)?.let { return it }

        val query = uri.rawQuery ?: ""
        for (pair in query.split('&')) {
            val parts = pair.split('=', limit = 2)
            if (parts.size == 2 && parts[0] == "id") {
                val decoded = URLDecoder.decode(parts[1], "UTF-8").trim()
                if (FOLDER_ID_REGEX.matches(decoded)) {
                    return decoded
                }
            }
        }

        throw IllegalArgumentException(
            "Could not find a Google Drive folder ID in that link. Open the folder in Google Drive and copy its URL."
        )
    }
}

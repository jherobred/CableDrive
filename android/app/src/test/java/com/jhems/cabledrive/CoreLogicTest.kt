package com.jhems.cabledrive

import com.jhems.cabledrive.data.DriveApiClient
import com.jhems.cabledrive.data.DriveUrlParser
import com.jhems.cabledrive.data.GoogleAuthManager
import com.jhems.cabledrive.data.MediaType
import com.jhems.cabledrive.data.UpdateChecker
import com.jhems.cabledrive.data.formatBytes
import com.jhems.cabledrive.data.formatDuration
import com.jhems.cabledrive.data.getSpecialPhotoFormatBadge
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CoreLogicTest {
    @Test
    fun testDriveUrlParserVariants() {
        assertEquals(
            "1AbCdEfGhIjKlMnOpQr",
            DriveUrlParser.extractFolderId("https://drive.google.com/drive/folders/1AbCdEfGhIjKlMnOpQr?usp=sharing")
        )
        assertEquals(
            "1AbCdEfGhIjKlMnOpQr",
            DriveUrlParser.extractFolderId("https://drive.google.com/drive/u/0/folders/1AbCdEfGhIjKlMnOpQr")
        )
        assertEquals(
            "1AbCdEfGhIjKlMnOpQr",
            DriveUrlParser.extractFolderId("https://drive.google.com/open?id=1AbCdEfGhIjKlMnOpQr")
        )
        assertEquals(
            "1AbCdEfGhIjKlMnOpQr",
            DriveUrlParser.extractFolderId("1AbCdEfGhIjKlMnOpQr")
        )
    }

    @Test(expected = IllegalArgumentException::class)
    fun testDriveUrlParserRejectsNonDriveUrl() {
        DriveUrlParser.extractFolderId("https://example.com/drive/folders/1AbCdEfGhIjKlMnOpQr")
    }

    @Test
    fun testDriveClientHelpers() {
        assertEquals(DriveApiClient.CHUNK_STANDARD_BYTES, DriveApiClient.chooseChunkSize(100_000_000L))
        assertEquals(DriveApiClient.CHUNK_LARGE_BYTES, DriveApiClient.chooseChunkSize(600_000_000L))
        assertEquals(8_388_608L, DriveApiClient.parseRangeNextOffset("bytes=0-8388607"))
        assertEquals(0L, DriveApiClient.parseRangeNextOffset(null))
        assertEquals("Alex\\'s \\\\ Clip.mp4", DriveApiClient.escapeDriveQueryLiteral("Alex's \\ Clip.mp4"))
        assertEquals(
            "https://lh3.googleusercontent.com/abc=s480",
            DriveApiClient.upgradeDriveThumbnailLink("https://lh3.googleusercontent.com/abc=s220")
        )
        assertEquals("2026-12-18T00:00:00Z", DriveApiClient.formatRfc3339Epoch(1797552000L))
        assertNull(DriveApiClient.formatRfc3339Epoch(0L))
    }

    @Test
    fun testOAuthClientSecretJsonParsing() {
        val validJson = """{"installed":{"client_id":"123.apps.googleusercontent.com","client_secret":"sec-456"}}"""
        val cfg = GoogleAuthManager.parseClientSecretJson(validJson)
        assertEquals("123.apps.googleusercontent.com", cfg.clientId)
        assertEquals("sec-456", cfg.clientSecret)

        val url = GoogleAuthManager.buildAuthorizeUrl(
            cfg.clientId,
            "http://127.0.0.1:43210/callback",
            "challenge123",
            "state456"
        )
        assertTrue(url.contains("googleapis.com%2Fauth%2Fdrive"))
        assertTrue(url.contains("code_challenge_method=S256"))
    }

    @Test(expected = IllegalArgumentException::class)
    fun testOAuthRejectsWebClientJson() {
        val webJson = """{"web":{"client_id":"123.apps.googleusercontent.com","client_secret":"sec-456"}}"""
        GoogleAuthManager.parseClientSecretJson(webJson)
    }

    @Test
    fun testUpdateSemVerAndReleaseParsing() {
        assertTrue(UpdateChecker.isNewerSemVer("0.2.1", "0.2.2"))
        assertTrue(UpdateChecker.isNewerSemVer("0.2.1", "0.3.0"))
        assertFalse(UpdateChecker.isNewerSemVer("0.2.1", "0.2.1"))
        assertFalse(UpdateChecker.isNewerSemVer("0.3.0", "0.2.9"))

        val releaseJson = """
            {
              "tag_name": "v0.3.0",
              "html_url": "https://github.com/jherobred/CableDrive/releases/tag/v0.3.0",
              "body": "Android APK release",
              "assets": [
                {"name": "CableDrive-0.3.0.apk", "browser_download_url": "https://example.com/CableDrive-0.3.0.apk"},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://example.com/SHA256SUMS.txt"}
              ]
            }
        """.trimIndent()
        val info = UpdateChecker.parseReleaseJson(releaseJson, "0.2.1")
        assertTrue(info.updateAvailable)
        assertEquals("0.3.0", info.latestVersion)
        assertEquals("CableDrive-0.3.0.apk", info.apkName)
    }

    @Test
    fun testFormattersAndRawBadges() {
        assertEquals("0 B", formatBytes(0L))
        assertEquals("1.8 GB", formatBytes(1_932_735_283L))
        assertEquals("04:18", formatDuration(258_000L))
        assertEquals("DNG", getSpecialPhotoFormatBadge(MediaType.PHOTO, "RAW_042.dng"))
        assertEquals("HEIC", getSpecialPhotoFormatBadge(MediaType.PHOTO, "IMG_1.HEIC"))
        assertNull(getSpecialPhotoFormatBadge(MediaType.PHOTO, "IMG_1.jpg"))
        assertNull(getSpecialPhotoFormatBadge(MediaType.VIDEO, "CLIP.mp4"))
    }
}

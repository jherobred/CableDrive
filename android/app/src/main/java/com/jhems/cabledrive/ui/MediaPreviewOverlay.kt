package com.jhems.cabledrive.ui

import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.widget.MediaController
import android.widget.VideoView
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import com.jhems.cabledrive.data.DriveApiClient
import com.jhems.cabledrive.data.DriveMediaItem
import com.jhems.cabledrive.data.LocalMediaItem
import com.jhems.cabledrive.data.MediaType
import com.jhems.cabledrive.data.ThumbnailCache
import com.jhems.cabledrive.data.formatBytes
import com.jhems.cabledrive.data.formatDateTime
import com.jhems.cabledrive.data.formatDuration
import com.jhems.cabledrive.data.getMediaFormatLabel

sealed class PreviewTarget {
    data class Local(val item: LocalMediaItem, val list: List<LocalMediaItem>) : PreviewTarget()
    data class Drive(
        val item: DriveMediaItem,
        val list: List<DriveMediaItem>,
        val folderName: String
    ) : PreviewTarget()
}

@Composable
fun MediaPreviewOverlay(
    target: PreviewTarget,
    selectedLocalIds: Set<String>,
    thumbnailCache: ThumbnailCache,
    driveClient: DriveApiClient,
    onToggleSelectLocal: (String) -> Unit,
    onNavigate: (PreviewTarget) -> Unit,
    onClose: () -> Unit
) {
    val context = LocalContext.current
    var infoOpen by remember { mutableStateOf(true) }
    var zoom by remember { mutableFloatStateOf(1f) }
    var pan by remember { mutableStateOf(Offset.Zero) }
    var rotation by remember { mutableFloatStateOf(0f) }

    val itemId = when (target) {
        is PreviewTarget.Local -> "local:${target.item.id}"
        is PreviewTarget.Drive -> "drive:${target.item.id}"
    }
    val filename = when (target) {
        is PreviewTarget.Local -> target.item.filename
        is PreviewTarget.Drive -> target.item.filename
    }
    val mediaType = when (target) {
        is PreviewTarget.Local -> target.item.mediaType
        is PreviewTarget.Drive -> target.item.mediaType
    }
    val mimeType = when (target) {
        is PreviewTarget.Local -> target.item.mimeType
        is PreviewTarget.Drive -> target.item.mimeType
    }
    val sizeBytes = when (target) {
        is PreviewTarget.Local -> target.item.sizeBytes
        is PreviewTarget.Drive -> target.item.sizeBytes
    }
    val modifiedEpoch = when (target) {
        is PreviewTarget.Local -> target.item.modifiedEpoch
        is PreviewTarget.Drive -> target.item.modifiedEpoch
    }
    val durationMs = when (target) {
        is PreviewTarget.Local -> target.item.durationMs
        is PreviewTarget.Drive -> target.item.durationMs
    }
    val width = when (target) {
        is PreviewTarget.Local -> target.item.width
        is PreviewTarget.Drive -> target.item.width
    }
    val height = when (target) {
        is PreviewTarget.Local -> target.item.height
        is PreviewTarget.Drive -> target.item.height
    }

    var fullBitmap by remember(itemId) { mutableStateOf<Bitmap?>(null) }
    var loadingMedia by remember(itemId) { mutableStateOf(false) }
    var loadError by remember(itemId) { mutableStateOf<String?>(null) }
    var driveStreamToken by remember(itemId) { mutableStateOf<String?>(null) }

    LaunchedEffect(itemId) {
        zoom = 1f
        pan = Offset.Zero
        rotation = 0f
        fullBitmap = null
        loadError = null
        driveStreamToken = null
        loadingMedia = true
        try {
            when (target) {
                is PreviewTarget.Local -> {
                    if (target.item.mediaType == MediaType.PHOTO) {
                        fullBitmap = thumbnailCache.loadFullLocalPhoto(target.item)
                            ?: thumbnailCache.getLocalThumbnail(target.item)
                    }
                }
                is PreviewTarget.Drive -> {
                    if (target.item.mediaType == MediaType.PHOTO) {
                        fullBitmap = thumbnailCache.loadFullDrivePhoto(target.item)
                            ?: thumbnailCache.getDriveThumbnail(target.item)
                    } else {
                        driveStreamToken = driveClient.getAccessToken()
                    }
                }
            }
        } catch (e: Exception) {
            loadError = e.message ?: "Could not load preview."
        } finally {
            loadingMedia = false
        }
    }

    val prevTarget: PreviewTarget? = remember(target) {
        when (target) {
            is PreviewTarget.Local -> {
                val idx = target.list.indexOfFirst { it.id == target.item.id }
                if (idx > 0) target.copy(item = target.list[idx - 1]) else null
            }
            is PreviewTarget.Drive -> {
                val idx = target.list.indexOfFirst { it.id == target.item.id }
                if (idx > 0) target.copy(item = target.list[idx - 1]) else null
            }
        }
    }
    val nextTarget: PreviewTarget? = remember(target) {
        when (target) {
            is PreviewTarget.Local -> {
                val idx = target.list.indexOfFirst { it.id == target.item.id }
                if (idx in 0 until target.list.lastIndex) target.copy(item = target.list[idx + 1]) else null
            }
            is PreviewTarget.Drive -> {
                val idx = target.list.indexOfFirst { it.id == target.item.id }
                if (idx in 0 until target.list.lastIndex) target.copy(item = target.list[idx + 1]) else null
            }
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(StudioColors.BgCanvas)
            .statusBarsPadding()
    ) {
        // Header Bar
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(StudioColors.BgSurface)
                .padding(horizontal = 8.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            IconButton(onClick = onClose) {
                Icon(CableIcons.Close, contentDescription = "Close preview", tint = StudioColors.TextPrimary)
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = filename,
                    color = StudioColors.TextPrimary,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
                Text(
                    text = "${formatBytes(sizeBytes)}  ${formatDateTime(modifiedEpoch)}",
                    color = StudioColors.TextSecondary,
                    fontSize = 11.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
            if (mediaType == MediaType.PHOTO) {
                IconButton(onClick = { rotation = (rotation + 90f) % 360f }) {
                    Icon(CableIcons.Rotate, contentDescription = "Rotate 90 degrees", tint = StudioColors.TextPrimary)
                }
            }
            when (target) {
                is PreviewTarget.Local -> {
                    val isSelected = target.item.id in selectedLocalIds
                    Button(
                        onClick = { onToggleSelectLocal(target.item.id) },
                        colors = ButtonDefaults.buttonColors(
                            containerColor = if (isSelected) StudioColors.BgElevated else StudioColors.AccentHover,
                            contentColor = StudioColors.TextPrimary
                        ),
                        shape = RoundedCornerShape(6.dp)
                    ) {
                        Text(if (isSelected) "Selected" else "Select", fontSize = 12.sp)
                    }
                }
                is PreviewTarget.Drive -> {
                    target.item.webViewLink?.let { link ->
                        Button(
                            onClick = {
                                runCatching {
                                    context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)))
                                }
                            },
                            colors = ButtonDefaults.buttonColors(
                                containerColor = StudioColors.BgElevated,
                                contentColor = StudioColors.TextPrimary
                            ),
                            shape = RoundedCornerShape(6.dp)
                        ) {
                            Text("Drive", fontSize = 12.sp)
                        }
                    }
                }
            }
            Spacer(Modifier.width(4.dp))
            IconButton(onClick = { infoOpen = !infoOpen }) {
                Icon(
                    CableIcons.Info,
                    contentDescription = "Toggle details",
                    tint = if (infoOpen) StudioColors.Accent else StudioColors.TextSecondary
                )
            }
        }

        // Main Stage + Right Details Panel (side-by-side on wide screens, stacked cleanly on portrait)
        BoxWithConstraints(modifier = Modifier.weight(1f).fillMaxWidth()) {
            val wideLayout = maxWidth >= 600.dp

            val stageContent: @Composable (Modifier) -> Unit = { mod ->
                Box(
                    modifier = mod.background(StudioColors.BgCanvas),
                    contentAlignment = Alignment.Center
                ) {
                    if (mediaType == MediaType.VIDEO) {
                        val videoUri: Uri? = when (target) {
                            is PreviewTarget.Local -> Uri.parse(target.item.contentUri)
                            is PreviewTarget.Drive -> Uri.parse(driveClient.driveMediaDownloadUrl(target.item.id))
                        }
                        val readyForVideo = target is PreviewTarget.Local || driveStreamToken != null
                        if (videoUri != null && readyForVideo) {
                            AndroidView(
                                modifier = Modifier.fillMaxSize(),
                                factory = { ctx ->
                                    VideoView(ctx).apply {
                                        val controller = MediaController(ctx)
                                        controller.setAnchorView(this)
                                        setMediaController(controller)
                                        setOnPreparedListener { mp ->
                                            mp.isLooping = true
                                            start()
                                        }
                                        setOnErrorListener { _, _, _ ->
                                            loadError = "Video codec could not play natively on this device."
                                            true
                                        }
                                    }
                                },
                                update = { view ->
                                    val tagKey = "$itemId:${driveStreamToken != null}"
                                    if (view.tag != tagKey) {
                                        view.tag = tagKey
                                        if (target is PreviewTarget.Drive && driveStreamToken != null) {
                                            view.setVideoURI(
                                                videoUri,
                                                mapOf("Authorization" to "Bearer $driveStreamToken")
                                            )
                                        } else {
                                            view.setVideoURI(videoUri)
                                        }
                                    }
                                }
                            )
                        } else if (loadingMedia) {
                            CircularProgressIndicator(color = StudioColors.Accent)
                        }
                    } else {
                        val bmp = fullBitmap
                        if (bmp != null) {
                            Image(
                                bitmap = bmp.asImageBitmap(),
                                contentDescription = filename,
                                contentScale = ContentScale.Fit,
                                modifier = Modifier
                                    .fillMaxSize()
                                    .pointerInput(itemId) {
                                        detectTapGestures(
                                            onDoubleTap = {
                                                if (zoom > 1.05f) {
                                                    zoom = 1f
                                                    pan = Offset.Zero
                                                } else {
                                                    zoom = 2.5f
                                                }
                                            }
                                        )
                                    }
                                    .pointerInput(itemId) {
                                        detectTransformGestures { _, panChange, zoomChange, _ ->
                                            val nextZoom = (zoom * zoomChange).coerceIn(1f, 6f)
                                            zoom = nextZoom
                                            pan = if (nextZoom <= 1.01f) Offset.Zero else pan + panChange
                                        }
                                    }
                                    .graphicsLayer(
                                        scaleX = zoom,
                                        scaleY = zoom,
                                        translationX = pan.x,
                                        translationY = pan.y,
                                        rotationZ = rotation
                                    )
                            )
                        } else if (loadingMedia) {
                            CircularProgressIndicator(color = StudioColors.Accent)
                        } else {
                            Text("Preview unavailable", color = StudioColors.TextSecondary, fontSize = 13.sp)
                        }
                    }

                    if (loadError != null) {
                        Text(
                            text = loadError!!,
                            color = StudioColors.StatusWarn,
                            fontSize = 12.sp,
                            modifier = Modifier
                                .align(Alignment.BottomCenter)
                                .padding(12.dp)
                                .background(StudioColors.BgSurface, RoundedCornerShape(6.dp))
                                .border(1.dp, StudioColors.StatusWarn, RoundedCornerShape(6.dp))
                                .padding(horizontal = 10.dp, vertical = 6.dp)
                        )
                    }

                    // Prev / Next overlay controls
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .align(Alignment.Center)
                            .padding(horizontal = 8.dp),
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        if (prevTarget != null) {
                            Button(
                                onClick = { onNavigate(prevTarget) },
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = StudioColors.BgSurface.copy(alpha = 0.85f),
                                    contentColor = StudioColors.TextPrimary
                                ),
                                shape = RoundedCornerShape(20.dp)
                            ) {
                                Text("<", fontSize = 16.sp, fontWeight = FontWeight.Bold)
                            }
                        } else {
                            Spacer(Modifier.width(1.dp))
                        }

                        if (nextTarget != null) {
                            Button(
                                onClick = { onNavigate(nextTarget) },
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = StudioColors.BgSurface.copy(alpha = 0.85f),
                                    contentColor = StudioColors.TextPrimary
                                ),
                                shape = RoundedCornerShape(20.dp)
                            ) {
                                Text(">", fontSize = 16.sp, fontWeight = FontWeight.Bold)
                            }
                        }
                    }
                }
            }

            val detailsPanel: @Composable (Modifier) -> Unit = { mod ->
                Column(
                    modifier = mod
                        .background(StudioColors.BgSurface)
                        .border(1.dp, StudioColors.BorderSubtle)
                        .verticalScroll(rememberScrollState())
                        .padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    Text(
                        text = "FILE DETAILS",
                        color = StudioColors.TextSecondary,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                        letterSpacing = 0.8.sp
                    )
                    DetailRow("Filename", filename)
                    DetailRow("Format", getMediaFormatLabel(filename, mimeType))
                    when (target) {
                        is PreviewTarget.Local -> DetailRow("Album", target.item.album)
                        is PreviewTarget.Drive -> DetailRow("Source", "Google Drive (${target.folderName})")
                    }
                    DetailRow("File size", formatBytes(sizeBytes), mono = true)
                    if (width != null && height != null) {
                        DetailRow("Resolution", "$width x $height", mono = true)
                    }
                    val dur = formatDuration(durationMs)
                    if (dur.isNotEmpty()) {
                        DetailRow("Duration", dur, mono = true)
                    }
                    DetailRow(
                        if (target is PreviewTarget.Local) "Captured" else "Drive date (sort order)",
                        formatDateTime(modifiedEpoch)
                    )
                    when (target) {
                        is PreviewTarget.Local -> DetailRow("URI", target.item.contentUri)
                        is PreviewTarget.Drive -> DetailRow("Drive File ID", target.item.id)
                    }
                }
            }

            if (wideLayout) {
                Row(modifier = Modifier.fillMaxSize()) {
                    stageContent(Modifier.weight(1f).fillMaxHeight())
                    if (infoOpen) {
                        detailsPanel(Modifier.width(260.dp).fillMaxHeight())
                    }
                }
            } else {
                Column(modifier = Modifier.fillMaxSize()) {
                    stageContent(Modifier.weight(1f).fillMaxWidth())
                    if (infoOpen) {
                        detailsPanel(Modifier.fillMaxWidth().height(210.dp))
                    }
                }
            }
        }
    }
}

@Composable
private fun DetailRow(label: String, value: String, mono: Boolean = false) {
    Column {
        Text(text = label, color = StudioColors.TextSecondary, fontSize = 11.sp)
        Text(
            text = value,
            color = StudioColors.TextPrimary,
            fontSize = 12.sp,
            fontWeight = FontWeight.Medium,
            fontFamily = if (mono) FontFamily.Monospace else FontFamily.Default
        )
    }
}

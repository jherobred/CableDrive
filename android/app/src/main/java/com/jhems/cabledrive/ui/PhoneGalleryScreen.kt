package com.jhems.cabledrive.ui

import android.graphics.Bitmap
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.jhems.cabledrive.data.AuthStatus
import com.jhems.cabledrive.data.Destination
import com.jhems.cabledrive.data.LocalMediaItem
import com.jhems.cabledrive.data.MediaFilter
import com.jhems.cabledrive.data.MediaSortBy
import com.jhems.cabledrive.data.MediaType
import com.jhems.cabledrive.data.ThumbnailCache
import com.jhems.cabledrive.data.formatBytes
import com.jhems.cabledrive.data.formatDateHeading
import com.jhems.cabledrive.data.formatDuration
import com.jhems.cabledrive.data.getMediaDateKey
import com.jhems.cabledrive.data.getSpecialPhotoFormatBadge

@Composable
fun PhoneGalleryScreen(
    hasPermission: Boolean,
    items: List<LocalMediaItem>,
    scanning: Boolean,
    scanStatusText: String,
    selectedIds: Set<String>,
    mediaFilter: MediaFilter,
    activeAlbum: String?,
    searchQuery: String,
    sortBy: MediaSortBy,
    groupByDate: Boolean,
    deleteAfterUpload: Boolean,
    authStatus: AuthStatus,
    activeDestination: Destination?,
    thumbnailCache: ThumbnailCache,
    onRequestPermission: () -> Unit,
    onRescan: () -> Unit,
    onFilterChange: (MediaFilter) -> Unit,
    onAlbumChange: (String?) -> Unit,
    onSearchChange: (String) -> Unit,
    onSortChange: (MediaSortBy) -> Unit,
    onGroupByDateChange: (Boolean) -> Unit,
    onToggleSelect: (String) -> Unit,
    onToggleSelectDay: (List<String>) -> Unit,
    onSelectAll: (List<LocalMediaItem>) -> Unit,
    onClearSelection: () -> Unit,
    onDeleteAfterUploadChange: (Boolean) -> Unit,
    onOpenPreview: (LocalMediaItem, List<LocalMediaItem>) -> Unit,
    onStartUpload: (List<LocalMediaItem>) -> Unit,
    onRequireSetup: () -> Unit
) {
    var confirmMoveItems by remember { mutableStateOf<List<LocalMediaItem>?>(null) }

    if (!hasPermission) {
        Box(
            modifier = Modifier.fillMaxSize().padding(24.dp),
            contentAlignment = Alignment.Center
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(StudioColors.BgSurface, RoundedCornerShape(10.dp))
                    .border(1.dp, StudioColors.BorderSubtle, RoundedCornerShape(10.dp))
                    .padding(20.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                Text(
                    text = "Allow photo and video access",
                    color = StudioColors.TextPrimary,
                    fontSize = 16.sp,
                    fontWeight = FontWeight.SemiBold
                )
                Text(
                    text = "CableDrive scans your phone gallery locally to display photos, videos, and DNG/RAW files for direct Google Drive uploads.",
                    color = StudioColors.TextSecondary,
                    fontSize = 13.sp
                )
                Button(
                    onClick = onRequestPermission,
                    colors = ButtonDefaults.buttonColors(containerColor = StudioColors.AccentHover),
                    shape = RoundedCornerShape(8.dp)
                ) {
                    Text("Grant Media Access", color = Color.White, fontWeight = FontWeight.SemiBold)
                }
            }
        }
        return
    }

    val albums = remember(items) {
        items.groupingBy { it.album }.eachCount()
            .entries.sortedWith(compareByDescending<Map.Entry<String, Int>> { it.value }.thenBy { it.key })
    }

    val visibleItems = remember(items, mediaFilter, activeAlbum, searchQuery, sortBy) {
        val q = searchQuery.trim().lowercase()
        val filtered = items.filter { item ->
            (activeAlbum == null || item.album == activeAlbum) &&
                (mediaFilter == MediaFilter.ALL ||
                    (mediaFilter == MediaFilter.VIDEO && item.mediaType == MediaType.VIDEO) ||
                    (mediaFilter == MediaFilter.PHOTO && item.mediaType == MediaType.PHOTO)) &&
                (q.isEmpty() || item.filename.lowercase().contains(q))
        }
        when (sortBy) {
            MediaSortBy.NEWEST -> filtered.sortedWith(
                compareByDescending<LocalMediaItem> { it.modifiedEpoch }.thenBy { it.filename }
            )
            MediaSortBy.LARGEST -> filtered.sortedWith(
                compareByDescending<LocalMediaItem> { it.sizeBytes }.thenByDescending { it.modifiedEpoch }
            )
            MediaSortBy.NAME -> filtered.sortedBy { it.filename.lowercase() }
        }
    }

    val selectedItems = remember(items, selectedIds) {
        items.filter { it.id in selectedIds }
    }
    val selectedBytes = remember(selectedItems) { selectedItems.sumOf { it.sizeBytes } }

    Column(modifier = Modifier.fillMaxSize()) {
        // Controls Toolbar
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .background(StudioColors.BgSurface)
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                FilterPill("All", mediaFilter == MediaFilter.ALL) { onFilterChange(MediaFilter.ALL) }
                FilterPill("Videos", mediaFilter == MediaFilter.VIDEO) { onFilterChange(MediaFilter.VIDEO) }
                FilterPill("Photos", mediaFilter == MediaFilter.PHOTO) { onFilterChange(MediaFilter.PHOTO) }
                Spacer(Modifier.width(6.dp))
                FilterPill("Dates", groupByDate) { onGroupByDateChange(true) }
                FilterPill("Continuous", !groupByDate) { onGroupByDateChange(false) }
                Spacer(Modifier.width(6.dp))
                val nextSort = when (sortBy) {
                    MediaSortBy.NEWEST -> MediaSortBy.LARGEST
                    MediaSortBy.LARGEST -> MediaSortBy.NAME
                    MediaSortBy.NAME -> MediaSortBy.NEWEST
                }
                val sortLabel = when (sortBy) {
                    MediaSortBy.NEWEST -> "Sort: Newest"
                    MediaSortBy.LARGEST -> "Sort: Largest"
                    MediaSortBy.NAME -> "Sort: Name"
                }
                FilterPill(sortLabel, false) { onSortChange(nextSort) }
                FilterPill("Rescan", false) { onRescan() }
            }

            if (albums.isNotEmpty()) {
                Row(
                    modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    FilterPill("All Albums (${items.size})", activeAlbum == null) { onAlbumChange(null) }
                    for ((album, count) in albums.take(15)) {
                        FilterPill("$album ($count)", activeAlbum == album) {
                            onAlbumChange(if (activeAlbum == album) null else album)
                        }
                    }
                }
            }

            OutlinedTextField(
                value = searchQuery,
                onValueChange = onSearchChange,
                placeholder = { Text("Search filenames...", fontSize = 12.sp, color = StudioColors.TextSecondary) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth().height(48.dp),
                colors = OutlinedTextFieldDefaults.colors(
                    focusedBorderColor = StudioColors.Accent,
                    unfocusedBorderColor = StudioColors.BorderSubtle,
                    focusedContainerColor = StudioColors.BgCanvas,
                    unfocusedContainerColor = StudioColors.BgCanvas,
                    focusedTextColor = StudioColors.TextPrimary,
                    unfocusedTextColor = StudioColors.TextPrimary
                )
            )
        }

        if (scanning) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(StudioColors.BgElevated)
                    .padding(horizontal = 12.dp, vertical = 6.dp)
            ) {
                Text(scanStatusText, color = StudioColors.TextPrimary, fontSize = 11.sp)
                Spacer(Modifier.height(4.dp))
                LinearProgressIndicator(
                    modifier = Modifier.fillMaxWidth().height(3.dp),
                    color = StudioColors.Accent,
                    trackColor = StudioColors.BorderSubtle
                )
            }
        }

        // Virtualized Media Grid
        if (!scanning && visibleItems.isEmpty()) {
            Box(modifier = Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                Text(
                    text = if (items.isEmpty()) "No photos or videos found on this phone." else "No media matches your filter.",
                    color = StudioColors.TextSecondary,
                    fontSize = 13.sp
                )
            }
        } else {
            val grouped = remember(visibleItems, groupByDate) {
                if (!groupByDate) emptyList()
                else visibleItems.groupBy { getMediaDateKey(it.modifiedEpoch) }
                    .entries.map { (_, list) ->
                        formatDateHeading(list.first().modifiedEpoch) to list
                    }
            }

            LazyVerticalGrid(
                columns = GridCells.Adaptive(minSize = 108.dp),
                modifier = Modifier.weight(1f).fillMaxWidth(),
                contentPadding = PaddingValues(8.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                if (!groupByDate) {
                    items(visibleItems, key = { it.id }) { item ->
                        LocalMediaTile(
                            item = item,
                            selected = item.id in selectedIds,
                            thumbnailCache = thumbnailCache,
                            onSelect = { onToggleSelect(item.id) },
                            onPreview = { onOpenPreview(item, visibleItems) }
                        )
                    }
                } else {
                    for ((label, dayItems) in grouped) {
                        val dayIds = dayItems.map { it.id }
                        val allDaySelected = dayIds.isNotEmpty() && dayIds.all { it in selectedIds }
                        item(key = "hdr:$label", span = { GridItemSpan(maxLineSpan) }) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(top = 8.dp, bottom = 4.dp, start = 4.dp, end = 4.dp),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Text(
                                    text = "$label (${dayItems.size})",
                                    color = StudioColors.TextPrimary,
                                    fontSize = 12.sp,
                                    fontWeight = FontWeight.SemiBold
                                )
                                Text(
                                    text = if (allDaySelected) "Deselect day" else "Select day",
                                    color = StudioColors.Accent,
                                    fontSize = 11.sp,
                                    fontWeight = FontWeight.Medium,
                                    modifier = Modifier.clickable { onToggleSelectDay(dayIds) }
                                )
                            }
                        }
                        items(dayItems, key = { it.id }) { item ->
                            LocalMediaTile(
                                item = item,
                                selected = item.id in selectedIds,
                                thumbnailCache = thumbnailCache,
                                onSelect = { onToggleSelect(item.id) },
                                onPreview = { onOpenPreview(item, visibleItems) }
                            )
                        }
                    }
                }
            }
        }

        // Sticky Upload Action Dock
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .background(StudioColors.BgSurface)
                .border(1.dp, StudioColors.BorderSubtle)
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.clickable { onDeleteAfterUploadChange(!deleteAfterUpload) }
                ) {
                    Checkbox(
                        checked = deleteAfterUpload,
                        onCheckedChange = onDeleteAfterUploadChange,
                        modifier = Modifier.size(20.dp),
                        colors = CheckboxDefaults.colors(
                            checkedColor = StudioColors.StatusWarn,
                            uncheckedColor = StudioColors.TextSecondary
                        )
                    )
                    Spacer(Modifier.width(6.dp))
                    Text(
                        text = "Remove from phone after upload",
                        color = if (deleteAfterUpload) StudioColors.StatusWarn else StudioColors.TextSecondary,
                        fontSize = 11.sp,
                        fontWeight = if (deleteAfterUpload) FontWeight.SemiBold else FontWeight.Normal
                    )
                }

                Text(
                    text = activeDestination?.displayName ?: "No Drive folder",
                    color = if (activeDestination != null) StudioColors.Accent else StudioColors.StatusWarn,
                    fontSize = 11.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.clickable { onRequireSetup() }
                )
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                if (selectedItems.isNotEmpty()) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(
                            text = "${selectedItems.size} (${formatBytes(selectedBytes)})",
                            color = StudioColors.TextPrimary,
                            fontSize = 12.sp,
                            fontFamily = FontFamily.Monospace
                        )
                        OutlinedButton(
                            onClick = onClearSelection,
                            contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp),
                            shape = RoundedCornerShape(6.dp)
                        ) {
                            Text("Clear", fontSize = 11.sp, color = StudioColors.TextSecondary)
                        }
                    }
                } else {
                    OutlinedButton(
                        onClick = { onSelectAll(visibleItems) },
                        enabled = visibleItems.isNotEmpty(),
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                        shape = RoundedCornerShape(6.dp)
                    ) {
                        Text("Select All (${visibleItems.size})", fontSize = 11.sp, color = StudioColors.TextPrimary)
                    }
                }

                val uploadTargets = if (selectedItems.isNotEmpty()) selectedItems else visibleItems
                val canUpload = uploadTargets.isNotEmpty()
                val uploadLabel = when {
                    selectedItems.isNotEmpty() && deleteAfterUpload -> "Upload & Remove (${selectedItems.size})"
                    selectedItems.isNotEmpty() -> "Upload (${selectedItems.size})"
                    deleteAfterUpload -> "Upload & Remove All (${visibleItems.size})"
                    else -> "Upload All (${visibleItems.size})"
                }
                Button(
                    enabled = canUpload,
                    onClick = {
                        if (!authStatus.signedIn || activeDestination == null) {
                            onRequireSetup()
                        } else if (deleteAfterUpload) {
                            confirmMoveItems = uploadTargets
                        } else {
                            onStartUpload(uploadTargets)
                        }
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = StudioColors.AccentHover),
                    shape = RoundedCornerShape(8.dp),
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp)
                ) {
                    Text(uploadLabel, color = Color.White, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                }
            }
        }
    }

    val pendingMove = confirmMoveItems
    if (pendingMove != null) {
        val totalSize = pendingMove.sumOf { it.sizeBytes }
        AlertDialog(
            onDismissRequest = { confirmMoveItems = null },
            containerColor = StudioColors.BgSurface,
            title = {
                Text(
                    "Remove files from phone after upload?",
                    color = StudioColors.TextPrimary,
                    fontSize = 16.sp,
                    fontWeight = FontWeight.SemiBold
                )
            },
            text = {
                Text(
                    "${pendingMove.size} files (${formatBytes(totalSize)}) will upload to ${activeDestination?.displayName ?: "Google Drive"}. Phone files are only deleted after Google Drive confirms the upload and exact file size.",
                    color = StudioColors.TextSecondary,
                    fontSize = 13.sp
                )
            },
            dismissButton = {
                TextButton(onClick = { confirmMoveItems = null }) {
                    Text("Cancel", color = StudioColors.TextSecondary)
                }
            },
            confirmButton = {
                Button(
                    onClick = {
                        val batch = pendingMove
                        confirmMoveItems = null
                        onStartUpload(batch)
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = StudioColors.AccentHover)
                ) {
                    Text("Upload & Remove", color = Color.White)
                }
            }
        )
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun LocalMediaTile(
    item: LocalMediaItem,
    selected: Boolean,
    thumbnailCache: ThumbnailCache,
    onSelect: () -> Unit,
    onPreview: () -> Unit
) {
    var bmp by remember(item.id) { mutableStateOf<Bitmap?>(null) }
    LaunchedEffect(item.id) {
        bmp = thumbnailCache.getLocalThumbnail(item)
    }

    val badge = remember(item.filename, item.mediaType) {
        getSpecialPhotoFormatBadge(item.mediaType, item.filename)
    }

    Box(
        modifier = Modifier
            .aspectRatio(1f)
            .clip(RoundedCornerShape(6.dp))
            .background(StudioColors.BgSurface)
            .border(
                width = if (selected) 2.dp else 1.dp,
                color = if (selected) StudioColors.Accent else StudioColors.BorderSubtle,
                shape = RoundedCornerShape(6.dp)
            )
            .combinedClickable(
                onClick = onSelect,
                onLongClick = onPreview
            )
    ) {
        val loaded = bmp
        if (loaded != null) {
            Image(
                bitmap = loaded.asImageBitmap(),
                contentDescription = item.filename,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize()
            )
        } else {
            Box(modifier = Modifier.fillMaxSize().padding(6.dp), contentAlignment = Alignment.Center) {
                Text(
                    text = item.filename,
                    color = StudioColors.TextSecondary,
                    fontSize = 10.sp,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }

        // Top-left selection badge
        Box(
            modifier = Modifier
                .align(Alignment.TopStart)
                .padding(5.dp)
                .size(20.dp)
                .clip(RoundedCornerShape(4.dp))
                .background(if (selected) StudioColors.AccentHover else StudioColors.BgCanvas.copy(alpha = 0.85f))
                .border(1.dp, if (selected) StudioColors.Accent else StudioColors.TextSecondary, RoundedCornerShape(4.dp)),
            contentAlignment = Alignment.Center
        ) {
            if (selected) {
                Icon(CableIcons.Check, contentDescription = null, tint = Color.White, modifier = Modifier.size(14.dp))
            }
        }

        // Top-right preview button
        Box(
            modifier = Modifier
                .align(Alignment.TopEnd)
                .padding(5.dp)
                .size(24.dp)
                .clip(RoundedCornerShape(4.dp))
                .background(StudioColors.BgCanvas.copy(alpha = 0.85f))
                .border(1.dp, StudioColors.BorderSubtle, RoundedCornerShape(4.dp))
                .clickable(onClick = onPreview),
            contentAlignment = Alignment.Center
        ) {
            Icon(CableIcons.Expand, contentDescription = "Preview ${item.filename}", tint = StudioColors.TextPrimary, modifier = Modifier.size(14.dp))
        }

        if (badge != null) {
            Text(
                text = badge,
                color = StudioColors.TextPrimary,
                fontSize = 9.sp,
                fontWeight = FontWeight.Bold,
                modifier = Modifier
                    .align(Alignment.BottomStart)
                    .padding(5.dp)
                    .background(StudioColors.BgCanvas.copy(alpha = 0.88f), RoundedCornerShape(4.dp))
                    .padding(horizontal = 4.dp, vertical = 2.dp)
            )
        }

        if (item.mediaType == MediaType.VIDEO) {
            Row(
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .background(StudioColors.BgCanvas.copy(alpha = 0.86f))
                    .padding(horizontal = 5.dp, vertical = 3.dp),
                horizontalArrangement = Arrangement.SpaceBetween
            ) {
                Text(
                    text = formatDuration(item.durationMs).ifEmpty { "VIDEO" },
                    color = StudioColors.TextPrimary,
                    fontSize = 10.sp,
                    fontFamily = FontFamily.Monospace
                )
                Text(
                    text = formatBytes(item.sizeBytes),
                    color = StudioColors.TextSecondary,
                    fontSize = 10.sp,
                    fontFamily = FontFamily.Monospace
                )
            }
        }
    }
}

@Composable
fun FilterPill(label: String, active: Boolean, onClick: () -> Unit) {
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(6.dp))
            .background(if (active) StudioColors.AccentHover else StudioColors.BgElevated)
            .border(1.dp, if (active) StudioColors.Accent else StudioColors.BorderSubtle, RoundedCornerShape(6.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 6.dp)
    ) {
        Text(
            text = label,
            color = if (active) Color.White else StudioColors.TextSecondary,
            fontSize = 11.sp,
            fontWeight = FontWeight.Medium
        )
    }
}

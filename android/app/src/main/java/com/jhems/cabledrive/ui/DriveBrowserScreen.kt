package com.jhems.cabledrive.ui

import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.jhems.cabledrive.data.AuthStatus
import com.jhems.cabledrive.data.Destination
import com.jhems.cabledrive.data.DriveMediaItem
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
fun DriveBrowserScreen(
    authStatus: AuthStatus,
    destinations: List<Destination>,
    activeDestination: Destination?,
    items: List<DriveMediaItem>,
    loading: Boolean,
    loadingMore: Boolean,
    hasMore: Boolean,
    error: String?,
    mediaFilter: MediaFilter,
    searchQuery: String,
    sortBy: MediaSortBy,
    groupByDate: Boolean,
    thumbnailCache: ThumbnailCache,
    onSelectDestination: (String) -> Unit,
    onFilterChange: (MediaFilter) -> Unit,
    onSearchChange: (String) -> Unit,
    onSortChange: (MediaSortBy) -> Unit,
    onGroupByDateChange: (Boolean) -> Unit,
    onRefresh: () -> Unit,
    onLoadMore: () -> Unit,
    onOpenPreview: (DriveMediaItem, List<DriveMediaItem>) -> Unit,
    onGoToTargets: () -> Unit
) {
    val context = LocalContext.current

    if (!authStatus.signedIn) {
        Box(modifier = Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(StudioColors.BgSurface, RoundedCornerShape(10.dp))
                    .border(1.dp, StudioColors.BorderSubtle, RoundedCornerShape(10.dp))
                    .padding(20.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Text("Connect Google Drive", color = StudioColors.TextPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                Text("Sign in under Targets to browse uploaded photos and stream videos directly inside CableDrive.", color = StudioColors.TextSecondary, fontSize = 13.sp)
                Button(onClick = onGoToTargets, colors = ButtonDefaults.buttonColors(containerColor = StudioColors.AccentHover)) {
                    Text("Open Account Setup", color = Color.White)
                }
            }
        }
        return
    }

    if (activeDestination == null) {
        Box(modifier = Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(StudioColors.BgSurface, RoundedCornerShape(10.dp))
                    .border(1.dp, StudioColors.BorderSubtle, RoundedCornerShape(10.dp))
                    .padding(20.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Text("Select a Google Drive folder", color = StudioColors.TextPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                Text("Paste a Google Drive folder link in the Targets tab to browse its media here.", color = StudioColors.TextSecondary, fontSize = 13.sp)
                Button(onClick = onGoToTargets, colors = ButtonDefaults.buttonColors(containerColor = StudioColors.AccentHover)) {
                    Text("Add Drive Folder", color = Color.White)
                }
            }
        }
        return
    }

    val visibleItems = remember(items, mediaFilter, searchQuery, sortBy) {
        val q = searchQuery.trim().lowercase()
        val filtered = items.filter { item ->
            (mediaFilter == MediaFilter.ALL ||
                (mediaFilter == MediaFilter.VIDEO && item.mediaType == MediaType.VIDEO) ||
                (mediaFilter == MediaFilter.PHOTO && item.mediaType == MediaType.PHOTO)) &&
                (q.isEmpty() || item.filename.lowercase().contains(q))
        }
        when (sortBy) {
            MediaSortBy.NEWEST -> filtered.sortedWith(
                compareByDescending<DriveMediaItem> { it.modifiedEpoch }.thenBy { it.filename }
            )
            MediaSortBy.LARGEST -> filtered.sortedWith(
                compareByDescending<DriveMediaItem> { it.sizeBytes }.thenByDescending { it.modifiedEpoch }
            )
            MediaSortBy.NAME -> filtered.sortedBy { it.filename.lowercase() }
        }
    }

    Column(modifier = Modifier.fillMaxSize()) {
        // Folder selector + actions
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
                for (dest in destinations) {
                    FilterPill(dest.displayName, dest.id == activeDestination.id) {
                        onSelectDestination(dest.id)
                    }
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                FilterPill("All (${items.size}${if (hasMore) "+" else ""})", mediaFilter == MediaFilter.ALL) {
                    onFilterChange(MediaFilter.ALL)
                }
                FilterPill("Videos", mediaFilter == MediaFilter.VIDEO) { onFilterChange(MediaFilter.VIDEO) }
                FilterPill("Photos", mediaFilter == MediaFilter.PHOTO) { onFilterChange(MediaFilter.PHOTO) }
                Spacer(Modifier.width(4.dp))
                FilterPill("Dates", groupByDate) { onGroupByDateChange(true) }
                FilterPill("Continuous", !groupByDate) { onGroupByDateChange(false) }
                Spacer(Modifier.width(4.dp))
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
                FilterPill("Refresh", false) { onRefresh() }
                FilterPill("Open Web", false) {
                    runCatching {
                        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(activeDestination.url)))
                    }
                }
            }

            OutlinedTextField(
                value = searchQuery,
                onValueChange = onSearchChange,
                placeholder = { Text("Search Drive folder...", fontSize = 12.sp, color = StudioColors.TextSecondary) },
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

        if (loading) {
            LinearProgressIndicator(
                modifier = Modifier.fillMaxWidth().height(3.dp),
                color = StudioColors.Accent,
                trackColor = StudioColors.BorderSubtle
            )
        }

        if (error != null) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(StudioColors.BgElevated)
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(error, color = StudioColors.StatusError, fontSize = 12.sp, modifier = Modifier.weight(1f))
                OutlinedButton(onClick = onRefresh) { Text("Retry", fontSize = 11.sp, color = StudioColors.TextPrimary) }
            }
        }

        if (!loading && visibleItems.isEmpty()) {
            Box(modifier = Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                Text(
                    text = if (items.isEmpty()) "No photos or videos in ${activeDestination.displayName} yet." else "No Drive items match your filter.",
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

            val gridState = rememberLazyGridState()
            val shouldLoadMore by remember(hasMore, loadingMore, error) {
                derivedStateOf {
                    if (!hasMore || loadingMore || error != null) return@derivedStateOf false
                    val layoutInfo = gridState.layoutInfo
                    val totalCount = layoutInfo.totalItemsCount
                    val lastVisible = layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: -1
                    totalCount > 0 && lastVisible >= totalCount - 6
                }
            }
            LaunchedEffect(shouldLoadMore) {
                if (shouldLoadMore) {
                    onLoadMore()
                }
            }

            LazyVerticalGrid(
                state = gridState,
                columns = GridCells.Adaptive(minSize = 108.dp),
                modifier = Modifier.weight(1f).fillMaxWidth(),
                contentPadding = PaddingValues(8.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                if (!groupByDate) {
                    items(visibleItems, key = { it.id }) { item ->
                        DriveMediaTile(
                            item = item,
                            thumbnailCache = thumbnailCache,
                            onClick = { onOpenPreview(item, visibleItems) }
                        )
                    }
                } else {
                    for ((label, dayItems) in grouped) {
                        item(key = "drive-hdr:$label", span = { GridItemSpan(maxLineSpan) }) {
                            Text(
                                text = "$label (${dayItems.size})",
                                color = StudioColors.TextPrimary,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.padding(top = 8.dp, bottom = 4.dp, start = 4.dp)
                            )
                        }
                        items(dayItems, key = { it.id }) { item ->
                            DriveMediaTile(
                                item = item,
                                thumbnailCache = thumbnailCache,
                                onClick = { onOpenPreview(item, visibleItems) }
                            )
                        }
                    }
                }

                if (loadingMore) {
                    item(key = "loading-more", span = { GridItemSpan(maxLineSpan) }) {
                        Box(
                            modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp),
                            contentAlignment = Alignment.Center
                        ) {
                            Text("Loading more...", color = StudioColors.TextSecondary, fontSize = 12.sp)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun DriveMediaTile(
    item: DriveMediaItem,
    thumbnailCache: ThumbnailCache,
    onClick: () -> Unit
) {
    var bmp by remember(item.id) { mutableStateOf<Bitmap?>(null) }
    LaunchedEffect(item.id) {
        bmp = thumbnailCache.getDriveThumbnail(item)
    }

    val badge = remember(item.filename, item.mediaType) {
        getSpecialPhotoFormatBadge(item.mediaType, item.filename)
    }

    Box(
        modifier = Modifier
            .aspectRatio(1f)
            .clip(RoundedCornerShape(6.dp))
            .background(StudioColors.BgSurface)
            .border(1.dp, StudioColors.BorderSubtle, RoundedCornerShape(6.dp))
            .clickable(onClick = onClick)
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

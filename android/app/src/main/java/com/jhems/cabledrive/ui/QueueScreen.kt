package com.jhems.cabledrive.ui

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.jhems.cabledrive.data.TransferSpeedEntry
import com.jhems.cabledrive.data.TransferState
import com.jhems.cabledrive.data.TransferTask
import com.jhems.cabledrive.data.formatBytes
import com.jhems.cabledrive.data.formatDateTime
import com.jhems.cabledrive.data.formatEta
import com.jhems.cabledrive.data.formatSpeed

private enum class QueueTab { QUEUE, CANCELLED }
private enum class QueueStatusFilter { ALL, ACTIVE, PAUSED, FAILED, DONE }

@Composable
fun QueueScreen(
    transfers: List<TransferTask>,
    speeds: Map<String, TransferSpeedEntry>,
    pendingDeleteUris: List<String>,
    onPause: (String) -> Unit,
    onResume: (String) -> Unit,
    onRetry: (String) -> Unit,
    onCancel: (String) -> Unit,
    onPauseAll: () -> Unit,
    onResumeAll: () -> Unit,
    onRetryAllFailed: () -> Unit,
    onCancelAll: () -> Unit,
    onClearFinished: () -> Unit,
    onClearCancelled: () -> Unit,
    onConfirmBatchPhoneDelete: (List<String>) -> Unit
) {
    val context = LocalContext.current
    var activeTab by remember { mutableStateOf(QueueTab.QUEUE) }
    var statusFilter by remember { mutableStateOf(QueueStatusFilter.ALL) }
    var confirmCancelAll by remember { mutableStateOf(false) }

    val queueList = remember(transfers) { transfers.filter { it.state != TransferState.CANCELLED } }
    val cancelledList = remember(transfers) { transfers.filter { it.state == TransferState.CANCELLED } }

    val activeCount = remember(queueList) { queueList.count { it.state.isActive } }
    val pausedCount = remember(queueList) { queueList.count { it.state == TransferState.PAUSED } }
    val failedCount = remember(queueList) { queueList.count { it.state == TransferState.FAILED } }
    val doneCount = remember(queueList) {
        queueList.count { it.state == TransferState.COMPLETED || it.state == TransferState.SKIPPED }
    }
    val pausableCount = remember(queueList) { queueList.count { it.state.isPausable } }
    val cancellableCount = remember(queueList) { queueList.count { it.state.isBulkCancellable } }
    val finishedCount = remember(transfers) { transfers.count { it.state.isFinished } }

    val filteredQueue = remember(queueList, statusFilter) {
        when (statusFilter) {
            QueueStatusFilter.ALL -> queueList
            QueueStatusFilter.ACTIVE -> queueList.filter { it.state.isActive }
            QueueStatusFilter.PAUSED -> queueList.filter { it.state == TransferState.PAUSED }
            QueueStatusFilter.FAILED -> queueList.filter { it.state == TransferState.FAILED }
            QueueStatusFilter.DONE -> queueList.filter {
                it.state == TransferState.COMPLETED || it.state == TransferState.SKIPPED
            }
        }
    }

    val totalBytes = remember(queueList) { queueList.sumOf { it.totalBytes } }
    val uploadedBytes = remember(queueList) {
        queueList.sumOf { t ->
            if (t.state == TransferState.COMPLETED || t.state == TransferState.SKIPPED) t.totalBytes
            else t.bytesUploaded.coerceAtMost(t.totalBytes)
        }
    }
    val overallProgress = if (totalBytes > 0L) (uploadedBytes.toFloat() / totalBytes.toFloat()).coerceIn(0f, 1f) else 0f
    val aggSpeed = remember(queueList, speeds) {
        queueList.filter { it.state == TransferState.UPLOADING }
            .sumOf { speeds[it.id]?.speedBps ?: 0L }
    }

    Column(modifier = Modifier.fillMaxSize()) {
        // Verified Move Mode batch delete confirmation banner (Android 11+ Scoped Storage)
        if (pendingDeleteUris.isNotEmpty()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(StudioColors.BgElevated)
                    .border(1.dp, StudioColors.StatusWarn)
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = "${pendingDeleteUris.size} uploaded files verified in Drive and ready to remove from phone.",
                    color = StudioColors.TextPrimary,
                    fontSize = 12.sp,
                    modifier = Modifier.weight(1f).padding(end = 8.dp)
                )
                Button(
                    onClick = { onConfirmBatchPhoneDelete(pendingDeleteUris) },
                    colors = ButtonDefaults.buttonColors(containerColor = StudioColors.StatusWarn),
                    shape = RoundedCornerShape(6.dp),
                    contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp)
                ) {
                    Text("Remove (${pendingDeleteUris.size})", color = StudioColors.BgCanvas, fontSize = 11.sp, fontWeight = FontWeight.Bold)
                }
            }
        }

        // Top Tabs + Bulk Controls
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .background(StudioColors.BgSurface)
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    FilterPill("Queue (${queueList.size})", activeTab == QueueTab.QUEUE) {
                        activeTab = QueueTab.QUEUE
                    }
                    FilterPill("Cancelled Log (${cancelledList.size})", activeTab == QueueTab.CANCELLED) {
                        activeTab = QueueTab.CANCELLED
                    }
                }
                if (activeTab == QueueTab.QUEUE && queueList.isNotEmpty()) {
                    val speedText = if (aggSpeed > 0L) "  ${formatSpeed(aggSpeed)}" else ""
                    Text(
                        text = "$doneCount/${queueList.size}$speedText",
                        color = StudioColors.TextSecondary,
                        fontSize = 11.sp,
                        fontFamily = FontFamily.Monospace
                    )
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                OutlinedButton(
                    enabled = pausableCount > 0,
                    onClick = { confirmCancelAll = false; onPauseAll() },
                    contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                    shape = RoundedCornerShape(6.dp)
                ) { Text("Pause All", fontSize = 11.sp, color = StudioColors.TextPrimary) }

                OutlinedButton(
                    enabled = pausedCount > 0,
                    onClick = { confirmCancelAll = false; onResumeAll() },
                    contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                    shape = RoundedCornerShape(6.dp)
                ) { Text("Resume All", fontSize = 11.sp, color = StudioColors.TextPrimary) }

                if (failedCount > 0) {
                    Button(
                        onClick = { confirmCancelAll = false; onRetryAllFailed() },
                        colors = ButtonDefaults.buttonColors(containerColor = StudioColors.AccentHover),
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                        shape = RoundedCornerShape(6.dp)
                    ) { Text("Retry Failed ($failedCount)", fontSize = 11.sp, color = Color.White) }
                }

                if (confirmCancelAll && cancellableCount > 0) {
                    Button(
                        onClick = { confirmCancelAll = false; onCancelAll() },
                        colors = ButtonDefaults.buttonColors(containerColor = StudioColors.StatusError),
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                        shape = RoundedCornerShape(6.dp)
                    ) { Text("Confirm Cancel All ($cancellableCount)", fontSize = 11.sp, color = Color.White) }
                    OutlinedButton(
                        onClick = { confirmCancelAll = false },
                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp),
                        shape = RoundedCornerShape(6.dp)
                    ) { Text("Keep", fontSize = 11.sp, color = StudioColors.TextSecondary) }
                } else {
                    OutlinedButton(
                        enabled = cancellableCount > 0,
                        onClick = { confirmCancelAll = true },
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                        shape = RoundedCornerShape(6.dp)
                    ) { Text("Cancel All", fontSize = 11.sp, color = StudioColors.StatusError) }
                }

                if (activeTab == QueueTab.CANCELLED) {
                    OutlinedButton(
                        enabled = cancelledList.isNotEmpty(),
                        onClick = onClearCancelled,
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                        shape = RoundedCornerShape(6.dp)
                    ) { Text("Clear Cancelled", fontSize = 11.sp, color = StudioColors.TextSecondary) }
                } else {
                    OutlinedButton(
                        enabled = finishedCount > 0,
                        onClick = onClearFinished,
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                        shape = RoundedCornerShape(6.dp)
                    ) { Text("Clear Finished", fontSize = 11.sp, color = StudioColors.TextSecondary) }
                }
            }

            if (activeTab == QueueTab.QUEUE && queueList.isNotEmpty()) {
                Row(
                    modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    FilterPill("All (${queueList.size})", statusFilter == QueueStatusFilter.ALL) { statusFilter = QueueStatusFilter.ALL }
                    FilterPill("Active ($activeCount)", statusFilter == QueueStatusFilter.ACTIVE) { statusFilter = QueueStatusFilter.ACTIVE }
                    FilterPill("Paused ($pausedCount)", statusFilter == QueueStatusFilter.PAUSED) { statusFilter = QueueStatusFilter.PAUSED }
                    FilterPill("Failed ($failedCount)", statusFilter == QueueStatusFilter.FAILED) { statusFilter = QueueStatusFilter.FAILED }
                    FilterPill("Done ($doneCount)", statusFilter == QueueStatusFilter.DONE) { statusFilter = QueueStatusFilter.DONE }
                }
            }
        }

        if (activeTab == QueueTab.QUEUE && queueList.isNotEmpty()) {
            LinearProgressIndicator(
                progress = { overallProgress },
                modifier = Modifier.fillMaxWidth().height(3.dp),
                color = StudioColors.Accent,
                trackColor = StudioColors.BorderSubtle
            )
        }

        // Virtualized Transfer List
        if (activeTab == QueueTab.CANCELLED) {
            if (cancelledList.isEmpty()) {
                Box(modifier = Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                    Text("No cancelled transfers.", color = StudioColors.TextSecondary, fontSize = 13.sp)
                }
            } else {
                LazyColumn(
                    modifier = Modifier.weight(1f).fillMaxWidth(),
                    contentPadding = PaddingValues(10.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    items(cancelledList, key = { it.id }) { task ->
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(StudioColors.BgElevated, RoundedCornerShape(6.dp))
                                .border(1.dp, StudioColors.BorderSubtle, RoundedCornerShape(6.dp))
                                .padding(10.dp)
                        ) {
                            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                                Text(
                                    text = task.filename,
                                    color = StudioColors.TextPrimary,
                                    fontSize = 12.sp,
                                    fontWeight = FontWeight.Medium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f)
                                )
                                Text("Cancelled", color = StudioColors.TextSecondary, fontSize = 11.sp)
                            }
                            Text(
                                text = "to ${task.destinationName}  ${formatBytes(task.bytesUploaded)} / ${formatBytes(task.totalBytes)}  ${formatDateTime(task.updatedAt)}",
                                color = StudioColors.TextSecondary,
                                fontSize = 11.sp
                            )
                        }
                    }
                }
            }
        } else if (filteredQueue.isEmpty()) {
            Box(modifier = Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                Text(
                    text = if (queueList.isEmpty()) "No uploads queued yet." else "No transfers match this filter.",
                    color = StudioColors.TextSecondary,
                    fontSize = 13.sp
                )
            }
        } else {
            LazyColumn(
                modifier = Modifier.weight(1f).fillMaxWidth(),
                contentPadding = PaddingValues(10.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                items(filteredQueue, key = { it.id }) { task ->
                    val pct = if (task.totalBytes > 0L) {
                        (task.bytesUploaded.toFloat() / task.totalBytes.toFloat()).coerceIn(0f, 1f)
                    } else if (task.state == TransferState.COMPLETED || task.state == TransferState.SKIPPED) 1f else 0f
                    val speed = speeds[task.id]
                    val stateColor = when (task.state) {
                        TransferState.COMPLETED -> StudioColors.StatusOk
                        TransferState.FAILED -> StudioColors.StatusError
                        TransferState.PAUSED -> StudioColors.StatusWarn
                        TransferState.UPLOADING, TransferState.VERIFYING -> StudioColors.Accent
                        else -> StudioColors.TextSecondary
                    }

                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(StudioColors.BgElevated, RoundedCornerShape(6.dp))
                            .border(1.dp, StudioColors.BorderSubtle, RoundedCornerShape(6.dp))
                            .padding(10.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
                                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                    Text(
                                        text = task.filename,
                                        color = StudioColors.TextPrimary,
                                        fontSize = 12.sp,
                                        fontWeight = FontWeight.Medium,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.weight(1f, fill = false)
                                    )
                                    if (task.deleteAfterUpload) {
                                        Text(
                                            text = "Move",
                                            color = StudioColors.StatusWarn,
                                            fontSize = 10.sp,
                                            fontWeight = FontWeight.SemiBold,
                                            modifier = Modifier
                                                .border(1.dp, StudioColors.StatusWarn, RoundedCornerShape(4.dp))
                                                .padding(horizontal = 4.dp, vertical = 1.dp)
                                        )
                                    }
                                }
                                Text(
                                    text = "to ${task.destinationName}  ${task.state.name.lowercase().replaceFirstChar { it.uppercase() }}",
                                    color = stateColor,
                                    fontSize = 11.sp
                                )
                            }

                            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                if (task.state.isPausable) {
                                    OutlinedButton(
                                        onClick = { onPause(task.id) },
                                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                                        shape = RoundedCornerShape(5.dp)
                                    ) { Text("Pause", fontSize = 11.sp, color = StudioColors.TextPrimary) }
                                }
                                if (task.state == TransferState.PAUSED) {
                                    Button(
                                        onClick = { onResume(task.id) },
                                        colors = ButtonDefaults.buttonColors(containerColor = StudioColors.AccentHover),
                                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                                        shape = RoundedCornerShape(5.dp)
                                    ) { Text("Resume", fontSize = 11.sp, color = Color.White) }
                                }
                                if (task.state == TransferState.FAILED) {
                                    Button(
                                        onClick = { onRetry(task.id) },
                                        colors = ButtonDefaults.buttonColors(containerColor = StudioColors.AccentHover),
                                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                                        shape = RoundedCornerShape(5.dp)
                                    ) { Text("Retry", fontSize = 11.sp, color = Color.White) }
                                }
                                if (task.state.isCancellable) {
                                    OutlinedButton(
                                        onClick = { onCancel(task.id) },
                                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                                        shape = RoundedCornerShape(5.dp)
                                    ) { Text("Cancel", fontSize = 11.sp, color = StudioColors.StatusError) }
                                }
                                if ((task.state == TransferState.COMPLETED || task.state == TransferState.SKIPPED) &&
                                    !task.driveFileId.isNullOrBlank()
                                ) {
                                    OutlinedButton(
                                        onClick = {
                                            runCatching {
                                                context.startActivity(
                                                    Intent(
                                                        Intent.ACTION_VIEW,
                                                        Uri.parse("https://drive.google.com/file/d/${task.driveFileId}/view")
                                                    )
                                                )
                                            }
                                        },
                                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                                        shape = RoundedCornerShape(5.dp)
                                    ) { Text("Open", fontSize = 11.sp, color = StudioColors.TextPrimary) }
                                }
                            }
                        }

                        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            Text(
                                text = "${formatBytes(task.bytesUploaded)} / ${formatBytes(task.totalBytes)}",
                                color = StudioColors.TextSecondary,
                                fontSize = 11.sp,
                                fontFamily = FontFamily.Monospace
                            )
                            Text(
                                text = "${(pct * 100).toInt()}%",
                                color = StudioColors.TextPrimary,
                                fontSize = 11.sp,
                                fontFamily = FontFamily.Monospace
                            )
                            if (task.state == TransferState.UPLOADING && speed != null && speed.speedBps > 0L) {
                                Text(
                                    text = "${formatSpeed(speed.speedBps)} ${formatEta(speed.etaSeconds)}".trim(),
                                    color = StudioColors.Accent,
                                    fontSize = 11.sp,
                                    fontFamily = FontFamily.Monospace
                                )
                            }
                        }

                        LinearProgressIndicator(
                            progress = { pct },
                            modifier = Modifier.fillMaxWidth().height(4.dp),
                            color = stateColor,
                            trackColor = StudioColors.BorderSubtle
                        )

                        if (!task.errorMessage.isNullOrBlank()) {
                            Text(
                                text = task.errorMessage,
                                color = if (task.state == TransferState.FAILED) StudioColors.StatusError else StudioColors.StatusWarn,
                                fontSize = 11.sp
                            )
                        }
                    }
                }
            }
        }
    }
}

package com.jhems.cabledrive.transfer

import android.content.Context
import android.net.Uri
import android.os.Build
import com.jhems.cabledrive.data.CableDriveDb
import com.jhems.cabledrive.data.Destination
import com.jhems.cabledrive.data.DriveApiClient
import com.jhems.cabledrive.data.LocalMediaItem
import com.jhems.cabledrive.data.TransferSpeedEntry
import com.jhems.cabledrive.data.TransferState
import com.jhems.cabledrive.data.TransferTask
import com.jhems.cabledrive.data.UploadControl
import com.jhems.cabledrive.data.UploadException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

private data class QueuedJob(
    val taskId: String,
    val ctrl: AtomicReference<UploadControl>,
    val skipDuplicates: Boolean
)

class TransferManager(
    private val context: Context,
    private val db: CableDriveDb,
    private val driveClient: DriveApiClient
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val controls = ConcurrentHashMap<String, AtomicReference<UploadControl>>()
    private val workQueue = Channel<QueuedJob>(Channel.UNLIMITED)
    private val activeWorkers = AtomicInteger(0)

    @Volatile
    private var maxConcurrency = db.loadSettings().maxConcurrency.coerceIn(1, 3)

    private val _transfers = MutableStateFlow<List<TransferTask>>(emptyList())
    val transfers: StateFlow<List<TransferTask>> = _transfers.asStateFlow()

    private val _speeds = MutableStateFlow<Map<String, TransferSpeedEntry>>(emptyMap())
    val speeds: StateFlow<Map<String, TransferSpeedEntry>> = _speeds.asStateFlow()

    /**
     * Content URIs that were uploaded with Move Mode enabled and verified on Google Drive
     * (trashed == false and exact byte size match), awaiting Android's 1-tap system batch
     * delete confirmation on Android 11+ Scoped Storage.
     */
    private val _pendingDeleteUris = MutableStateFlow<List<String>>(emptyList())
    val pendingDeleteUris: StateFlow<List<String>> = _pendingDeleteUris.asStateFlow()

    private val _onLocalMediaDeleted = MutableStateFlow(0L)
    val localMediaChangeTick: StateFlow<Long> = _onLocalMediaDeleted.asStateFlow()

    init {
        db.recoverInterruptedTransfers()
        refreshFromDb()
        ensureWorkerPool()
    }

    fun updateConcurrency(nextConcurrency: Int) {
        maxConcurrency = nextConcurrency.coerceIn(1, 3)
        ensureWorkerPool()
    }

    private fun ensureWorkerPool() {
        while (activeWorkers.get() < maxConcurrency) {
            val workerIdx = activeWorkers.incrementAndGet()
            if (workerIdx > maxConcurrency) {
                activeWorkers.decrementAndGet()
                return
            }
            scope.launch {
                try {
                    for (job in workQueue) {
                        if (job.ctrl.get() == UploadControl.RUN) {
                            try {
                                runTask(job.taskId, job.ctrl, job.skipDuplicates)
                            } finally {
                                controls.remove(job.taskId, job.ctrl)
                                clearSpeed(job.taskId)
                                refreshFromDb()
                            }
                        } else {
                            controls.remove(job.taskId, job.ctrl)
                        }
                        if (activeWorkers.get() > maxConcurrency) {
                            break
                        }
                    }
                } finally {
                    activeWorkers.decrementAndGet()
                }
            }
        }
    }

    fun refreshFromDb() {
        val list = db.listTransfers()
        _transfers.value = list
        updateForegroundService(list)
    }

    fun enqueueBatch(
        items: List<LocalMediaItem>,
        destination: Destination,
        skipDuplicates: Boolean,
        deleteAfterUpload: Boolean
    ): List<TransferTask> {
        if (items.isEmpty()) return emptyList()
        // Upload newest media first by the phone's date, whatever order the UI sent.
        val sortedItems = items.sortedByDescending { it.modifiedEpoch }
        val now = CableDriveDb.nowEpoch()
        val activeUris = db.listActiveDedupUris(destination.folderId)
        val created = ArrayList<TransferTask>(sortedItems.size)

        for (item in sortedItems) {
            if (!activeUris.add(item.contentUri)) continue
            created.add(
                TransferTask(
                    id = UUID.randomUUID().toString(),
                    contentUri = item.contentUri,
                    filename = item.filename,
                    mimeType = item.mimeType,
                    totalBytes = item.sizeBytes,
                    destinationFolderId = destination.folderId,
                    destinationName = destination.displayName,
                    sessionUri = null,
                    bytesUploaded = 0L,
                    driveFileId = null,
                    state = TransferState.QUEUED,
                    errorMessage = null,
                    deleteAfterUpload = deleteAfterUpload,
                    mediaModifiedEpoch = item.modifiedEpoch.takeIf { it > 0L },
                    createdAt = now,
                    updatedAt = now
                )
            )
        }

        if (created.isEmpty()) return emptyList()
        db.insertTransfersBatch(created)
        db.touchDestination(destination.id, now)
        refreshFromDb()

        for (task in created) {
            spawnTask(task.id, skipDuplicates)
        }
        return created
    }

    fun pauseTask(taskId: String) {
        controls[taskId]?.set(UploadControl.PAUSE)
        val current = db.getTransfer(taskId) ?: return
        if (current.state.isPausable) {
            db.updateTransferProgress(
                id = current.id,
                state = TransferState.PAUSED,
                bytesUploaded = current.bytesUploaded,
                sessionUri = current.sessionUri,
                driveFileId = current.driveFileId,
                errorMessage = current.errorMessage
            )
            clearSpeed(taskId)
            refreshFromDb()
        }
    }

    fun resumeTask(taskId: String) {
        val current = db.getTransfer(taskId) ?: return
        if (current.state != TransferState.PAUSED) return
        db.updateTransferProgress(
            id = current.id,
            state = TransferState.QUEUED,
            bytesUploaded = current.bytesUploaded,
            sessionUri = current.sessionUri,
            driveFileId = null,
            errorMessage = null
        )
        refreshFromDb()
        spawnTask(current.id, skipDuplicates = false)
    }

    fun retryTask(taskId: String) {
        val current = db.getTransfer(taskId) ?: return
        if (current.state != TransferState.FAILED && current.state != TransferState.PAUSED) return
        val skipDups = db.loadSettings().skipDuplicates
        db.updateTransferProgress(
            id = current.id,
            state = TransferState.QUEUED,
            bytesUploaded = current.bytesUploaded,
            sessionUri = current.sessionUri,
            driveFileId = null,
            errorMessage = null
        )
        refreshFromDb()
        spawnTask(current.id, skipDuplicates = skipDups)
    }

    fun cancelTask(taskId: String) {
        controls[taskId]?.set(UploadControl.CANCEL)
        val current = db.getTransfer(taskId) ?: return
        if (current.state == TransferState.COMPLETED || current.state == TransferState.SKIPPED) return
        db.updateTransferProgress(
            id = current.id,
            state = TransferState.CANCELLED,
            bytesUploaded = current.bytesUploaded,
            sessionUri = null,
            driveFileId = null,
            errorMessage = null
        )
        clearSpeed(taskId)
        refreshFromDb()
    }

    fun pauseAll() {
        for (ctrl in controls.values) {
            ctrl.set(UploadControl.PAUSE)
        }
        db.bulkPauseTransfers()
        _speeds.value = emptyMap()
        refreshFromDb()
    }

    fun resumeAll() {
        val paused = db.bulkRequeueByState(TransferState.PAUSED)
        refreshFromDb()
        for (task in paused) {
            spawnTask(task.id, skipDuplicates = false)
        }
    }

    fun retryAllFailed(): Int {
        val failed = db.bulkRequeueByState(TransferState.FAILED)
        if (failed.isEmpty()) return 0
        val skipDups = db.loadSettings().skipDuplicates
        refreshFromDb()
        for (task in failed) {
            spawnTask(task.id, skipDuplicates = skipDups)
        }
        return failed.size
    }

    fun cancelAll(): Int {
        for (ctrl in controls.values) {
            ctrl.set(UploadControl.CANCEL)
        }
        val count = db.bulkCancelTransfers()
        _speeds.value = emptyMap()
        refreshFromDb()
        return count
    }

    fun clearCompleted(): Int {
        val removed = db.clearCompletedTransfers()
        refreshFromDb()
        return removed
    }

    fun clearCancelled(): Int {
        val removed = db.clearCancelledTransfers()
        refreshFromDb()
        return removed
    }

    fun markPendingDeletesCompleted(deletedUris: Collection<String>) {
        if (deletedUris.isEmpty()) return
        val removedSet = deletedUris.toSet()
        _pendingDeleteUris.value = _pendingDeleteUris.value.filterNot { it in removedSet }
        _onLocalMediaDeleted.value = System.currentTimeMillis()
    }

    fun dismissPendingDeletes() {
        _pendingDeleteUris.value = emptyList()
    }

    private fun spawnTask(taskId: String, skipDuplicates: Boolean) {
        val ctrl = AtomicReference(UploadControl.RUN)
        controls[taskId] = ctrl
        ensureWorkerPool()
        workQueue.trySend(QueuedJob(taskId, ctrl, skipDuplicates))
    }

    private suspend fun runTask(
        taskId: String,
        ctrl: AtomicReference<UploadControl>,
        skipDuplicates: Boolean
    ) {
        val task = db.getTransfer(taskId) ?: return
        if (task.state == TransferState.COMPLETED ||
            task.state == TransferState.SKIPPED ||
            task.state == TransferState.CANCELLED ||
            task.state == TransferState.PAUSED
        ) {
            return
        }

        var latestBytes = task.bytesUploaded
        var latestSession = task.sessionUri

        try {
            if (skipDuplicates && latestSession.isNullOrBlank()) {
                val dupId = driveClient.findDuplicateInFolder(
                    task.destinationFolderId,
                    task.filename,
                    task.totalBytes
                )
                if (ctrl.get() != UploadControl.RUN) {
                    applyStoppedState(task, ctrl.get(), latestBytes, latestSession)
                    return
                }
                if (dupId != null) {
                    completeWithOptionalDelete(task, TransferState.SKIPPED, dupId)
                    return
                }
            }

            db.updateTransferProgress(
                id = task.id,
                state = TransferState.UPLOADING,
                bytesUploaded = latestBytes,
                sessionUri = latestSession,
                driveFileId = null,
                errorMessage = null
            )
            refreshFromDb()

            var lastEmitMs = 0L
            var windowStartMs = System.currentTimeMillis()
            var windowStartBytes = latestBytes

            val driveFileId = driveClient.uploadContentUriResumable(
                contentResolver = context.contentResolver,
                contentUri = Uri.parse(task.contentUri),
                folderId = task.destinationFolderId,
                filename = task.filename,
                mimeType = task.mimeType,
                totalBytes = task.totalBytes,
                existingSessionUri = latestSession,
                mediaModifiedEpoch = task.mediaModifiedEpoch,
                controlCheck = { ctrl.get() },
                onSessionUri = { uri ->
                    latestSession = uri
                    if (ctrl.get() == UploadControl.RUN) {
                        db.updateTransferProgress(
                            id = task.id,
                            state = TransferState.UPLOADING,
                            bytesUploaded = latestBytes,
                            sessionUri = uri,
                            driveFileId = null,
                            errorMessage = null
                        )
                    }
                },
                onProgress = { uploaded ->
                    latestBytes = uploaded
                    if (ctrl.get() != UploadControl.RUN) return@uploadContentUriResumable
                    val now = System.currentTimeMillis()
                    if (now - lastEmitMs >= 300L || uploaded >= task.totalBytes) {
                        lastEmitMs = now
                        val elapsedSec = ((now - windowStartMs).coerceAtLeast(1L)) / 1000.0
                        val deltaBytes = (uploaded - windowStartBytes).coerceAtLeast(0L)
                        val speedBps = if (elapsedSec > 0.05) (deltaBytes / elapsedSec).toLong() else 0L
                        val eta = if (speedBps > 0L && task.totalBytes > uploaded) {
                            (task.totalBytes - uploaded) / speedBps
                        } else {
                            null
                        }
                        if (now - windowStartMs > 6000L) {
                            windowStartMs = now
                            windowStartBytes = uploaded
                        }
                        db.updateTransferProgress(
                            id = task.id,
                            state = TransferState.UPLOADING,
                            bytesUploaded = uploaded,
                            sessionUri = latestSession,
                            driveFileId = null,
                            errorMessage = null
                        )
                        _speeds.value = _speeds.value + (task.id to TransferSpeedEntry(speedBps, eta))
                        refreshFromDb()
                    }
                }
            )

            if (ctrl.get() == UploadControl.CANCEL) {
                applyStoppedState(task, UploadControl.CANCEL, latestBytes, null)
                return
            }

            completeWithOptionalDelete(task, TransferState.COMPLETED, driveFileId)
        } catch (_: UploadException.Paused) {
            applyStoppedState(task, UploadControl.PAUSE, latestBytes, latestSession)
        } catch (_: UploadException.Cancelled) {
            applyStoppedState(task, UploadControl.CANCEL, latestBytes, null)
        } catch (e: Exception) {
            val c = ctrl.get()
            if (c != UploadControl.RUN) {
                applyStoppedState(task, c, latestBytes, latestSession)
            } else {
                db.updateTransferProgress(
                    id = task.id,
                    state = TransferState.FAILED,
                    bytesUploaded = latestBytes,
                    sessionUri = latestSession,
                    driveFileId = null,
                    errorMessage = e.message ?: "Upload failed."
                )
            }
        }
    }

    private suspend fun completeWithOptionalDelete(
        task: TransferTask,
        finalState: TransferState,
        driveFileId: String
    ) {
        var warning: String? = null
        if (task.deleteAfterUpload) {
            db.updateTransferProgress(
                id = task.id,
                state = TransferState.VERIFYING,
                bytesUploaded = task.totalBytes,
                sessionUri = null,
                driveFileId = driveFileId,
                errorMessage = null
            )
            refreshFromDb()

            val verified = runCatching {
                driveClient.verifyUploadedFile(driveFileId, task.totalBytes)
            }.getOrElse { err ->
                warning = "Uploaded to Drive, but verification failed (${err.message}); phone copy kept."
                false
            }

            if (verified) {
                val deletedDirectly = tryDeleteDirectly(task.contentUri)
                if (deletedDirectly) {
                    _onLocalMediaDeleted.value = System.currentTimeMillis()
                } else {
                    // On Android 11+ Scoped Storage, queue verified URI for 1-tap system batch delete dialog
                    val current = _pendingDeleteUris.value
                    if (task.contentUri !in current) {
                        _pendingDeleteUris.value = current + task.contentUri
                    }
                    warning = "Verified in Google Drive. Tap Remove verified files in Queue to free phone space."
                }
            } else if (warning == null) {
                warning = "Drive size verification failed. Phone copy was kept."
            }
        }

        db.updateTransferProgress(
            id = task.id,
            state = finalState,
            bytesUploaded = task.totalBytes,
            sessionUri = null,
            driveFileId = driveFileId,
            errorMessage = warning
        )
    }

    private fun tryDeleteDirectly(uriString: String): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            // Android 11+ requires MediaStore.createDeleteRequest for non-owned media unless allowed
            return try {
                context.contentResolver.delete(Uri.parse(uriString), null, null) > 0
            } catch (_: SecurityException) {
                false
            } catch (_: Exception) {
                false
            }
        }
        return try {
            context.contentResolver.delete(Uri.parse(uriString), null, null) > 0
        } catch (_: Exception) {
            false
        }
    }

    private fun applyStoppedState(
        task: TransferTask,
        control: UploadControl,
        bytes: Long,
        session: String?
    ) {
        when (control) {
            UploadControl.PAUSE -> db.updateTransferProgress(
                id = task.id,
                state = TransferState.PAUSED,
                bytesUploaded = bytes,
                sessionUri = session,
                driveFileId = null,
                errorMessage = null
            )
            UploadControl.CANCEL -> db.updateTransferProgress(
                id = task.id,
                state = TransferState.CANCELLED,
                bytesUploaded = bytes,
                sessionUri = null,
                driveFileId = null,
                errorMessage = null
            )
            UploadControl.RUN -> {}
        }
    }

    private fun clearSpeed(taskId: String) {
        if (taskId in _speeds.value) {
            _speeds.value = _speeds.value - taskId
        }
    }

    private fun updateForegroundService(list: List<TransferTask>) {
        val active = list.count { it.state.isActive }
        val completed = list.count { it.state == TransferState.COMPLETED || it.state == TransferState.SKIPPED }
        val total = list.count { it.state != TransferState.CANCELLED }
        if (active > 0) {
            TransferService.startOrUpdate(context, active, completed, total)
        } else {
            TransferService.stop(context)
        }
    }
}

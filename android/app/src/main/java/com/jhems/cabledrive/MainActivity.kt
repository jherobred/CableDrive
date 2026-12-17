package com.jhems.cabledrive

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.MediaStore
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import com.jhems.cabledrive.data.AppSettings
import com.jhems.cabledrive.data.CableDriveDb
import com.jhems.cabledrive.data.Destination
import com.jhems.cabledrive.data.DriveMediaItem
import com.jhems.cabledrive.data.LocalMediaItem
import com.jhems.cabledrive.data.MediaFilter
import com.jhems.cabledrive.data.MediaSortBy
import com.jhems.cabledrive.data.ResolvedFolder
import com.jhems.cabledrive.data.UpdateChecker
import com.jhems.cabledrive.data.UpdateInfo
import com.jhems.cabledrive.data.UpdateProgress
import com.jhems.cabledrive.data.formatBytes
import com.jhems.cabledrive.ui.CableDriveTheme
import com.jhems.cabledrive.ui.CableIcons
import com.jhems.cabledrive.ui.DriveBrowserScreen
import com.jhems.cabledrive.ui.MediaPreviewOverlay
import com.jhems.cabledrive.ui.PhoneGalleryScreen
import com.jhems.cabledrive.ui.PreviewTarget
import com.jhems.cabledrive.ui.QueueScreen
import com.jhems.cabledrive.ui.StudioColors
import com.jhems.cabledrive.ui.TargetsAndSettingsScreen
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.UUID

private enum class AppTab { PHONE, DRIVE, QUEUE, TARGETS }

class MainActivity : ComponentActivity() {
    private val appInstance: CableDriveApp
        get() = application as CableDriveApp

    private val hasMediaPermissionState = mutableStateOf(false)
    private var pendingDeleteBatchUris: List<String> = emptyList()
    private var onJsonPickedCallback: ((String) -> Unit)? = null

    private val permissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) {
        hasMediaPermissionState.value = checkMediaPermissions()
    }

    private val openJsonLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri: Uri? ->
        if (uri == null) return@registerForActivityResult
        runCatching {
            contentResolver.openInputStream(uri)?.bufferedReader()?.use { it.readText() }
        }.getOrNull()?.let { text ->
            onJsonPickedCallback?.invoke(text)
        }
    }

    private val batchDeleteLauncher = registerForActivityResult(
        ActivityResultContracts.StartIntentSenderForResult()
    ) { result ->
        if (result.resultCode == Activity.RESULT_OK && pendingDeleteBatchUris.isNotEmpty()) {
            appInstance.transferManager.markPendingDeletesCompleted(pendingDeleteBatchUris)
        }
        pendingDeleteBatchUris = emptyList()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        hasMediaPermissionState.value = checkMediaPermissions()
        requestNotificationPermissionIfNeeded()

        setContent {
            CableDriveTheme {
                CableDriveMobileShell(
                    app = appInstance,
                    hasPermission = hasMediaPermissionState.value,
                    onRequestPermission = { requestMediaPermissions() },
                    onPickClientJson = { callback ->
                        onJsonPickedCallback = callback
                        openJsonLauncher.launch(arrayOf("application/json", "*/*"))
                    },
                    onOpenExternalUrl = { url ->
                        runCatching {
                            startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                        }
                    },
                    onConfirmBatchPhoneDelete = { uris ->
                        launchSystemBatchDelete(uris)
                    }
                )
            }
        }
    }

    private fun checkMediaPermissions(): Boolean {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val img = ContextCompat.checkSelfPermission(this, Manifest.permission.READ_MEDIA_IMAGES) == PackageManager.PERMISSION_GRANTED
            val vid = ContextCompat.checkSelfPermission(this, Manifest.permission.READ_MEDIA_VIDEO) == PackageManager.PERMISSION_GRANTED
            val partial = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                ContextCompat.checkSelfPermission(this, Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED) == PackageManager.PERMISSION_GRANTED
            } else false
            img || vid || partial
        } else {
            ContextCompat.checkSelfPermission(this, Manifest.permission.READ_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED
        }
    }

    private fun requestMediaPermissions() {
        val perms = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            arrayOf(
                Manifest.permission.READ_MEDIA_IMAGES,
                Manifest.permission.READ_MEDIA_VIDEO
            )
        } else {
            arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE)
        }
        permissionLauncher.launch(perms)
    }

    private fun requestNotificationPermissionIfNeeded() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            if (ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                permissionLauncher.launch(arrayOf(Manifest.permission.POST_NOTIFICATIONS))
            }
        }
    }

    private fun launchSystemBatchDelete(uriStrings: List<String>) {
        if (uriStrings.isEmpty()) return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val parsed = uriStrings.mapNotNull { runCatching { Uri.parse(it) }.getOrNull() }
            if (parsed.isEmpty()) return
            pendingDeleteBatchUris = uriStrings
            runCatching {
                val pendingIntent = MediaStore.createDeleteRequest(contentResolver, parsed)
                batchDeleteLauncher.launch(IntentSenderRequest.Builder(pendingIntent.intentSender).build())
            }
        } else {
            val deleted = mutableListOf<String>()
            for (s in uriStrings) {
                val count = runCatching { contentResolver.delete(Uri.parse(s), null, null) }.getOrDefault(0)
                if (count > 0) deleted.add(s)
            }
            appInstance.transferManager.markPendingDeletesCompleted(deleted)
        }
    }
}

@Composable
private fun CableDriveMobileShell(
    app: CableDriveApp,
    hasPermission: Boolean,
    onRequestPermission: () -> Unit,
    onPickClientJson: ((String) -> Unit) -> Unit,
    onOpenExternalUrl: (String) -> Unit,
    onConfirmBatchPhoneDelete: (List<String>) -> Unit
) {
    val scope = rememberCoroutineScope()
    var activeTab by remember { mutableStateOf(AppTab.PHONE) }
    var previewTarget by remember { mutableStateOf<PreviewTarget?>(null) }

    // Auth & Destinations & Settings
    var authStatus by remember { mutableStateOf(app.authManager.getAuthStatus()) }
    var authBusy by remember { mutableStateOf(false) }
    var authError by remember { mutableStateOf<String?>(null) }

    var destinations by remember { mutableStateOf(app.db.listDestinations()) }
    var activeDestinationId by remember { mutableStateOf(destinations.firstOrNull()?.id) }
    val activeDestination = remember(destinations, activeDestinationId) {
        destinations.firstOrNull { it.id == activeDestinationId } ?: destinations.firstOrNull()
    }

    var settings by remember { mutableStateOf(app.db.loadSettings()) }
    var cacheMessage by remember { mutableStateOf<String?>(null) }

    // Folder URL validation state
    var folderChecking by remember { mutableStateOf(false) }
    var folderError by remember { mutableStateOf<String?>(null) }
    var resolvedFolder by remember { mutableStateOf<ResolvedFolder?>(null) }
    var resolvedSourceUrl by remember { mutableStateOf("") }

    // Phone Media State
    var localMedia by remember { mutableStateOf<List<LocalMediaItem>>(emptyList()) }
    var scanning by remember { mutableStateOf(false) }
    var scanStatusText by remember { mutableStateOf("") }
    var selectedIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    var phoneFilter by remember { mutableStateOf(MediaFilter.ALL) }
    var activeAlbum by remember { mutableStateOf<String?>(null) }
    var phoneSearch by remember { mutableStateOf("") }
    var phoneSort by remember { mutableStateOf(MediaSortBy.NEWEST) }
    var deleteAfterUpload by remember { mutableStateOf(false) }

    // Drive Browser State
    var driveMedia by remember { mutableStateOf<List<DriveMediaItem>>(emptyList()) }
    var driveLoading by remember { mutableStateOf(false) }
    var driveLoadingMore by remember { mutableStateOf(false) }
    var driveNextPageToken by remember { mutableStateOf<String?>(null) }
    var driveError by remember { mutableStateOf<String?>(null) }
    var driveFilter by remember { mutableStateOf(MediaFilter.ALL) }
    var driveSearch by remember { mutableStateOf("") }
    var driveSort by remember { mutableStateOf(MediaSortBy.NEWEST) }
    var lastLoadedDriveFolderId by remember { mutableStateOf<String?>(null) }

    // Updater State
    var updateInfo by remember { mutableStateOf<UpdateInfo?>(null) }
    var checkingUpdate by remember { mutableStateOf(false) }
    var updatingNow by remember { mutableStateOf(false) }
    var updateProgress by remember { mutableStateOf<UpdateProgress?>(null) }
    var updateError by remember { mutableStateOf<String?>(null) }

    // Transfers live StateFlows
    val transfers by app.transferManager.transfers.collectAsState()
    val speeds by app.transferManager.speeds.collectAsState()
    val pendingDeleteUris by app.transferManager.pendingDeleteUris.collectAsState()
    val localDeleteTick by app.transferManager.localMediaChangeTick.collectAsState()

    val activeQueueCount = remember(transfers) { transfers.count { it.state.isActive } }

    fun triggerLocalScan() {
        if (!hasPermission) return
        scope.launch {
            scanning = true
            scanStatusText = "Scanning phone media..."
            localMedia = emptyList()
            try {
                val finalItems = app.localMediaRepo.scanStreaming { batch, total, label ->
                    scope.launch(Dispatchers.Main) {
                        scanStatusText = "Scanning $label... $total found"
                        localMedia = localMedia + batch
                    }
                }
                localMedia = finalItems
            } finally {
                scanning = false
            }
        }
    }

    fun loadDriveFolder(folderId: String, pageToken: String?, append: Boolean) {
        scope.launch {
            if (append) driveLoadingMore = true else {
                driveLoading = true
                driveError = null
                driveMedia = emptyList()
                driveNextPageToken = null
            }
            try {
                val page = app.driveClient.listFolderMedia(folderId, pageToken)
                lastLoadedDriveFolderId = folderId
                driveNextPageToken = page.nextPageToken
                driveMedia = if (append) {
                    val seen = driveMedia.map { it.id }.toHashSet()
                    driveMedia + page.items.filter { it.id !in seen }
                } else {
                    page.items
                }
            } catch (e: Exception) {
                driveError = e.message ?: "Failed to load Google Drive folder."
            } finally {
                driveLoading = false
                driveLoadingMore = false
            }
        }
    }

    // Initial scan & rescan after Move Mode deletes
    LaunchedEffect(hasPermission, localDeleteTick) {
        if (hasPermission) {
            triggerLocalScan()
        }
    }

    // Background update check on startup
    LaunchedEffect(Unit) {
        runCatching {
            UpdateChecker.checkLatestRelease(BuildConfig.VERSION_NAME)
        }.onSuccess { info ->
            updateInfo = info
        }
    }

    // Auto-load Drive folder when entering Drive tab
    LaunchedEffect(activeTab, activeDestination?.folderId, authStatus.signedIn) {
        if (activeTab == AppTab.DRIVE && authStatus.signedIn && activeDestination != null) {
            if (lastLoadedDriveFolderId != activeDestination.folderId) {
                loadDriveFolder(activeDestination.folderId, null, false)
            }
        }
    }

    Box(modifier = Modifier.fillMaxSize().background(StudioColors.BgCanvas)) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .navigationBarsPadding()
        ) {
            // Top Bar
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(StudioColors.BgSurface)
                    .border(1.dp, StudioColors.BorderSubtle)
                    .padding(horizontal = 14.dp, vertical = 10.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column {
                    Text(
                        text = "CableDrive",
                        color = StudioColors.TextPrimary,
                        fontSize = 16.sp,
                        fontWeight = FontWeight.Bold
                    )
                    Text(
                        text = if (authStatus.signedIn) (authStatus.email ?: "Google Drive Connected") else "Connect Google Drive",
                        color = if (authStatus.signedIn) StudioColors.StatusOk else StudioColors.TextSecondary,
                        fontSize = 11.sp
                    )
                }

                if (activeQueueCount > 0) {
                    Box(
                        modifier = Modifier
                            .background(StudioColors.AccentHover, RoundedCornerShape(12.dp))
                            .clickable { activeTab = AppTab.QUEUE }
                            .padding(horizontal = 10.dp, vertical = 4.dp)
                    ) {
                        Text(
                            text = "$activeQueueCount uploading",
                            color = Color.White,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.SemiBold,
                            fontFamily = FontFamily.Monospace
                        )
                    }
                }
            }

            // Main Active Screen
            Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
                when (activeTab) {
                    AppTab.PHONE -> PhoneGalleryScreen(
                        hasPermission = hasPermission,
                        items = localMedia,
                        scanning = scanning,
                        scanStatusText = scanStatusText,
                        selectedIds = selectedIds,
                        mediaFilter = phoneFilter,
                        activeAlbum = activeAlbum,
                        searchQuery = phoneSearch,
                        sortBy = phoneSort,
                        groupByDate = settings.groupByDate,
                        deleteAfterUpload = deleteAfterUpload,
                        authStatus = authStatus,
                        activeDestination = activeDestination,
                        thumbnailCache = app.thumbnailCache,
                        onRequestPermission = onRequestPermission,
                        onRescan = { triggerLocalScan() },
                        onFilterChange = { phoneFilter = it },
                        onAlbumChange = { activeAlbum = it },
                        onSearchChange = { phoneSearch = it },
                        onSortChange = { phoneSort = it },
                        onGroupByDateChange = { grouped ->
                            val next = settings.copy(groupByDate = grouped)
                            settings = next
                            app.db.saveSettings(next)
                        },
                        onToggleSelect = { id ->
                            selectedIds = if (id in selectedIds) selectedIds - id else selectedIds + id
                        },
                        onToggleSelectDay = { dayIds ->
                            val allSelected = dayIds.all { it in selectedIds }
                            selectedIds = if (allSelected) selectedIds - dayIds.toSet() else selectedIds + dayIds
                        },
                        onSelectAll = { visible ->
                            selectedIds = visible.map { it.id }.toSet()
                        },
                        onClearSelection = { selectedIds = emptySet() },
                        onDeleteAfterUploadChange = { deleteAfterUpload = it },
                        onOpenPreview = { item, list ->
                            previewTarget = PreviewTarget.Local(item, list)
                        },
                        onStartUpload = { batch ->
                            val dest = activeDestination ?: return@PhoneGalleryScreen
                            scope.launch(Dispatchers.IO) {
                                app.transferManager.enqueueBatch(
                                    items = batch,
                                    destination = dest,
                                    skipDuplicates = settings.skipDuplicates,
                                    deleteAfterUpload = deleteAfterUpload
                                )
                                withContext(Dispatchers.Main) {
                                    selectedIds = emptySet()
                                    activeTab = AppTab.QUEUE
                                }
                            }
                        },
                        onRequireSetup = { activeTab = AppTab.TARGETS }
                    )

                    AppTab.DRIVE -> DriveBrowserScreen(
                        authStatus = authStatus,
                        destinations = destinations,
                        activeDestination = activeDestination,
                        items = driveMedia,
                        loading = driveLoading,
                        loadingMore = driveLoadingMore,
                        hasMore = driveNextPageToken != null,
                        error = driveError,
                        mediaFilter = driveFilter,
                        searchQuery = driveSearch,
                        sortBy = driveSort,
                        groupByDate = settings.groupByDate,
                        thumbnailCache = app.thumbnailCache,
                        onSelectDestination = { id -> activeDestinationId = id },
                        onFilterChange = { driveFilter = it },
                        onSearchChange = { driveSearch = it },
                        onSortChange = { driveSort = it },
                        onGroupByDateChange = { grouped ->
                            val next = settings.copy(groupByDate = grouped)
                            settings = next
                            app.db.saveSettings(next)
                        },
                        onRefresh = {
                            activeDestination?.let { loadDriveFolder(it.folderId, null, false) }
                        },
                        onLoadMore = {
                            val dest = activeDestination
                            val token = driveNextPageToken
                            if (dest != null && token != null && !driveLoadingMore) {
                                loadDriveFolder(dest.folderId, token, true)
                            }
                        },
                        onOpenPreview = { item, list ->
                            previewTarget = PreviewTarget.Drive(
                                item = item,
                                list = list,
                                folderName = activeDestination?.displayName ?: "Google Drive"
                            )
                        },
                        onGoToTargets = { activeTab = AppTab.TARGETS }
                    )

                    AppTab.QUEUE -> QueueScreen(
                        transfers = transfers,
                        speeds = speeds,
                        pendingDeleteUris = pendingDeleteUris,
                        onPause = { id -> scope.launch(Dispatchers.IO) { app.transferManager.pauseTask(id) } },
                        onResume = { id -> scope.launch(Dispatchers.IO) { app.transferManager.resumeTask(id) } },
                        onRetry = { id -> scope.launch(Dispatchers.IO) { app.transferManager.retryTask(id) } },
                        onCancel = { id -> scope.launch(Dispatchers.IO) { app.transferManager.cancelTask(id) } },
                        onPauseAll = { scope.launch(Dispatchers.IO) { app.transferManager.pauseAll() } },
                        onResumeAll = { scope.launch(Dispatchers.IO) { app.transferManager.resumeAll() } },
                        onRetryAllFailed = { scope.launch(Dispatchers.IO) { app.transferManager.retryAllFailed() } },
                        onCancelAll = { scope.launch(Dispatchers.IO) { app.transferManager.cancelAll() } },
                        onClearFinished = { scope.launch(Dispatchers.IO) { app.transferManager.clearCompleted() } },
                        onClearCancelled = { scope.launch(Dispatchers.IO) { app.transferManager.clearCancelled() } },
                        onConfirmBatchPhoneDelete = onConfirmBatchPhoneDelete
                    )

                    AppTab.TARGETS -> TargetsAndSettingsScreen(
                        authStatus = authStatus,
                        destinations = destinations,
                        activeDestinationId = activeDestination?.id,
                        settings = settings,
                        updateInfo = updateInfo,
                        checkingUpdate = checkingUpdate,
                        authBusy = authBusy,
                        authError = authError,
                        folderChecking = folderChecking,
                        folderError = folderError,
                        resolvedFolder = resolvedFolder,
                        resolvedSourceUrl = resolvedSourceUrl,
                        cacheMessage = cacheMessage,
                        onImportClientJson = {
                            onPickClientJson { rawJson ->
                                authError = null
                                runCatching {
                                    app.authManager.importClientSecretJson(rawJson)
                                }.onSuccess {
                                    authStatus = it
                                }.onFailure {
                                    authError = it.message ?: "Failed to parse client_secret.json"
                                }
                            }
                        },
                        onSaveManualOAuth = { id, secret ->
                            authError = null
                            runCatching {
                                app.authManager.saveManualClient(id, secret)
                            }.onSuccess {
                                authStatus = it
                            }.onFailure {
                                authError = it.message
                            }
                        },
                        onStartSignIn = {
                            scope.launch {
                                authBusy = true
                                authError = null
                                try {
                                    authStatus = app.authManager.runLoopbackSignIn(onOpenExternalUrl)
                                } catch (e: Exception) {
                                    authError = e.message ?: "Google sign-in failed."
                                } finally {
                                    authBusy = false
                                }
                            }
                        },
                        onSignOut = {
                            authStatus = app.authManager.signOut()
                            authError = null
                        },
                        onResetOAuth = {
                            authStatus = app.authManager.resetConfig()
                            authError = null
                        },
                        onCheckFolderUrl = { rawUrl ->
                            if (!authStatus.signedIn) {
                                folderError = "Sign in to Google Drive first to validate folder access."
                            } else {
                                scope.launch {
                                    folderChecking = true
                                    folderError = null
                                    resolvedFolder = null
                                    try {
                                        val res = app.driveClient.resolveFolder(rawUrl)
                                        resolvedFolder = res
                                        resolvedSourceUrl = res.webViewLink ?: rawUrl.trim()
                                    } catch (e: Exception) {
                                        folderError = e.message ?: "Could not verify folder link."
                                    } finally {
                                        folderChecking = false
                                    }
                                }
                            }
                        },
                        onSaveResolvedFolder = {
                            val res = resolvedFolder ?: return@TargetsAndSettingsScreen
                            val now = CableDriveDb.nowEpoch()
                            val saved = app.db.upsertDestination(
                                Destination(
                                    id = UUID.randomUUID().toString(),
                                    folderId = res.folderId,
                                    driveName = res.name,
                                    customLabel = null,
                                    url = resolvedSourceUrl.ifBlank { "https://drive.google.com/drive/folders/${res.folderId}" },
                                    isSharedDrive = res.isSharedDrive,
                                    pinned = false,
                                    lastUsedAt = now,
                                    createdAt = now
                                )
                            )
                            destinations = app.db.listDestinations()
                            activeDestinationId = saved.id
                            resolvedFolder = null
                            resolvedSourceUrl = ""
                        },
                        onDismissResolvedFolder = { resolvedFolder = null },
                        onSelectDestination = { id -> activeDestinationId = id },
                        onBrowseDestination = { id ->
                            activeDestinationId = id
                            activeTab = AppTab.DRIVE
                        },
                        onTogglePinDestination = { id, pinned ->
                            app.db.togglePinDestination(id, pinned)
                            destinations = app.db.listDestinations()
                        },
                        onDeleteDestination = { id ->
                            app.db.deleteDestination(id)
                            destinations = app.db.listDestinations()
                            if (activeDestinationId == id) {
                                activeDestinationId = destinations.firstOrNull()?.id
                            }
                        },
                        onSaveSettings = { next ->
                            settings = next
                            app.db.saveSettings(next)
                            app.transferManager.updateConcurrency(next.maxConcurrency)
                        },
                        onClearThumbnailCache = {
                            scope.launch {
                                val freed = app.thumbnailCache.clearAll()
                                cacheMessage = "Cleared ${formatBytes(freed)} of cached thumbnails."
                            }
                        },
                        onCheckForUpdate = {
                            scope.launch {
                                checkingUpdate = true
                                updateError = null
                                runCatching {
                                    UpdateChecker.checkLatestRelease(BuildConfig.VERSION_NAME)
                                }.onSuccess {
                                    updateInfo = it
                                }.onFailure {
                                    updateError = it.message
                                }
                                checkingUpdate = false
                            }
                        }
                    )
                }

                // Bottom-left conditional blue Update Now button (shown ONLY when a newer APK exists)
                val info = updateInfo
                if (info != null && info.updateAvailable) {
                    Column(
                        modifier = Modifier
                            .align(Alignment.BottomStart)
                            .padding(start = 12.dp, bottom = 12.dp)
                    ) {
                        if (updateError != null) {
                            Text(
                                text = updateError!!,
                                color = StudioColors.StatusError,
                                fontSize = 11.sp,
                                modifier = Modifier
                                    .padding(bottom = 4.dp)
                                    .background(StudioColors.BgSurface, RoundedCornerShape(6.dp))
                                    .padding(horizontal = 8.dp, vertical = 4.dp)
                            )
                        }
                        Button(
                            enabled = !updatingNow,
                            onClick = {
                                scope.launch {
                                    updatingNow = true
                                    updateError = null
                                    try {
                                        val apk = UpdateChecker.downloadAndVerifyApk(app, info) { prog ->
                                            updateProgress = prog
                                        }
                                        UpdateChecker.launchApkInstaller(app, apk)
                                    } catch (e: Exception) {
                                        updateError = e.message ?: "Update failed."
                                    } finally {
                                        updatingNow = false
                                        updateProgress = null
                                    }
                                }
                            },
                            colors = ButtonDefaults.buttonColors(containerColor = StudioColors.Accent),
                            shape = RoundedCornerShape(8.dp)
                        ) {
                            Icon(CableIcons.Update, contentDescription = null, tint = Color.White, modifier = Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                            val pct = updateProgress?.let { p ->
                                if (p.totalBytes != null && p.totalBytes > 0L) {
                                    ((p.downloadedBytes * 100L) / p.totalBytes).toInt()
                                } else null
                            }
                            Text(
                                text = when {
                                    updatingNow && updateProgress?.status == "verifying" -> "Verifying..."
                                    updatingNow && pct != null -> "Updating $pct%..."
                                    updatingNow -> "Updating..."
                                    else -> "Update Now v${info.latestVersion}"
                                },
                                color = Color.White,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold
                            )
                        }
                    }
                }
            }

            // Bottom Navigation Bar
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(StudioColors.BgSurface)
                    .border(1.dp, StudioColors.BorderSubtle)
                    .padding(vertical = 6.dp),
                horizontalArrangement = Arrangement.SpaceEvenly
            ) {
                NavTabItem("Phone", CableIcons.Phone, activeTab == AppTab.PHONE) { activeTab = AppTab.PHONE }
                NavTabItem("Drive", CableIcons.Folder, activeTab == AppTab.DRIVE) { activeTab = AppTab.DRIVE }
                val queueBadge = if (activeQueueCount > 0) "Queue ($activeQueueCount)" else "Queue"
                NavTabItem(queueBadge, CableIcons.Queue, activeTab == AppTab.QUEUE) { activeTab = AppTab.QUEUE }
                NavTabItem("Targets", CableIcons.Settings, activeTab == AppTab.TARGETS) { activeTab = AppTab.TARGETS }
            }
        }

        // Full-Screen Photo & Video Preview Overlay
        val activePreview = previewTarget
        if (activePreview != null) {
            MediaPreviewOverlay(
                target = activePreview,
                selectedLocalIds = selectedIds,
                thumbnailCache = app.thumbnailCache,
                driveClient = app.driveClient,
                onToggleSelectLocal = { id ->
                    selectedIds = if (id in selectedIds) selectedIds - id else selectedIds + id
                },
                onNavigate = { next -> previewTarget = next },
                onClose = { previewTarget = null }
            )
        }
    }
}

@Composable
private fun NavTabItem(
    label: String,
    icon: ImageVector,
    selected: Boolean,
    onClick: () -> Unit
) {
    Column(
        horizontalAlignment = Alignment.CenterHorizontally,
        modifier = Modifier
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 4.dp)
    ) {
        Icon(
            imageVector = icon,
            contentDescription = label,
            tint = if (selected) StudioColors.Accent else StudioColors.TextSecondary,
            modifier = Modifier.size(20.dp)
        )
        Text(
            text = label,
            color = if (selected) StudioColors.TextPrimary else StudioColors.TextSecondary,
            fontSize = 11.sp,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal
        )
    }
}

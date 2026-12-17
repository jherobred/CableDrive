package com.jhems.cabledrive.ui

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.jhems.cabledrive.BuildConfig
import com.jhems.cabledrive.data.AppSettings
import com.jhems.cabledrive.data.AuthStatus
import com.jhems.cabledrive.data.Destination
import com.jhems.cabledrive.data.ResolvedFolder
import com.jhems.cabledrive.data.UpdateInfo
import com.jhems.cabledrive.data.formatBytes

@Composable
fun TargetsAndSettingsScreen(
    authStatus: AuthStatus,
    destinations: List<Destination>,
    activeDestinationId: String?,
    settings: AppSettings,
    updateInfo: UpdateInfo?,
    checkingUpdate: Boolean,
    authBusy: Boolean,
    authError: String?,
    folderChecking: Boolean,
    folderError: String?,
    resolvedFolder: ResolvedFolder?,
    resolvedSourceUrl: String,
    cacheMessage: String?,
    onImportClientJson: () -> Unit,
    onSaveManualOAuth: (String, String) -> Unit,
    onStartSignIn: () -> Unit,
    onSignOut: () -> Unit,
    onResetOAuth: () -> Unit,
    onCheckFolderUrl: (String) -> Unit,
    onSaveResolvedFolder: () -> Unit,
    onDismissResolvedFolder: () -> Unit,
    onSelectDestination: (String) -> Unit,
    onBrowseDestination: (String) -> Unit,
    onTogglePinDestination: (String, Boolean) -> Unit,
    onDeleteDestination: (String) -> Unit,
    onSaveSettings: (AppSettings) -> Unit,
    onClearThumbnailCache: () -> Unit,
    onCheckForUpdate: () -> Unit
) {
    val context = LocalContext.current
    var urlInput by remember { mutableStateOf("") }
    var manualClientId by remember { mutableStateOf("") }
    var manualClientSecret by remember { mutableStateOf("") }
    var showManualFields by remember { mutableStateOf(false) }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        // Section 1: Drive Folder Targets
        CardSection("Google Drive Folders") {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                OutlinedTextField(
                    value = urlInput,
                    onValueChange = { urlInput = it },
                    placeholder = { Text("Paste Drive folder link or ID...", fontSize = 12.sp, color = StudioColors.TextSecondary) },
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = StudioColors.Accent,
                        unfocusedBorderColor = StudioColors.BorderSubtle,
                        focusedContainerColor = StudioColors.BgCanvas,
                        unfocusedContainerColor = StudioColors.BgCanvas,
                        focusedTextColor = StudioColors.TextPrimary,
                        unfocusedTextColor = StudioColors.TextPrimary
                    )
                )
                Button(
                    enabled = !folderChecking && urlInput.isNotBlank(),
                    onClick = { onCheckFolderUrl(urlInput) },
                    colors = ButtonDefaults.buttonColors(containerColor = StudioColors.AccentHover),
                    shape = RoundedCornerShape(6.dp)
                ) {
                    Text(if (folderChecking) "..." else "Check", color = Color.White, fontSize = 12.sp)
                }
            }

            if (folderError != null) {
                Text(folderError, color = StudioColors.StatusError, fontSize = 12.sp)
            }

            if (resolvedFolder != null) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(StudioColors.BgElevated, RoundedCornerShape(6.dp))
                        .border(1.dp, StudioColors.Accent, RoundedCornerShape(6.dp))
                        .padding(10.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(resolvedFolder.name, color = StudioColors.TextPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                    if (resolvedFolder.isSharedDrive) {
                        Text("Shared Drive", color = StudioColors.TextSecondary, fontSize = 11.sp)
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(
                            onClick = {
                                onSaveResolvedFolder()
                                urlInput = ""
                            },
                            colors = ButtonDefaults.buttonColors(containerColor = StudioColors.AccentHover)
                        ) { Text("Save & Use", color = Color.White, fontSize = 12.sp) }
                        OutlinedButton(onClick = onDismissResolvedFolder) {
                            Text("Cancel", color = StudioColors.TextSecondary, fontSize = 12.sp)
                        }
                    }
                }
            }

            if (destinations.isEmpty()) {
                Text(
                    "Paste any personal or Shared Drive folder link above to bookmark it.",
                    color = StudioColors.TextSecondary,
                    fontSize = 12.sp
                )
            } else {
                for (dest in destinations) {
                    val isActive = dest.id == activeDestinationId
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(if (isActive) StudioColors.BgElevated else StudioColors.BgCanvas, RoundedCornerShape(6.dp))
                            .border(1.dp, if (isActive) StudioColors.Accent else StudioColors.BorderSubtle, RoundedCornerShape(6.dp))
                            .clickable { onSelectDestination(dest.id) }
                            .padding(10.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    dest.displayName,
                                    color = StudioColors.TextPrimary,
                                    fontSize = 13.sp,
                                    fontWeight = FontWeight.Medium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                                if (dest.isSharedDrive) {
                                    Text("Shared Drive", color = StudioColors.TextSecondary, fontSize = 10.sp)
                                }
                            }
                            if (isActive) {
                                Text("Active", color = StudioColors.Accent, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                            }
                        }
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            OutlinedButton(
                                onClick = { onBrowseDestination(dest.id) },
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                                shape = RoundedCornerShape(5.dp)
                            ) { Text("Browse", fontSize = 11.sp, color = StudioColors.Accent) }
                            OutlinedButton(
                                onClick = { onTogglePinDestination(dest.id, !dest.pinned) },
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                                shape = RoundedCornerShape(5.dp)
                            ) { Text(if (dest.pinned) "Unpin" else "Pin", fontSize = 11.sp, color = if (dest.pinned) StudioColors.StatusWarn else StudioColors.TextSecondary) }
                            OutlinedButton(
                                onClick = {
                                    runCatching {
                                        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(dest.url)))
                                    }
                                },
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                                shape = RoundedCornerShape(5.dp)
                            ) { Text("Web", fontSize = 11.sp, color = StudioColors.TextSecondary) }
                            OutlinedButton(
                                onClick = { onDeleteDestination(dest.id) },
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                                shape = RoundedCornerShape(5.dp)
                            ) { Text("Remove", fontSize = 11.sp, color = StudioColors.StatusError) }
                        }
                    }
                }
            }
        }

        // Section 2: Google Drive OAuth Account
        CardSection("Google Drive Account") {
            if (authStatus.signedIn) {
                Text(
                    "Connected as ${authStatus.email ?: authStatus.name ?: "Google Account"}",
                    color = StudioColors.StatusOk,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = onSignOut) {
                        Text("Sign Out", color = StudioColors.TextPrimary, fontSize = 12.sp)
                    }
                    OutlinedButton(onClick = onResetOAuth) {
                        Text("Reset Client", color = StudioColors.StatusError, fontSize = 12.sp)
                    }
                }
            } else {
                Text(
                    "Reuse the same Google Cloud Desktop app client_secret_*.json you created for CableDrive PC. Tokens are encrypted with Android Keystore AES-256.",
                    color = StudioColors.TextSecondary,
                    fontSize = 12.sp
                )
                if (authStatus.configured && authStatus.clientIdHint != null) {
                    Text(
                        "OAuth client saved (${authStatus.clientIdHint})",
                        color = StudioColors.StatusOk,
                        fontSize = 12.sp
                    )
                }

                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = onImportClientJson) {
                        Text("Import client_secret.json", color = StudioColors.TextPrimary, fontSize = 12.sp)
                    }
                    OutlinedButton(onClick = { showManualFields = !showManualFields }) {
                        Text(if (showManualFields) "Hide Manual" else "Manual Entry", color = StudioColors.TextSecondary, fontSize = 12.sp)
                    }
                }

                if (showManualFields) {
                    OutlinedTextField(
                        value = manualClientId,
                        onValueChange = { manualClientId = it },
                        placeholder = { Text("Client ID", fontSize = 12.sp, color = StudioColors.TextSecondary) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                        colors = OutlinedTextFieldDefaults.colors(
                            focusedBorderColor = StudioColors.Accent,
                            unfocusedBorderColor = StudioColors.BorderSubtle,
                            focusedTextColor = StudioColors.TextPrimary,
                            unfocusedTextColor = StudioColors.TextPrimary
                        )
                    )
                    OutlinedTextField(
                        value = manualClientSecret,
                        onValueChange = { manualClientSecret = it },
                        placeholder = { Text("Client Secret", fontSize = 12.sp, color = StudioColors.TextSecondary) },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        modifier = Modifier.fillMaxWidth(),
                        colors = OutlinedTextFieldDefaults.colors(
                            focusedBorderColor = StudioColors.Accent,
                            unfocusedBorderColor = StudioColors.BorderSubtle,
                            focusedTextColor = StudioColors.TextPrimary,
                            unfocusedTextColor = StudioColors.TextPrimary
                        )
                    )
                    Button(
                        enabled = manualClientId.isNotBlank() && manualClientSecret.isNotBlank(),
                        onClick = {
                            onSaveManualOAuth(manualClientId, manualClientSecret)
                            showManualFields = false
                        },
                        colors = ButtonDefaults.buttonColors(containerColor = StudioColors.AccentHover)
                    ) { Text("Save Client Credentials", color = Color.White, fontSize = 12.sp) }
                }

                Button(
                    enabled = authStatus.configured && !authBusy,
                    onClick = onStartSignIn,
                    colors = ButtonDefaults.buttonColors(containerColor = StudioColors.AccentHover),
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Text(
                        if (authBusy) "Waiting for browser sign-in..." else "Sign in with Google",
                        color = Color.White,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }

            if (authError != null) {
                Text(authError, color = StudioColors.StatusError, fontSize = 12.sp)
            }
        }

        // Section 3: Transfer Settings & Updates
        CardSection("Settings & App Updates") {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.clickable {
                    onSaveSettings(settings.copy(skipDuplicates = !settings.skipDuplicates))
                }
            ) {
                Checkbox(
                    checked = settings.skipDuplicates,
                    onCheckedChange = { onSaveSettings(settings.copy(skipDuplicates = it)) },
                    colors = CheckboxDefaults.colors(checkedColor = StudioColors.AccentHover)
                )
                Text("Skip files already in Drive folder with same name and size", color = StudioColors.TextPrimary, fontSize = 12.sp)
            }

            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Text("Parallel uploads:", color = StudioColors.TextSecondary, fontSize = 12.sp)
                for (n in 1..3) {
                    FilterPill("$n", settings.maxConcurrency == n) {
                        onSaveSettings(settings.copy(maxConcurrency = n))
                    }
                }
            }

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(onClick = onClearThumbnailCache) {
                    Text("Clear Thumbnail Cache", color = StudioColors.TextPrimary, fontSize = 12.sp)
                }
                OutlinedButton(enabled = !checkingUpdate, onClick = onCheckForUpdate) {
                    Text(if (checkingUpdate) "Checking..." else "Check Updates", color = StudioColors.TextPrimary, fontSize = 12.sp)
                }
            }

            if (cacheMessage != null) {
                Text(cacheMessage, color = StudioColors.StatusOk, fontSize = 11.sp)
            }

            Text(
                text = "CableDrive Mobile v${BuildConfig.VERSION_NAME}" +
                    if (updateInfo?.updateAvailable == true) " (v${updateInfo.latestVersion} available)" else " (up to date)",
                color = StudioColors.TextSecondary,
                fontSize = 11.sp
            )
        }

        Spacer(Modifier.height(16.dp))
    }
}

@Composable
private fun CardSection(title: String, content: @Composable () -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(StudioColors.BgSurface, RoundedCornerShape(8.dp))
            .border(1.dp, StudioColors.BorderSubtle, RoundedCornerShape(8.dp))
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Text(
            text = title,
            color = StudioColors.TextPrimary,
            fontSize = 14.sp,
            fontWeight = FontWeight.SemiBold
        )
        content()
    }
}

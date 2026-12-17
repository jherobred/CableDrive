package com.jhems.cabledrive.ui

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

object StudioColors {
    val BgCanvas = Color(0xFF0D0F12)
    val BgSurface = Color(0xFF14171D)
    val BgElevated = Color(0xFF1C2028)
    val BorderSubtle = Color(0xFF262B36)
    val TextPrimary = Color(0xFFF3F5F8)
    val TextSecondary = Color(0xFF9AA3B2)
    val Accent = Color(0xFF3B82F6)
    val AccentHover = Color(0xFF2563EB)
    val StatusOk = Color(0xFF22C55E)
    val StatusWarn = Color(0xFFF59E0B)
    val StatusError = Color(0xFFEF4444)
}

private val DarkStudioScheme = darkColorScheme(
    primary = StudioColors.Accent,
    onPrimary = Color.White,
    secondary = StudioColors.AccentHover,
    onSecondary = Color.White,
    background = StudioColors.BgCanvas,
    onBackground = StudioColors.TextPrimary,
    surface = StudioColors.BgSurface,
    onSurface = StudioColors.TextPrimary,
    surfaceVariant = StudioColors.BgElevated,
    onSurfaceVariant = StudioColors.TextSecondary,
    outline = StudioColors.BorderSubtle,
    error = StudioColors.StatusError,
    onError = Color.White
)

@Composable
fun CableDriveTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = DarkStudioScheme,
        content = content
    )
}

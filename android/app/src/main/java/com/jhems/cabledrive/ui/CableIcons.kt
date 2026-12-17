package com.jhems.cabledrive.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.path
import androidx.compose.ui.unit.dp

object CableIcons {
    val Phone: ImageVector by lazy {
        icon("Phone") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.6f) {
                moveTo(6f, 2.5f); lineTo(14f, 2.5f); lineTo(14f, 17.5f); lineTo(6f, 17.5f); close()
                moveTo(8.5f, 14.5f); lineTo(11.5f, 14.5f)
            }
        }
    }

    val Folder: ImageVector by lazy {
        icon("Folder") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.6f, strokeLineJoin = StrokeJoin.Miter) {
                moveTo(2.5f, 5.25f); lineTo(8f, 5.25f); lineTo(9.75f, 7f); lineTo(17.5f, 7f)
                lineTo(17.5f, 15.5f); lineTo(2.5f, 15.5f); close()
            }
        }
    }

    val Upload: ImageVector by lazy {
        icon("Upload") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.75f, strokeLineCap = StrokeCap.Square) {
                moveTo(10f, 13f); lineTo(10f, 4f)
                moveTo(10f, 4f); lineTo(6.25f, 7.75f)
                moveTo(10f, 4f); lineTo(13.75f, 7.75f)
                moveTo(3.5f, 13f); lineTo(3.5f, 16.5f); lineTo(16.5f, 16.5f); lineTo(16.5f, 13f)
            }
        }
    }

    val Queue: ImageVector by lazy {
        icon("Queue") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.6f, strokeLineCap = StrokeCap.Square) {
                moveTo(3.5f, 5.5f); lineTo(16.5f, 5.5f)
                moveTo(3.5f, 10f); lineTo(16.5f, 10f)
                moveTo(3.5f, 14.5f); lineTo(11.5f, 14.5f)
            }
        }
    }

    val Settings: ImageVector by lazy {
        icon("Settings") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.6f, strokeLineCap = StrokeCap.Square) {
                moveTo(10f, 2.5f); lineTo(10f, 4.75f)
                moveTo(10f, 15.25f); lineTo(10f, 17.5f)
                moveTo(2.5f, 10f); lineTo(4.75f, 10f)
                moveTo(15.25f, 10f); lineTo(17.5f, 10f)
                moveTo(4.7f, 4.7f); lineTo(6.3f, 6.3f)
                moveTo(13.7f, 13.7f); lineTo(15.3f, 15.3f)
                moveTo(15.3f, 4.7f); lineTo(13.7f, 6.3f)
                moveTo(6.3f, 13.7f); lineTo(4.7f, 15.3f)
                moveTo(12.75f, 10f)
                arcTo(2.75f, 2.75f, 0f, true, true, 7.25f, 10f)
                arcTo(2.75f, 2.75f, 0f, true, true, 12.75f, 10f)
            }
        }
    }

    val Check: ImageVector by lazy {
        icon("Check") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 2.0f, strokeLineCap = StrokeCap.Square) {
                moveTo(4.5f, 10.25f); lineTo(8.25f, 14f); lineTo(15.5f, 6f)
            }
        }
    }

    val Close: ImageVector by lazy {
        icon("Close") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.75f, strokeLineCap = StrokeCap.Square) {
                moveTo(5f, 5f); lineTo(15f, 15f)
                moveTo(15f, 5f); lineTo(5f, 15f)
            }
        }
    }

    val Refresh: ImageVector by lazy {
        icon("Refresh") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.6f, strokeLineCap = StrokeCap.Square) {
                moveTo(15.75f, 8.25f)
                arcTo(6.25f, 6.25f, 0f, false, false, 4.5f, 6.5f)
                moveTo(4.25f, 11.75f)
                arcTo(6.25f, 6.25f, 0f, false, false, 15.5f, 13.5f)
                moveTo(16f, 4f); lineTo(16f, 8.5f); lineTo(11.5f, 8.5f)
                moveTo(4f, 16f); lineTo(4f, 11.5f); lineTo(8.5f, 11.5f)
            }
        }
    }

    val Expand: ImageVector by lazy {
        icon("Expand") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.6f, strokeLineCap = StrokeCap.Square) {
                moveTo(12f, 3.5f); lineTo(16.5f, 3.5f); lineTo(16.5f, 8f)
                moveTo(8f, 16.5f); lineTo(3.5f, 16.5f); lineTo(3.5f, 12f)
                moveTo(16.25f, 3.75f); lineTo(11.5f, 8.5f)
                moveTo(3.75f, 16.25f); lineTo(8.5f, 11.5f)
            }
        }
    }

    val Info: ImageVector by lazy {
        icon("Info") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.6f, strokeLineCap = StrokeCap.Square) {
                moveTo(17f, 10f)
                arcTo(7f, 7f, 0f, true, true, 3f, 10f)
                arcTo(7f, 7f, 0f, true, true, 17f, 10f)
                moveTo(10f, 9.25f); lineTo(10f, 13.75f)
                moveTo(10f, 6.5f); lineTo(10f, 6.8f)
            }
        }
    }

    val Rotate: ImageVector by lazy {
        icon("Rotate") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.6f, strokeLineCap = StrokeCap.Square) {
                moveTo(15.5f, 10f)
                arcTo(5.5f, 5.5f, 0f, true, true, 13.85f, 6.1f)
                moveTo(15.75f, 3.5f); lineTo(15.75f, 7.5f); lineTo(11.75f, 7.5f)
            }
        }
    }

    val Update: ImageVector by lazy {
        icon("Update") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.75f, strokeLineCap = StrokeCap.Square) {
                moveTo(10f, 3.5f); lineTo(10f, 12.5f)
                moveTo(10f, 12.5f); lineTo(6.25f, 8.75f)
                moveTo(10f, 12.5f); lineTo(13.75f, 8.75f)
                moveTo(3.5f, 13f); lineTo(3.5f, 16.5f); lineTo(16.5f, 16.5f); lineTo(16.5f, 13f)
            }
        }
    }

    val Play: ImageVector by lazy {
        icon("Play") {
            path(fill = SolidColor(Color.White), pathFillType = PathFillType.NonZero) {
                moveTo(5.5f, 4f); lineTo(16f, 10f); lineTo(5.5f, 16f); close()
            }
        }
    }

    val Trash: ImageVector by lazy {
        icon("Trash") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.5f, strokeLineCap = StrokeCap.Square) {
                moveTo(3.5f, 5.5f); lineTo(16.5f, 5.5f)
                moveTo(7.5f, 5.5f); lineTo(7.5f, 3.5f); lineTo(12.5f, 3.5f); lineTo(12.5f, 5.5f)
                moveTo(5.5f, 5.5f); lineTo(6.25f, 16.5f); lineTo(13.75f, 16.5f); lineTo(14.5f, 5.5f)
                moveTo(8.5f, 8.5f); lineTo(8.5f, 13.5f)
                moveTo(11.5f, 8.5f); lineTo(11.5f, 13.5f)
            }
        }
    }

    private fun icon(name: String, block: ImageVector.Builder.() -> Unit): ImageVector =
        ImageVector.Builder(
            name = name,
            defaultWidth = 20.dp,
            defaultHeight = 20.dp,
            viewportWidth = 20f,
            viewportHeight = 20f
        ).apply(block).build()
}

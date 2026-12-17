package com.jhems.cabledrive.transfer

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import com.jhems.cabledrive.MainActivity

class TransferService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }

        ensureChannel()
        val active = intent?.getIntExtra(EXTRA_ACTIVE, 1) ?: 1
        val completed = intent?.getIntExtra(EXTRA_COMPLETED, 0) ?: 0
        val total = intent?.getIntExtra(EXTRA_TOTAL, active) ?: active
        val notification = buildNotification(active, completed, total)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
        return START_NOT_STICKY
    }

    private fun ensureChannel() {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        if (nm.getNotificationChannel(CHANNEL_ID) == null) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                "CableDrive Uploads",
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                description = "Background Google Drive media upload progress"
            }
            nm.createNotificationChannel(channel)
        }
    }

    private fun buildNotification(active: Int, completed: Int, total: Int): Notification {
        val openIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP
        }
        val pi = PendingIntent.getActivity(
            this,
            0,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_sys_upload)
            .setContentTitle("CableDrive uploading ($active active)")
            .setContentText("$completed / $total files finished")
            .setOngoing(true)
            .setProgress(total.coerceAtLeast(1), completed.coerceIn(0, total.coerceAtLeast(1)), false)
            .setContentIntent(pi)
            .build()
    }

    companion object {
        private const val CHANNEL_ID = "cabledrive_uploads"
        private const val NOTIFICATION_ID = 4102
        private const val ACTION_STOP = "com.jhems.cabledrive.action.STOP_SERVICE"
        private const val EXTRA_ACTIVE = "active"
        private const val EXTRA_COMPLETED = "completed"
        private const val EXTRA_TOTAL = "total"

        fun startOrUpdate(context: Context, active: Int, completed: Int, total: Int) {
            runCatching {
                val intent = Intent(context, TransferService::class.java).apply {
                    putExtra(EXTRA_ACTIVE, active)
                    putExtra(EXTRA_COMPLETED, completed)
                    putExtra(EXTRA_TOTAL, total)
                }
                context.startForegroundService(intent)
            }
        }

        fun stop(context: Context) {
            runCatching {
                val intent = Intent(context, TransferService::class.java).apply {
                    action = ACTION_STOP
                }
                context.startService(intent)
            }
        }
    }
}

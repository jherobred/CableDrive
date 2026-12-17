package com.jhems.cabledrive.data

import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper

class CableDriveDb(context: Context) : SQLiteOpenHelper(context, DB_NAME, null, DB_VERSION) {
    override fun onConfigure(db: SQLiteDatabase) {
        super.onConfigure(db)
        db.enableWriteAheadLogging()
    }

    override fun onCreate(db: SQLiteDatabase) {
        db.execSQL(
            """
            CREATE TABLE IF NOT EXISTS destinations (
                id TEXT PRIMARY KEY,
                folder_id TEXT NOT NULL UNIQUE,
                drive_name TEXT NOT NULL,
                custom_label TEXT,
                url TEXT NOT NULL,
                is_shared_drive INTEGER NOT NULL DEFAULT 0,
                pinned INTEGER NOT NULL DEFAULT 0,
                last_used_at INTEGER,
                created_at INTEGER NOT NULL
            )
            """.trimIndent()
        )
        db.execSQL(
            """
            CREATE TABLE IF NOT EXISTS transfer_tasks (
                id TEXT PRIMARY KEY,
                content_uri TEXT NOT NULL,
                filename TEXT NOT NULL,
                mime_type TEXT NOT NULL,
                total_bytes INTEGER NOT NULL,
                destination_folder_id TEXT NOT NULL,
                destination_name TEXT NOT NULL,
                session_uri TEXT,
                bytes_uploaded INTEGER NOT NULL DEFAULT 0,
                drive_file_id TEXT,
                state TEXT NOT NULL,
                error_message TEXT,
                delete_after_upload INTEGER NOT NULL DEFAULT 0,
                media_modified_epoch INTEGER,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            )
            """.trimIndent()
        )
        db.execSQL("CREATE INDEX IF NOT EXISTS idx_transfer_state ON transfer_tasks(state)")
        db.execSQL("CREATE INDEX IF NOT EXISTS idx_transfer_created ON transfer_tasks(created_at DESC)")
        db.execSQL(
            """
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            )
            """.trimIndent()
        )
    }

    override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) {
        onCreate(db)
    }

    @Synchronized
    fun recoverInterruptedTransfers(): Int {
        val values = ContentValues().apply {
            put("state", TransferState.PAUSED.wire)
            put("updated_at", nowEpoch())
        }
        return writableDatabase.update(
            "transfer_tasks",
            values,
            "state IN (?, ?, ?)",
            arrayOf(TransferState.QUEUED.wire, TransferState.UPLOADING.wire, TransferState.VERIFYING.wire)
        )
    }

    @Synchronized
    fun upsertDestination(dest: Destination): Destination {
        val db = writableDatabase
        val existing = getDestinationByFolderId(dest.folderId)
        val values = ContentValues().apply {
            put("id", existing?.id ?: dest.id)
            put("folder_id", dest.folderId)
            put("drive_name", dest.driveName)
            put("custom_label", dest.customLabel)
            put("url", dest.url)
            put("is_shared_drive", if (dest.isSharedDrive) 1 else 0)
            put("pinned", if (existing?.pinned ?: dest.pinned) 1 else 0)
            put("last_used_at", dest.lastUsedAt ?: existing?.lastUsedAt)
            put("created_at", existing?.createdAt ?: dest.createdAt)
        }
        if (existing == null) {
            db.insertOrThrow("destinations", null, values)
        } else {
            db.update("destinations", values, "folder_id = ?", arrayOf(dest.folderId))
        }
        return getDestinationByFolderId(dest.folderId) ?: dest
    }

    @Synchronized
    fun listDestinations(): List<Destination> {
        val out = mutableListOf<Destination>()
        readableDatabase.rawQuery(
            """
            SELECT id, folder_id, drive_name, custom_label, url, is_shared_drive, pinned, last_used_at, created_at
            FROM destinations
            ORDER BY pinned DESC, COALESCE(last_used_at, created_at) DESC
            """.trimIndent(),
            null
        ).use { cursor ->
            while (cursor.moveToNext()) {
                out.add(cursorToDestination(cursor))
            }
        }
        return out
    }

    @Synchronized
    fun getDestinationByFolderId(folderId: String): Destination? {
        readableDatabase.rawQuery(
            """
            SELECT id, folder_id, drive_name, custom_label, url, is_shared_drive, pinned, last_used_at, created_at
            FROM destinations WHERE folder_id = ?
            """.trimIndent(),
            arrayOf(folderId)
        ).use { c ->
            return if (c.moveToFirst()) cursorToDestination(c) else null
        }
    }

    @Synchronized
    fun deleteDestination(id: String) {
        writableDatabase.delete("destinations", "id = ?", arrayOf(id))
    }

    @Synchronized
    fun togglePinDestination(id: String, pinned: Boolean) {
        val values = ContentValues().apply { put("pinned", if (pinned) 1 else 0) }
        writableDatabase.update("destinations", values, "id = ?", arrayOf(id))
    }

    @Synchronized
    fun touchDestination(id: String, epoch: Long) {
        val values = ContentValues().apply { put("last_used_at", epoch) }
        writableDatabase.update("destinations", values, "id = ?", arrayOf(id))
    }

    @Synchronized
    fun listActiveDedupUris(destinationFolderId: String): MutableSet<String> {
        val out = mutableSetOf<String>()
        readableDatabase.rawQuery(
            """
            SELECT content_uri FROM transfer_tasks
            WHERE destination_folder_id = ?
              AND state IN (?, ?, ?, ?)
            """.trimIndent(),
            arrayOf(
                destinationFolderId,
                TransferState.QUEUED.wire,
                TransferState.UPLOADING.wire,
                TransferState.VERIFYING.wire,
                TransferState.PAUSED.wire
            )
        ).use { c ->
            while (c.moveToNext()) {
                out.add(c.getString(0))
            }
        }
        return out
    }

    @Synchronized
    fun insertTransfersBatch(tasks: List<TransferTask>) {
        if (tasks.isEmpty()) return
        val db = writableDatabase
        db.beginTransaction()
        try {
            val sql = """
                INSERT INTO transfer_tasks (
                    id, content_uri, filename, mime_type, total_bytes, destination_folder_id,
                    destination_name, session_uri, bytes_uploaded, drive_file_id, state,
                    error_message, delete_after_upload, media_modified_epoch, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            """.trimIndent()
            val stmt = db.compileStatement(sql)
            for (task in tasks) {
                stmt.clearBindings()
                stmt.bindString(1, task.id)
                stmt.bindString(2, task.contentUri)
                stmt.bindString(3, task.filename)
                stmt.bindString(4, task.mimeType)
                stmt.bindLong(5, task.totalBytes)
                stmt.bindString(6, task.destinationFolderId)
                stmt.bindString(7, task.destinationName)
                if (task.sessionUri != null) stmt.bindString(8, task.sessionUri) else stmt.bindNull(8)
                stmt.bindLong(9, task.bytesUploaded)
                if (task.driveFileId != null) stmt.bindString(10, task.driveFileId) else stmt.bindNull(10)
                stmt.bindString(11, task.state.wire)
                if (task.errorMessage != null) stmt.bindString(12, task.errorMessage) else stmt.bindNull(12)
                stmt.bindLong(13, if (task.deleteAfterUpload) 1L else 0L)
                if (task.mediaModifiedEpoch != null) stmt.bindLong(14, task.mediaModifiedEpoch) else stmt.bindNull(14)
                stmt.bindLong(15, task.createdAt)
                stmt.bindLong(16, task.updatedAt)
                stmt.executeInsert()
            }
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
    }

    @Synchronized
    fun listTransfers(): List<TransferTask> {
        val out = mutableListOf<TransferTask>()
        readableDatabase.rawQuery(
            """
            SELECT id, content_uri, filename, mime_type, total_bytes, destination_folder_id,
                   destination_name, session_uri, bytes_uploaded, drive_file_id, state,
                   error_message, delete_after_upload, media_modified_epoch, created_at, updated_at
            FROM transfer_tasks
            ORDER BY created_at DESC, rowid DESC
            """.trimIndent(),
            null
        ).use { c ->
            while (c.moveToNext()) {
                out.add(cursorToTransfer(c))
            }
        }
        return out
    }

    @Synchronized
    fun getTransfer(id: String): TransferTask? {
        readableDatabase.rawQuery(
            """
            SELECT id, content_uri, filename, mime_type, total_bytes, destination_folder_id,
                   destination_name, session_uri, bytes_uploaded, drive_file_id, state,
                   error_message, delete_after_upload, media_modified_epoch, created_at, updated_at
            FROM transfer_tasks WHERE id = ?
            """.trimIndent(),
            arrayOf(id)
        ).use { c ->
            return if (c.moveToFirst()) cursorToTransfer(c) else null
        }
    }

    @Synchronized
    fun updateTransferProgress(
        id: String,
        state: TransferState,
        bytesUploaded: Long,
        sessionUri: String?,
        driveFileId: String?,
        errorMessage: String?
    ) {
        val values = ContentValues().apply {
            put("state", state.wire)
            put("bytes_uploaded", bytesUploaded)
            if (sessionUri != null) put("session_uri", sessionUri) else putNull("session_uri")
            if (driveFileId != null) put("drive_file_id", driveFileId) else putNull("drive_file_id")
            if (errorMessage != null) put("error_message", errorMessage) else putNull("error_message")
            put("updated_at", nowEpoch())
        }
        writableDatabase.update("transfer_tasks", values, "id = ?", arrayOf(id))
    }

    @Synchronized
    fun bulkPauseTransfers(): Int {
        val values = ContentValues().apply {
            put("state", TransferState.PAUSED.wire)
            put("updated_at", nowEpoch())
        }
        return writableDatabase.update(
            "transfer_tasks",
            values,
            "state IN (?, ?)",
            arrayOf(TransferState.QUEUED.wire, TransferState.UPLOADING.wire)
        )
    }

    @Synchronized
    fun bulkCancelTransfers(): Int {
        val values = ContentValues().apply {
            put("state", TransferState.CANCELLED.wire)
            putNull("session_uri")
            putNull("drive_file_id")
            putNull("error_message")
            put("updated_at", nowEpoch())
        }
        return writableDatabase.update(
            "transfer_tasks",
            values,
            "state IN (?, ?, ?, ?)",
            arrayOf(
                TransferState.QUEUED.wire,
                TransferState.UPLOADING.wire,
                TransferState.PAUSED.wire,
                TransferState.FAILED.wire
            )
        )
    }

    @Synchronized
    fun bulkRequeueByState(fromState: TransferState): List<TransferTask> {
        val db = writableDatabase
        val tasks = mutableListOf<TransferTask>()
        db.beginTransaction()
        try {
            db.rawQuery(
                """
                SELECT id, content_uri, filename, mime_type, total_bytes, destination_folder_id,
                       destination_name, session_uri, bytes_uploaded, drive_file_id, state,
                       error_message, delete_after_upload, media_modified_epoch, created_at, updated_at
                FROM transfer_tasks
                WHERE state = ?
                ORDER BY created_at ASC, rowid ASC
                """.trimIndent(),
                arrayOf(fromState.wire)
            ).use { c ->
                while (c.moveToNext()) {
                    tasks.add(cursorToTransfer(c))
                }
            }
            if (tasks.isNotEmpty()) {
                val values = ContentValues().apply {
                    put("state", TransferState.QUEUED.wire)
                    putNull("drive_file_id")
                    putNull("error_message")
                    put("updated_at", nowEpoch())
                }
                db.update("transfer_tasks", values, "state = ?", arrayOf(fromState.wire))
            }
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
        return tasks
    }

    @Synchronized
    fun clearCompletedTransfers(): Int {
        return writableDatabase.delete(
            "transfer_tasks",
            "state IN (?, ?, ?)",
            arrayOf(TransferState.COMPLETED.wire, TransferState.SKIPPED.wire, TransferState.CANCELLED.wire)
        )
    }

    @Synchronized
    fun clearCancelledTransfers(): Int {
        return writableDatabase.delete(
            "transfer_tasks",
            "state = ?",
            arrayOf(TransferState.CANCELLED.wire)
        )
    }

    @Synchronized
    fun loadSettings(): AppSettings {
        var maxConcurrency = 2
        var skipDuplicates = true
        var groupByDate = true
        readableDatabase.rawQuery("SELECT key, value FROM settings", null).use { c ->
            while (c.moveToNext()) {
                val k = c.getString(0)
                val v = c.getString(1)
                when (k) {
                    "max_concurrency" -> maxConcurrency = v.toIntOrNull()?.coerceIn(1, 3) ?: 2
                    "skip_duplicates" -> skipDuplicates = v.toBooleanStrictOrNull() ?: true
                    "group_by_date" -> groupByDate = v.toBooleanStrictOrNull() ?: true
                }
            }
        }
        return AppSettings(maxConcurrency, skipDuplicates, groupByDate)
    }

    @Synchronized
    fun saveSettings(settings: AppSettings) {
        val db = writableDatabase
        db.beginTransaction()
        try {
            upsertSetting(db, "max_concurrency", settings.maxConcurrency.coerceIn(1, 3).toString())
            upsertSetting(db, "skip_duplicates", settings.skipDuplicates.toString())
            upsertSetting(db, "group_by_date", settings.groupByDate.toString())
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
    }

    private fun upsertSetting(db: SQLiteDatabase, key: String, value: String) {
        val values = ContentValues().apply {
            put("key", key)
            put("value", value)
        }
        db.insertWithOnConflict("settings", null, values, SQLiteDatabase.CONFLICT_REPLACE)
    }

    private fun cursorToDestination(c: Cursor): Destination = Destination(
        id = c.getString(0),
        folderId = c.getString(1),
        driveName = c.getString(2),
        customLabel = if (c.isNull(3)) null else c.getString(3),
        url = c.getString(4),
        isSharedDrive = c.getInt(5) != 0,
        pinned = c.getInt(6) != 0,
        lastUsedAt = if (c.isNull(7)) null else c.getLong(7),
        createdAt = c.getLong(8)
    )

    private fun cursorToTransfer(c: Cursor): TransferTask = TransferTask(
        id = c.getString(0),
        contentUri = c.getString(1),
        filename = c.getString(2),
        mimeType = c.getString(3),
        totalBytes = c.getLong(4),
        destinationFolderId = c.getString(5),
        destinationName = c.getString(6),
        sessionUri = if (c.isNull(7)) null else c.getString(7),
        bytesUploaded = c.getLong(8),
        driveFileId = if (c.isNull(9)) null else c.getString(9),
        state = TransferState.fromWire(c.getString(10)),
        errorMessage = if (c.isNull(11)) null else c.getString(11),
        deleteAfterUpload = c.getInt(12) != 0,
        mediaModifiedEpoch = if (c.isNull(13)) null else c.getLong(13),
        createdAt = c.getLong(14),
        updatedAt = c.getLong(15)
    )

    companion object {
        private const val DB_NAME = "cabledrive.db"
        private const val DB_VERSION = 1
        fun nowEpoch(): Long = System.currentTimeMillis() / 1000L
    }
}

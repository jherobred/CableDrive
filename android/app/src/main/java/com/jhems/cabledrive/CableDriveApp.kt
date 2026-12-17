package com.jhems.cabledrive

import android.app.Application
import com.jhems.cabledrive.data.CableDriveDb
import com.jhems.cabledrive.data.DriveApiClient
import com.jhems.cabledrive.data.GoogleAuthManager
import com.jhems.cabledrive.data.LocalMediaRepository
import com.jhems.cabledrive.data.ThumbnailCache
import com.jhems.cabledrive.data.TokenVault
import com.jhems.cabledrive.transfer.TransferManager

class CableDriveApp : Application() {
    lateinit var db: CableDriveDb
        private set
    lateinit var vault: TokenVault
        private set
    lateinit var authManager: GoogleAuthManager
        private set
    lateinit var driveClient: DriveApiClient
        private set
    lateinit var localMediaRepo: LocalMediaRepository
        private set
    lateinit var thumbnailCache: ThumbnailCache
        private set
    lateinit var transferManager: TransferManager
        private set

    override fun onCreate() {
        super.onCreate()
        db = CableDriveDb(this)
        vault = TokenVault(this)
        authManager = GoogleAuthManager(vault)
        driveClient = DriveApiClient(authManager)
        localMediaRepo = LocalMediaRepository(this)
        thumbnailCache = ThumbnailCache(this, driveClient)
        transferManager = TransferManager(this, db, driveClient)
    }
}

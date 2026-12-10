package dev.ryanlatimer.whorl

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.content.FileProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI

/**
 * Updating Whorl itself on Android, from the same signed release list the
 * desktop apps read (`latest.txt` on the site; see src/update.rs).
 *
 * The list's signature is verified on desktop, where the new program then
 * replaces the running one by itself. Here the download is fetched over
 * HTTPS, checked against the hash the list names, and handed to the system
 * installer — which only installs it over an existing Whorl signed with the
 * same key, so the signature that matters is Android's own.
 */
class AppUpdater(private val context: Context) {

    /** The newest release for this device, or null when this copy is newest. */
    suspend fun latest(currentVersion: String): Release? = withContext(Dispatchers.IO) {
        val text = fetch("$SITE/latest.txt", timeoutMs = 30_000).toString(Charsets.UTF_8)
        SyncLogic.parseLatest(text, "android")
            ?.takeIf { SyncLogic.isNewerVersion(it.version, currentVersion) }
    }

    /**
     * Downloads [release]'s APK and checks it against the list's hash.
     * Throws [IOException] (with a sentence for Settings) when it doesn't arrive whole.
     */
    suspend fun download(release: Release): File = withContext(Dispatchers.IO) {
        val bytes = fetch("$SITE/${release.file}", timeoutMs = 300_000)
        if (SyncLogic.sha256Hex(bytes) != release.sha256) {
            throw IOException("Something arrived damaged. Check again in a moment.")
        }
        val folder = File(context.cacheDir, "updates").apply { mkdirs() }
        val apk = File(folder, "whorl-android.apk")
        apk.writeBytes(bytes)
        apk
    }

    /**
     * Opens the system installer for [apk]. False when Android first sends
     * the user to allow installs from Whorl (no permission yet).
     */
    fun install(apk: File): Boolean {
        if (Build.VERSION.SDK_INT >= 26 && !context.packageManager.canRequestPackageInstalls()) {
            val intent = Intent(
                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                Uri.parse("package:${context.packageName}"),
            ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            context.startActivity(intent)
            return false
        }
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", apk)
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        context.startActivity(intent)
        return true
    }

    private fun fetch(url: String, timeoutMs: Int): ByteArray {
        val connection = (URI(url).toURL().openConnection() as HttpURLConnection).apply {
            connectTimeout = timeoutMs
            readTimeout = timeoutMs
            instanceFollowRedirects = true
        }
        try {
            if (connection.responseCode != HttpURLConnection.HTTP_OK) {
                throw IOException("the site answered ${connection.responseCode}")
            }
            return connection.inputStream.use { it.readBytes() }
        } finally {
            connection.disconnect()
        }
    }

    companion object {
        const val SITE = "https://ryanlatimer.dev/whorl"
    }
}

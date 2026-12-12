package dev.ryanlatimer.whorl

import android.content.Context
import android.os.Build
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.security.MessageDigest
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter

/** Server URL, token and vault name, as typed in Settings. */
data class SyncConfig(val url: String, val token: String, val vaultName: String)

/** One path's server-side change, as the changes endpoint reports it. */
data class ServerChange(val path: String, val hash: String?)

/** One line of the release list (`latest.txt`): a system's download, at the hash it names. */
data class Release(val version: String, val file: String, val sha256: String)

/** What `GET /api/server` answers (SYNC.md): the server's version and update state. */
data class ServerInfo(val version: String, val updating: Boolean, val latest: String?, val error: String?)

/** What one pull entry needs, given the base, local and server hashes. */
enum class PullAction { ApplyServer, AlreadyEqual, Conflict, ProtectedConflict, Defer }

/** What one path needs in the push phase. */
enum class PushAction { Put, Delete, None }

/**
 * The sync decisions (SYNC.md), kept free of Android and the network so they
 * can be tested on the JVM.
 */
object SyncLogic {
    private val conflictWhen: DateTimeFormatter = DateTimeFormatter.ofPattern("yyyy-MM-dd HH.mm")

    private fun hex(bytes: ByteArray): String = bytes.joinToString("") { "%02x".format(it) }

    fun sha256Hex(bytes: ByteArray): String =
        hex(MessageDigest.getInstance("SHA-256").digest(bytes))

    fun sha256Hex(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buffer = ByteArray(8192)
            while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                digest.update(buffer, 0, read)
            }
        }
        return hex(digest.digest())
    }

    /** Whether [path] (vault-relative, `/` between parts) is one that syncs (SYNC.md). */
    fun isSyncPath(path: String): Boolean {
        if (path == ".whorl-lock") return true
        if (path.isEmpty() || path.contains('\\') || path.contains('\u0000')) return false
        val segments = path.split("/")
        // A folder's marker is the one hidden name that syncs, never inside a hidden folder.
        val marker = isFolderMarker(path) && segments.size >= 2
        if ((if (marker) segments.dropLast(1) else segments).any {
                it.isEmpty() || it.startsWith(".") || it.toByteArray(Charsets.UTF_8).size > 255
            }) return false
        if (marker) return true
        val name = segments.last()
        if (name.endsWith(".part") || name.endsWith(".tmp")) return false
        if (segments.size > 1 && segments.first() == "Attachments") return true
        return name.endsWith(".whorl")
    }

    /** Whether [path] is a folder's marker (`Notes/Kitchen/.folder`). */
    fun isFolderMarker(path: String): Boolean = path.substringAfterLast('/') == FOLDER_MARKER

    /**
     * Writes a missing marker into every folder in Notes, at any depth, so folders made before
     * markers (or by a file manager) sync too. Returns the vault-relative paths written.
     */
    fun writeFolderMarkers(root: File): List<String> {
        val notes = File(root, "Notes")
        val written = mutableListOf<String>()
        val walk = notes.walkTopDown().onEnter { it == notes || (!it.name.startsWith(".") && !isLink(it)) }
        for (dir in walk) {
            if (dir == notes || !dir.isDirectory) continue
            val marker = File(dir, FOLDER_MARKER)
            if (!marker.exists() && runCatching { marker.createNewFile() }.getOrDefault(false)) {
                written += "Notes/" + marker.relativeTo(notes).invariantSeparatorsPath
            }
        }
        return written
    }

    /**
     * Removes [path] from the vault (already gone is fine), then the folders that leaves empty,
     * walking up, as desktop's `delete_local`: never `Notes`, `Deleted`, `Attachments` or any
     * other top-level folder, nor the vault itself. A folder still holding its marker isn't empty.
     * False when the file couldn't be removed.
     */
    fun deleteLocal(root: File, path: String): Boolean {
        val file = File(root, path)
        if (file.exists() && !file.delete()) return false
        var dir = file.parentFile
        while (dir != null && dir != root && dir.parentFile != root && dir.path.startsWith(root.path + File.separator)) {
            if (dir.list()?.isEmpty() != true || !dir.delete()) break
            dir = dir.parentFile
        }
        return true
    }

    /** Every synced file under [root], by vault-relative path. */
    fun collectLocalFiles(root: File): Map<String, File> {
        val out = mutableMapOf<String, File>()
        fun walk(dir: File, prefix: String) {
            val children = dir.listFiles() ?: return
            for (child in children) {
                val path = if (prefix.isEmpty()) child.name else "$prefix/${child.name}"
                if (child.isDirectory) {
                    // Never through a linked folder: it could loop or leave the vault.
                    if (!isLink(child) && child.name != ".history" && child.name != ".sync") walk(child, path)
                } else if (child.isFile && isSyncPath(path)) {
                    out[path] = child
                }
            }
        }
        if (root.isDirectory) walk(root, "")
        return out
    }

    /** Local hashes for every synced file that is still there to be hashed. */
    fun localHashes(root: File): Map<String, String> =
        collectLocalFiles(root).mapNotNull { (path, file) ->
            runCatching { path to sha256Hex(file) }.getOrNull()
        }.toMap()

    /**
     * The pull decision for one path. A null hash means the file is absent
     * (or, for base, never synced). When the page is being edited and both
     * sides changed, the server's version becomes the copy and the local
     * text goes up on the push that follows ([PullAction.ProtectedConflict]);
     * when the local copy is unchanged and the page is being edited, the
     * change is put off until the page is left alone ([PullAction.Defer]).
     */
    fun pullDecision(base: String?, local: String?, server: String?, edited: Boolean): PullAction {
        if (local == server) return PullAction.AlreadyEqual
        if (edited) return if (local == base) PullAction.Defer else PullAction.ProtectedConflict
        return if (local == base) PullAction.ApplyServer else PullAction.Conflict
    }

    fun pushDecision(base: String?, local: String?): PushAction = when {
        local == base -> PushAction.None
        local == null -> PushAction.Delete
        else -> PushAction.Put
    }

    /**
     * The rev to save after a pull: a changes answer's rev, and the only place
     * the saved rev ever moves (SYNC.md). A push answer's rev may already cover
     * a change that landed before our push and that we have not seen, so it
     * never moves the saved rev; the pull that confirms a push brings it up to
     * date instead. While an entry is deferred, the saved rev must not move
     * past it at all.
     */
    fun revAfterPull(savedRev: Long, changesRev: Long, deferred: Boolean): Long =
        if (deferred) savedRev else maxOf(savedRev, changesRev)

    /**
     * Whether another pull-then-push round should follow this one: after a
     * push went up, a confirming pull (since the last changes rev) catches up
     * and brings in anything that landed while the push was in flight; after
     * a push stopped on a 409, the next pull is what sorts the conflict out.
     */
    fun anotherRound(pushed: Boolean, stoppedByConflict: Boolean): Boolean =
        pushed || stoppedByConflict

    /** Percent-encode one URL path segment, keeping the unreserved characters. */
    fun encodeSegment(segment: String): String {
        val out = StringBuilder()
        for (byte in segment.toByteArray(Charsets.UTF_8)) {
            val c = byte.toInt()
            val ch = c.toChar()
            if (ch in 'A'..'Z' || ch in 'a'..'z' || ch in '0'..'9' || ch == '-' || ch == '.' || ch == '_' || ch == '~') {
                out.append(ch)
            } else {
                out.append('%').append("%02X".format(c and 0xFF))
            }
        }
        return out.toString()
    }

    /** A vault-relative path as a URL path, each part encoded. */
    fun encodePath(path: String): String = path.split("/").joinToString("/") { encodeSegment(it) }

    /** About how many file bytes one batched request carries (SYNC.md). */
    const val BATCH_BYTES: Int = 4 * 1024 * 1024

    /**
     * Greedy groups of op indexes totalling at most [limit] file bytes;
     * one op over the limit gets a group of its own.
     */
    fun writeChunks(sizes: List<Int>, limit: Int = BATCH_BYTES): List<List<Int>> {
        val chunks = mutableListOf<MutableList<Int>>()
        var total = 0
        for ((index, size) in sizes.withIndex()) {
            if (chunks.isEmpty() || (chunks.last().isNotEmpty() && total + size > limit)) {
                chunks.add(mutableListOf())
                total = 0
            }
            chunks.last().add(index)
            total += size
        }
        return chunks
    }

    /** The vault rev as an ETag (`"rev-M"`, SYNC.md). */
    fun etagOf(rev: Long): String = "\"rev-$rev\""

    /** The rev an ETag names, or null if it isn't one. */
    fun revOfEtag(etag: String?): Long? {
        val unquoted = etag?.trim()?.removeSurrounding("\"") ?: return null
        return unquoted.removePrefix("rev-").toLongOrNull()
    }

    /** Whether polling with [sentEtag] at [since] is the server's 304 case. */
    fun pollNotModified(since: Long, sentEtag: String?): Boolean = revOfEtag(sentEtag) == since

    fun encodeBase64(bytes: ByteArray): String = java.util.Base64.getEncoder().encodeToString(bytes)

    fun decodeBase64(text: String): ByteArray = java.util.Base64.getDecoder().decode(text)

    /** [bytes] gunzipped when [encoding] says so, as they are otherwise. */
    fun gunzipIfGzip(bytes: ByteArray, encoding: String?): ByteArray {
        if (encoding == null || !encoding.split(',').any { it.trim().substringBefore(';').equals("gzip", true) }) {
            return bytes
        }
        return java.util.zip.GZIPInputStream(bytes.inputStream()).use { it.readBytes() }
    }

    /** Letters and digits in any script, spaces, `-` and `_`, with a letter or digit somewhere. */
    fun isValidVaultName(name: String): Boolean =
        name.any { it.isLetterOrDigit() } &&
            name.all { it.isLetterOrDigit() || it == ' ' || it == '-' || it == '_' }

    private fun hostOf(url: String): String? =
        runCatching { URI(url.trim()).host?.lowercase()?.removePrefix("[")?.removeSuffix("]") }.getOrNull()

    fun isLocalHost(url: String): Boolean =
        hostOf(url) in setOf("localhost", "127.0.0.1", "::1", "10.0.2.2")

    /** Plain http is only for a server on this device (or the emulator's host). */
    fun cleartextAllowed(url: String): Boolean {
        val scheme = runCatching { URI(url.trim()).scheme?.lowercase() }.getOrNull() ?: return false
        return scheme == "https" || (scheme == "http" && isLocalHost(url))
    }

    /** A path the server gave us that stays inside the vault. */
    fun isSafeRelativePath(path: String): Boolean {
        if (path.isEmpty() || path.startsWith("/") || path.contains('\\') || path.contains('\u0000')) return false
        return path.split("/").none { it.isEmpty() || it == "." || it == ".." }
    }

    /**
     * The base map as text: a `#v2` line, then one `hash path` line each.
     * Backslashes and newlines in paths are escaped, so no path can split
     * into an invented entry. A base saved before escaping still reads.
     */
    fun encodeBase(base: Map<String, String>): String =
        (listOf("#v2") + base.entries.sortedBy { it.key }.map { "${it.value} ${escapePath(it.key)}" })
            .joinToString("\n")

    fun decodeBase(text: String?): Map<String, String> {
        if (text.isNullOrBlank()) return emptyMap()
        val lines = text.lines()
        val escaped = lines.firstOrNull() == "#v2"
        val out = mutableMapOf<String, String>()
        for (line in if (escaped) lines.drop(1) else lines) {
            val split = line.indexOf(' ')
            if (split > 0 && split < line.lastIndex) {
                val path = line.substring(split + 1)
                out[if (escaped) unescapePath(path) else path] = line.substring(0, split)
            }
        }
        return out
    }

    private fun escapePath(path: String): String =
        path.replace("\\", "\\\\").replace("\n", "\\n").replace("\r", "\\r")

    private fun unescapePath(path: String): String =
        Regex("\\\\(.)").replace(path) { match ->
            when (match.groupValues[1]) {
                "n" -> "\n"
                "r" -> "\r"
                "\\" -> "\\"
                else -> match.value
            }
        }

    /**
     * The page's own title, for naming a conflict copy (SYNC.md): a day by its
     * ISO date, a page starting with a `# ` heading by that heading, anything
     * else (sealed pages have no text here) by its file name without `.whorl`.
     */
    fun pageTitle(path: String, sourceText: String?): String {
        val stem = path.substringAfterLast('/').removeSuffix(".whorl")
        val isDay = !path.contains('/') &&
            runCatching { java.time.LocalDate.parse(stem) }.isSuccess
        if (isDay || sourceText == null) return stem
        val start = sourceText.trimStart('\uFEFF', '\n', '\r')
        if (start.startsWith("# ")) {
            val title = start.substring(2).substringBefore('\n').trim()
            if (title.isNotEmpty()) return title
        }
        return stem
    }

    fun conflictStamp(device: String, when_: LocalDateTime): String =
        "conflict ${sanitizedDevice(device)} ${when_.format(conflictWhen)}"

    fun conflictTitle(pageTitle: String, device: String, when_: LocalDateTime): String =
        "$pageTitle (${conflictStamp(device, when_)})"

    fun sanitizedDevice(device: String): String {
        val plain = device.map { if (it.isISOControl() || "/\\:*?\"<>|".contains(it)) ' ' else it }
            .joinToString("").trim().split(Regex("\\s+")).filter { it.isNotEmpty() }
            .joinToString(" ").take(30).trim()
        return plain.ifEmpty { "Android" }
    }

    /**
     * The release `latest.txt` names for [system] (`android`, `server`, …):
     * a `version X.Y.Z` line, then `<system> <sha256> <file>` per system.
     * Null when the list doesn't read that way. The signature over the list
     * is the desktop updater's check; here HTTPS carries it and the file's
     * hash below is verified against this line (see Update.kt).
     */
    fun parseLatest(text: String, system: String): Release? {
        val lines = text.lines()
        val version = lines.firstOrNull { it.startsWith("version ") }?.removePrefix("version ")?.trim()
            ?.takeIf { versionParts(it) != null } ?: return null
        val parts = lines.firstOrNull { it.startsWith("$system ") }?.removePrefix("$system ")?.trim()
            ?.split(Regex("\\s+")) ?: return null
        if (parts.size != 2) return null
        val (sha256, file) = parts
        if (!file.startsWith("whorl-") || file.contains('/') || file.contains('\\')) return null
        return Release(version, file, sha256.lowercase())
    }

    /** Whether [candidate] is a newer three-part version than [current]. */
    fun isNewerVersion(candidate: String, current: String): Boolean {
        val a = versionParts(candidate) ?: return false
        val b = versionParts(current) ?: return true
        return a.zip(b).firstOrNull { (x, y) -> x != y }?.let { (x, y) -> x > y } ?: false
    }

    private fun versionParts(v: String): List<Long>? =
        v.split('.').map { it.toLongOrNull() ?: return null }.takeIf { it.size == 3 }
}

/** The vault-relative path of the page a [PageRef] opens, for comparing with sync's. */
fun vaultPathOf(ref: PageRef): String = when (ref) {
    is PageRef.Day -> "${ref.date}.whorl"
    is PageRef.Note -> "Notes/${ref.path}"
}

private class SyncFailure(message: String) : Exception(message)

/**
 * Syncs the vault with one server (SYNC.md). State lives in the `whorl_sync`
 * preferences, outside the synced files; the base map and rev are kept per
 * vault name, since they are only true of the vault they were taken from.
 */
class SyncController(private val context: Context, val vault: Vault) {
    private val prefs = context.getSharedPreferences("whorl_sync", Context.MODE_PRIVATE)
    private val mutex = Mutex()

    var status by mutableStateOf(
        prefs.getString("last_status", null) ?: "Not set up",
    )
        private set
    var syncing by mutableStateOf(false)
        private set

    /** What Settings says about updating the server, in the same plain sentences. */
    var serverStatus by mutableStateOf("Not checked")
        private set
    var serverBusy by mutableStateOf(false)
        private set
    /** The server has no update endpoints: it predates updating itself. */
    var serverTooOld by mutableStateOf(false)
        private set

    fun config(): SyncConfig = SyncConfig(
        url = prefs.getString("server_url", "") ?: "",
        token = prefs.getString("token", "") ?: "",
        vaultName = prefs.getString("vault_name", "Journal") ?: "Journal",
    )

    fun saveConfig(config: SyncConfig) {
        // Rev and base are only true of the server they were taken from: a new
        // server under the same vault name starts again from rev 0, so nothing
        // there is skipped and nothing here is a first-sync conflict but keeps.
        val vaultName = config.vaultName.trim().ifEmpty { "Journal" }
        val oldUrl = prefs.getString("server_url", "") ?: ""
        val edit = prefs.edit()
            .putString("server_url", config.url.trim())
            .putString("token", config.token.trim())
            .putString("vault_name", vaultName)
        if (oldUrl.trim().trimEnd('/') != config.url.trim().trimEnd('/')) {
            edit.remove("rev_$vaultName").remove("base_$vaultName").remove("etag_$vaultName")
        }
        edit.apply()
    }

    private class ServerTooOld : Exception()

    private fun usableConfig(): SyncConfig? {
        val config = config()
        if (config.url.isBlank() || config.token.isBlank()) {
            serverStatus = "Set up sync above"
            return null
        }
        if (!SyncLogic.cleartextAllowed(config.url)) {
            serverStatus = "Use https here — http is only for a server on this device."
            return null
        }
        return config
    }

    private fun serverUrl(config: SyncConfig, rest: String): String =
        "${config.url.trimEnd('/')}/api/$rest"

    private fun JSONObject.text(key: String): String? =
        if (isNull(key)) null else optString(key).ifEmpty { null }

    /** `GET /api/server` (SYNC.md). Throws [ServerTooOld] on a 404. */
    private fun fetchServerInfo(config: SyncConfig): ServerInfo {
        val (code, body, _) = request(config, "GET", serverUrl(config, "server"))
        if (code == 404) throw ServerTooOld()
        if (code != 200) throw failure(code)
        val json = runCatching { JSONObject(body.toString(Charsets.UTF_8)) }.getOrNull()
        val version = json?.text("version")
        if (version == null || !json.has("updating")) {
            throw SyncFailure("The server sent something Whorl couldn’t read. Sync again.")
        }
        return ServerInfo(version, json.optBoolean("updating"), json.text("latest"), json.text("error"))
    }

    private fun updatingTo(latest: String?) = latest?.let { "Updating to $it…" } ?: "Updating…"

    /** Runs [block] off the main thread, saying in [serverStatus] how it went. */
    private suspend fun askServer(block: (SyncConfig) -> String) {
        if (serverBusy) return
        val config = usableConfig() ?: return
        serverBusy = true
        serverStatus = "Checking…"
        serverStatus = try {
            withContext(Dispatchers.IO) { block(config) }.also { serverTooOld = false }
        } catch (e: ServerTooOld) {
            serverTooOld = true
            "Too old to update itself — update it on its host once"
        } catch (e: SyncFailure) {
            e.message ?: "The server couldn’t finish that. Try again in a moment."
        } catch (e: IOException) {
            "Couldn’t reach the server."
        } catch (e: Exception) {
            "The server couldn’t finish that. Try again in a moment."
        } finally {
            serverBusy = false
        }
    }

    /** Asks the server its version (run when Settings opens). */
    suspend fun checkServer() = askServer { config ->
        val info = fetchServerInfo(config)
        when {
            info.updating -> updatingTo(info.latest)
            info.error != null -> info.error
            else -> "Version ${info.version}"
        }
    }

    /**
     * Asks the server to update itself, then polls `GET /api/server` until
     * its version changes (it is away while it replaces itself), it says why
     * it couldn't, or the polling gives up. True when the server is on the newest version.
     */
    suspend fun updateServer(): Boolean {
        var good = false
        askServer { config -> runServerUpdate(config) { good = true } }
        return good
    }

    private fun runServerUpdate(config: SyncConfig, onGood: () -> Unit): String {
        val (code, body, _) = request(config, "POST", serverUrl(config, "update"))
        val json = runCatching { JSONObject(body.toString(Charsets.UTF_8)) }.getOrNull()
        when (code) {
            200 -> {
                onGood()
                return json?.text("version")?.let { "Version $it · newest" } ?: "Up to date"
            }
            202 -> {}
            404 -> throw ServerTooOld()
            502 -> throw SyncFailure(json?.text("error") ?: "The server couldn’t check for an update. Try again in a moment.")
            else -> throw failure(code)
        }
        val from = json?.text("version")
        serverStatus = updatingTo(json?.text("latest"))
        repeat(100) {
            // A blocking pause on this IO thread, as the fetches block it too.
            Thread.sleep(3_000)
            // Away (or a tunnel's 502) while it restarts: expected, keep polling.
            val info = runCatching { fetchServerInfo(config) }.getOrNull() ?: return@repeat
            if (info.version != from) {
                onGood()
                return "Updated to ${info.version}"
            }
            if (!info.updating) return info.error ?: "The server stopped updating without a new version"
            serverStatus = updatingTo(info.latest)
        }
        return "Still updating — give it a minute, then check again"
    }

    /** Whether the last sync got all the way through. */
    @Volatile
    var synced = false
        private set

    private fun revOf(vaultName: String): Long = prefs.getLong("rev_$vaultName", 0L)

    private fun baseOf(vaultName: String): MutableMap<String, String> =
        SyncLogic.decodeBase(prefs.getString("base_$vaultName", null)).toMutableMap()

    /** Saves [rev] and [base] for [config]'s vault — unless the settings moved to another server mid-sync. */
    private fun saveState(config: SyncConfig, rev: Long, base: Map<String, String>) {
        val storedUrl = (prefs.getString("server_url", "") ?: "").trim().trimEnd('/')
        if (storedUrl != config.url.trim().trimEnd('/')) return
        prefs.edit()
            .putLong("rev_${config.vaultName}", rev)
            .putString("base_${config.vaultName}", SyncLogic.encodeBase(base))
            .apply()
    }

    private fun showStatus(text: String) {
        status = text
        prefs.edit().putString("last_status", text).apply()
    }

    private fun deviceName(): String {
        val model = listOf(Build.MANUFACTURER, Build.MODEL)
            .mapNotNull { it?.trim() }.filter { it.isNotEmpty() }.joinToString(" ")
        return model.ifEmpty { "Android" }
    }

    /**
     * One full sync: pull, then push. [editedPath] is the vault-relative path
     * of the page being written in, if any. Returns the paths whose files
     * were written or removed, so the caller can refresh what is on screen.
     */
    suspend fun syncNow(editedPath: String?): Set<String> = withContext(Dispatchers.IO) {
        mutex.withLock {
            synced = false
            val config = config()
            if (config.url.isBlank() || config.token.isBlank()) {
                showStatus("Not set up")
                return@withContext emptySet<String>()
            }
            if (!SyncLogic.isValidVaultName(config.vaultName)) {
                showStatus("Vault names can hold letters, numbers, spaces, - and _.")
                return@withContext emptySet<String>()
            }
            if (!SyncLogic.cleartextAllowed(config.url)) {
                showStatus("Use https here — http is only for a server on this device.")
                return@withContext emptySet<String>()
            }
            syncing = true
            takesFolders = null
            showStatus("Syncing…")
            val changed = mutableSetOf<String>()
            try {
                // A 409 on push means the server moved under us, and a push
                // that went up needs a confirming pull: either way, pull again.
                var round = 0
                var again = false
                while (round < 4) {
                    round++
                    again = syncRound(config, editedPath, changed)
                    if (!again) break
                }
                if (again) {
                    showStatus("The server changed while syncing — sync again in a moment.")
                } else {
                    val time = LocalDateTime.now().format(DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm"))
                    showStatus("Last synced $time")
                    synced = true
                }
            } catch (e: SyncFailure) {
                showStatus(e.message ?: "Sync didn’t finish. Try again in a moment.")
            } catch (e: IOException) {
                showStatus("Offline")
            } catch (e: Exception) {
                showStatus("Sync didn’t finish. Try again in a moment.")
            } finally {
                syncing = false
            }
            changed
        }
    }

    /** Returns true when another round should follow (see [SyncLogic.anotherRound]). */
    private fun syncRound(config: SyncConfig, editedPath: String?, changed: MutableSet<String>): Boolean {
        // The settings are saved as they are typed: a sync begun under one
        // config must not carry on under another (a vault switched mid-sync).
        if (config() != config) throw SyncFailure("The sync settings changed mid-sync — sync again.")
        val vaultName = config.vaultName
        var rev = revOf(vaultName)
        val base = baseOf(vaultName)
        val changes = getChanges(config, rev)
        // The server's rev only counts up: a lower one is a fresh vault (or a
        // different server) under this name. Start again from rev 0 rather
        // than skipping its files for good and meeting 409s it cannot resolve.
        if (changes.rev < rev) {
            saveState(config, 0, emptyMap())
            return true
        }
        var deferred = false

        // Decide everything first (hashes taken now), then fetch the files
        // that need fetching in batches, then apply them in order.
        val pending = mutableListOf<Triple<String, String?, PullAction>>()
        for (change in changes.files) {
            val path = change.path
            if (!SyncLogic.isSafeRelativePath(path) || !SyncLogic.isSyncPath(path)) continue
            val file = File(vault.root, path)
            val localHash = if (file.isFile) runCatching { SyncLogic.sha256Hex(file) }.getOrNull() else null
            when (val action = SyncLogic.pullDecision(base[path], localHash, change.hash, path == editedPath)) {
                PullAction.AlreadyEqual -> setBase(base, path, change.hash)
                PullAction.Defer -> deferred = true
                else -> pending += Triple(path, change.hash, action)
            }
            saveState(config, rev, base)
        }
        val bodies = batchDownload(
            config,
            pending.filter { it.second != null }.map { it.first },
            pending.associate { it.first to it.second },
        )
        for ((path, hash, action) in pending) {
            val file = File(vault.root, path)
            when (action) {
                PullAction.ApplyServer -> {
                    applyBytes(file, hash, bodies[path])
                    setBase(base, path, hash)
                    changed += path
                }
                PullAction.Conflict -> {
                    if (file.isFile) {
                        runCatching { file.readBytes() }.getOrNull()?.let { bytes ->
                            writeConflictCopy(path, bytes)?.let { changed += it }
                        }
                    }
                    applyBytes(file, hash, bodies[path])
                    setBase(base, path, hash)
                    changed += path
                }
                PullAction.ProtectedConflict -> {
                    val serverBytes = if (hash == null) null else bodies[path]
                    if (serverBytes != null) writeConflictCopy(path, serverBytes)?.let { changed += it }
                    setBase(base, path, hash)
                }
                else -> {}
            }
            saveState(config, rev, base)
        }
        rev = SyncLogic.revAfterPull(rev, changes.rev, deferred)
        saveState(config, rev, base)

        // Push whatever differs from base, including the conflict copies just made.
        // A push answer's rev is never saved (see SyncLogic.revAfterPull): the
        // confirming round's pull does that, and also brings in any change that
        // landed while these pushes were in flight.
        SyncLogic.writeFolderMarkers(vault.root)
        val local = SyncLogic.localHashes(vault.root)
        val ops = mutableListOf<Triple<String, String?, ByteArray?>>()
        for (path in (base.keys + local.keys).sorted()) {
            when (SyncLogic.pushDecision(base[path], local[path])) {
                PushAction.None -> continue
                PushAction.Put -> {
                    val bytes = runCatching { File(vault.root, path).readBytes() }.getOrNull() ?: continue
                    ops += Triple(path, base[path], bytes)
                }
                PushAction.Delete -> ops += Triple(path, base[path], null)
            }
        }
        // An older server turns down a whole batch with a folder marker in it: leave them here.
        if (ops.any { SyncLogic.isFolderMarker(it.first) } && !serverTakesFolders(config)) {
            ops.removeAll { SyncLogic.isFolderMarker(it.first) }
        }
        val outcomes = batchUpload(config, ops)
        var pushed = false
        var stoppedByConflict = false
        for ((op, ok) in ops.zip(outcomes)) {
            val (path, _, bytes) = op
            if (!ok) {
                stoppedByConflict = true
                continue
            }
            if (bytes != null) base[path] = SyncLogic.sha256Hex(bytes) else base.remove(path)
            pushed = true
            saveState(config, rev, base)
        }
        saveState(config, rev, base)
        return SyncLogic.anotherRound(pushed, stoppedByConflict)
    }

    /** Whether the server syncs folder markers, asked at most once a sync (SYNC.md). */
    private var takesFolders: Boolean? = null

    private fun serverTakesFolders(config: SyncConfig): Boolean = takesFolders ?: runCatching {
        val (code, body, _) = request(config, "GET", serverUrl(config, "server"))
        code == 200 && JSONObject(body.toString(Charsets.UTF_8)).optBoolean("folders", false)
    }.getOrDefault(false).also { takesFolders = it }

    private fun setBase(base: MutableMap<String, String>, path: String, hash: String?) {
        if (hash == null) base.remove(path) else base[path] = hash
    }

    private data class Changes(val rev: Long, val files: List<ServerChange>, val etag: String = "")

    private fun getChanges(config: SyncConfig, since: Long): Changes {
        val sentEtag = prefs.getString("etag_${config.vaultName}", "") ?: ""
        val url = "${config.url.trimEnd('/')}/api/v/${SyncLogic.encodeSegment(config.vaultName)}" +
            "/changes?since=$since"
        val extra = if (sentEtag.isEmpty()) emptyMap() else mapOf("If-None-Match" to sentEtag)
        val (code, body, headers) = request(config, "GET", url, extra = extra)
        if (code == 304) {
            // Nothing new: the server's rev is the one we polled with.
            return Changes(since, emptyList(), headers["etag"] ?: sentEtag)
        }
        if (code != 200) throw failure(code)
        headers["etag"]?.let { prefs.edit().putString("etag_${config.vaultName}", it).apply() }
        val json = runCatching { JSONObject(body.toString(Charsets.UTF_8)) }
            .getOrElse { throw SyncFailure("The server sent something Whorl couldn’t read. Sync again.") }
        val files = mutableListOf<ServerChange>()
        val array = json.optJSONArray("files")
        if (array != null) {
            for (i in 0 until array.length()) {
                val item = array.optJSONObject(i) ?: continue
                val path = item.optString("path", "")
                val hash = if (item.isNull("hash")) null else item.optString("hash").ifEmpty { null }
                if (path.isNotEmpty()) files += ServerChange(path, hash)
            }
        }
        return Changes(json.optLong("rev", since), files, headers["etag"] ?: sentEtag)
    }

    private fun filesUrl(config: SyncConfig): String =
        "${config.url.trimEnd('/')}/api/v/${SyncLogic.encodeSegment(config.vaultName)}/files"

    private fun writesUrl(config: SyncConfig): String =
        "${config.url.trimEnd('/')}/api/v/${SyncLogic.encodeSegment(config.vaultName)}/writes"

    /**
     * The bytes for every path in [paths] (checked against [expected]), in
     * batches past the server's cap; one file at a time on a 404 (an older
     * server), as [download] alone before.
     */
    private fun batchDownload(
        config: SyncConfig,
        paths: List<String>,
        expected: Map<String, String?>,
    ): Map<String, ByteArray?> {
        val out = mutableMapOf<String, ByteArray?>()
        var remaining = paths
        while (remaining.isNotEmpty()) {
            val ask = JSONObject().put("paths", JSONArray(remaining))
            val (code, body, _) = request(
                config, "POST", filesUrl(config), ask.toString().toByteArray(Charsets.UTF_8),
                extra = mapOf("Content-Type" to "application/json"),
            )
            if (code == 404) {
                for (path in remaining) out[path] = download(config, path, expected[path])
                break
            }
            if (code != 200) throw failure(code)
            val json = runCatching { JSONObject(body.toString(Charsets.UTF_8)) }
                .getOrElse { throw SyncFailure("The server sent something Whorl couldn’t read. Sync again.") }
            val files = json.optJSONArray("files")
                ?: throw SyncFailure("The server sent something Whorl couldn’t read. Sync again.")
            if (files.length() == 0) {
                // The first file alone is over the server's cap: fetch it singly.
                val path = remaining.first()
                out[path] = download(config, path, expected[path])
                remaining = remaining.drop(1)
                continue
            }
            if (files.length() > remaining.size) {
                throw SyncFailure("The server sent something Whorl couldn’t read. Sync again.")
            }
            for (i in 0 until files.length()) {
                val item = files.optJSONObject(i)
                    ?: throw SyncFailure("The server sent something Whorl couldn’t read. Sync again.")
                val path = item.optString("path", "")
                if (path != remaining[i]) {
                    throw SyncFailure("The server sent something Whorl couldn’t read. Sync again.")
                }
                val hash = if (item.isNull("hash")) null else item.optString("hash").ifEmpty { null }
                val bytes = if (item.isNull("body")) null else runCatching {
                    SyncLogic.decodeBase64(item.optString("body"))
                }.getOrElse { throw SyncFailure("Something arrived damaged from the server. Sync again.") }
                val want = expected[path]
                if (want != null) {
                    if (hash != want || bytes == null) {
                        throw SyncFailure("The server listed a page but didn’t send it. Sync again.")
                    }
                    if (SyncLogic.sha256Hex(bytes) != want) {
                        throw SyncFailure("Something arrived damaged from the server. Sync again.")
                    }
                }
                out[path] = bytes
            }
            remaining = remaining.drop(files.length())
        }
        return out
    }

    /** Writes [bytes] at [file], or deletes it when [hash] is null. */
    private fun applyBytes(file: File, hash: String?, bytes: ByteArray?) {
        if (hash == null) {
            if (!SyncLogic.deleteLocal(vault.root, file.relativeTo(vault.root).invariantSeparatorsPath)) {
                throw SyncFailure("Whorl couldn’t delete a page that’s gone from the server.")
            }
            return
        }
        writeAtomic(file, bytes ?: throw SyncFailure("The server listed a page but didn’t send it. Sync again."))
    }

    /**
     * One outcome per op (true = landed): batches of about 4 MiB, one file
     * at a time on a 404. A conflict doesn't stop the rest (SYNC.md).
     */
    private fun batchUpload(config: SyncConfig, ops: List<Triple<String, String?, ByteArray?>>): List<Boolean> {
        val out = mutableListOf<Boolean>()
        for (chunk in SyncLogic.writeChunks(ops.map { it.third?.size ?: 0 })) {
            val batch = chunk.map { ops[it] }
            val ask = JSONObject().put("ops", JSONArray().apply {
                for ((path, base, bytes) in batch) {
                    put(JSONObject()
                        .put("path", path)
                        .put("base", base ?: JSONObject.NULL)
                        .put("body", bytes?.let { SyncLogic.encodeBase64(it) } ?: JSONObject.NULL))
                }
            })
            val (code, body, _) = request(
                config, "POST", writesUrl(config), ask.toString().toByteArray(Charsets.UTF_8),
                extra = mapOf("Content-Type" to "application/json"),
            )
            if (code == 404) {
                for ((path, base, bytes) in batch) {
                    out += if (bytes != null) upload(config, path, bytes, base) != null
                    else deleteRemote(config, path, base) != null
                }
                continue
            }
            if (code != 200) throw failure(code)
            val json = runCatching { JSONObject(body.toString(Charsets.UTF_8)) }
                .getOrElse { throw SyncFailure("The server sent something Whorl couldn’t read. Sync again.") }
            val results = json.optJSONArray("results")
                ?: throw SyncFailure("The server sent something Whorl couldn’t read. Sync again.")
            if (results.length() != batch.size) {
                throw SyncFailure("The server sent something Whorl couldn’t read. Sync again.")
            }
            for (i in 0 until results.length()) {
                val item = results.optJSONObject(i)
                    ?: throw SyncFailure("The server sent something Whorl couldn’t read. Sync again.")
                out += item.optString("status") == "ok"
            }
        }
        return out
    }

    /** The server's bytes for [path], checked against [expectedHash]; null when absent. */
    private fun download(config: SyncConfig, path: String, expectedHash: String?): ByteArray? {
        if (expectedHash == null) return null
        val url = fileUrl(config, path)
        val (code, body, headers) = request(config, "GET", url)
        // Listed in the changes but not there: fail this sync rather than
        // take the absence as a deletion of the only copy.
        if (code == 404) throw SyncFailure("The server listed a page but didn’t send it. Sync again.")
        if (code != 200) throw failure(code)
        val headerHash = headers["x-hash"]
        if (headerHash != null && headerHash != expectedHash) {
            throw SyncFailure("Something arrived damaged from the server. Sync again.")
        }
        if (SyncLogic.sha256Hex(body) != expectedHash) {
            throw SyncFailure("Something arrived damaged from the server. Sync again.")
        }
        return body
    }

    /** The hash of the bytes sent and the server's rev, or null on a 409. */
    private fun upload(config: SyncConfig, path: String, body: ByteArray, base: String?): Pair<String, Long>? {
        val (code, response, _) = request(
            config, "PUT", fileUrl(config, path), body,
            extra = mapOf("X-Base" to (base ?: "none")),
        )
        if (code == 409) return null
        if (code != 200) throw failure(code)
        return SyncLogic.sha256Hex(body) to revIn(response)
    }

    private fun revIn(body: ByteArray): Long = runCatching {
        JSONObject(body.toString(Charsets.UTF_8)).optLong("rev", -1L)
    }.getOrDefault(-1L)

    /** The server's rev, or null on a 409. */
    private fun deleteRemote(config: SyncConfig, path: String, base: String?): Long? {
        val (code, response, _) = request(
            config, "DELETE", fileUrl(config, path),
            extra = mapOf("X-Base" to (base ?: "none")),
        )
        if (code == 409) return null
        if (code != 200) throw failure(code)
        return revIn(response)
    }

    private fun fileUrl(config: SyncConfig, path: String): String =
        "${config.url.trimEnd('/')}/api/v/${SyncLogic.encodeSegment(config.vaultName)}" +
            "/file/${SyncLogic.encodePath(path)}"

    private fun failure(code: Int): SyncFailure = when (code) {
        401 -> SyncFailure("The server doesn’t recognise this token — check it and sync again.")
        404 -> SyncFailure("The server couldn’t find that — check the server and vault name, then sync again.")
        else -> SyncFailure("The server couldn’t finish that. Try again in a moment.")
    }

    /**
     * One HTTP request (never on the UI thread: called only from sync),
     * returning the code, the body, and the headers by lowercase name.
     */
    private fun request(
        config: SyncConfig,
        method: String,
        url: String,
        body: ByteArray? = null,
        extra: Map<String, String> = emptyMap(),
    ): Triple<Int, ByteArray, Map<String, String>> {
        val connection = (URI(url).toURL().openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = 10_000
            readTimeout = 60_000
            instanceFollowRedirects = false
            setRequestProperty("Authorization", "Bearer ${config.token}")
            setRequestProperty("Accept-Encoding", "gzip")
            for ((name, value) in extra) setRequestProperty(name, value)
            if (body != null) {
                doOutput = true
                setRequestProperty("Content-Type", extra["Content-Type"] ?: "application/octet-stream")
                setFixedLengthStreamingMode(body.size)
            }
        }
        try {
            if (body != null) connection.outputStream.use { it.write(body) }
            val code = connection.responseCode
            val headers = connection.headerFields.entries
                .filter { it.key != null }
                .associate { it.key.lowercase() to it.value.firstOrNull().orEmpty() }
            val stream = if (code in 200..399) connection.inputStream else connection.errorStream
            val raw = stream?.use { it.readBytes() } ?: ByteArray(0)
            val bytes = SyncLogic.gunzipIfGzip(raw, headers["content-encoding"])
            return Triple(code, bytes, headers)
        } finally {
            connection.disconnect()
        }
    }

    private fun writeAtomic(file: File, bytes: ByteArray) {
        file.parentFile?.mkdirs()
        val temp = File(file.parentFile ?: vault.root, file.name + ".part")
        temp.writeBytes(bytes)
        if (!temp.renameTo(file)) {
            file.writeBytes(bytes)
            temp.delete()
        }
    }

    /**
     * A conflict copy of [bytes] from [path]: a note in Notes for a page
     * (SYNC.md), a sibling file beside anything else. Sealed and other
     * non-text bytes are copied as they are.
     */
    private fun writeConflictCopy(path: String, bytes: ByteArray): String? {
        // The lock file is the vault's, not writing: no copy, as on desktop.
        if (path == ".whorl-lock") return null
        val now = LocalDateTime.now()
        if (path.endsWith(".whorl")) {
            val text = decodeText(bytes)
            val title = SyncLogic.conflictTitle(
                SyncLogic.pageTitle(path, text), deviceName(), now,
            )
            val name = vault.freeNoteName(title)
            val target = vault.noteFile(name)
            target.parentFile?.mkdirs()
            if (text != null && !Seal.isSealedPage(bytes)) {
                val body = if (path.startsWith("Notes/")) vault.bodyOf(text) else text
                // In a sealed vault the copy is sealed too, never plain text on disk;
                // locked, the bytes go across as they came and are sealed at unlock.
                if (!vault.writePageText(target, "# $title\n\n$body")) target.writeBytes(bytes)
            } else {
                target.writeBytes(bytes)
            }
            return "Notes/$name"
        }
        val dir = path.substringBeforeLast('/', "")
        val fileName = path.substringAfterLast('/')
        val dot = fileName.lastIndexOf('.')
        val stem = if (dot > 0) fileName.substring(0, dot) else fileName
        val extension = if (dot > 0) fileName.substring(dot) else ""
        val stamp = SyncLogic.conflictStamp(deviceName(), now)
        var candidate = "$stem ($stamp)$extension"
        var n = 2
        fun targetFile(name: String): File =
            if (dir.isEmpty()) File(vault.root, name) else File(File(vault.root, dir), name)
        while (targetFile(candidate).exists()) {
            candidate = "$stem ($stamp) $n$extension"
            n++
        }
        val target = targetFile(candidate)
        target.parentFile?.mkdirs()
        target.writeBytes(bytes)
        return if (dir.isEmpty()) candidate else "$dir/$candidate"
    }

    /** The bytes as text, or null when they are not valid UTF-8 text. */
    private fun decodeText(bytes: ByteArray): String? =
        if (bytes.contains(0)) null else Seal.decodeUtf8(bytes)
}

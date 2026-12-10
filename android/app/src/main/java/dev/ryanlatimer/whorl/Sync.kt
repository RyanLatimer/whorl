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

/** What one pull entry needs, given the base, local and server hashes. */
enum class PullAction { ApplyServer, AlreadyEqual, Conflict, ProtectedConflict, Defer }

/** What one path needs in the push phase. */
enum class PushAction { Put, Delete, None }

/**
 * The sync decisions (SYNC.md), kept free of Android and the network so they
 * can be tested on the JVM.
 */
object SyncLogic {
    private val vaultNameChars = Regex("^[A-Za-z0-9 _-]+$")
    private val dayFile = Regex("\\d{4}-\\d{2}-\\d{2}\\.whorl")
    private val conflictWhen: DateTimeFormatter = DateTimeFormatter.ofPattern("yyyy-MM-dd HH.mm")

    fun sha256Hex(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes)
            .joinToString("") { "%02x".format(it) }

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
        return digest.digest().joinToString("") { "%02x".format(it) }
    }

    /** Whether [path] (vault-relative, `/` between parts) is one that syncs. */
    fun isSyncPath(path: String): Boolean {
        val segments = path.split("/")
        if (segments.any { it == ".history" || it == ".sync" }) return false
        val name = segments.last()
        if (name.endsWith(".part", ignoreCase = true) || name.endsWith(".tmp", ignoreCase = true)) return false
        if (path == ".whorl-lock") return true
        if (segments.size > 1 && segments.first() == "Attachments") return true
        return name.endsWith(".whorl")
    }

    /** Every synced file under [root], by vault-relative path. */
    fun collectLocalFiles(root: File): Map<String, File> {
        val out = mutableMapOf<String, File>()
        fun walk(dir: File, prefix: String) {
            val children = dir.listFiles() ?: return
            for (child in children) {
                val path = if (prefix.isEmpty()) child.name else "$prefix/${child.name}"
                if (child.isDirectory) {
                    if (child.name != ".history" && child.name != ".sync") walk(child, path)
                } else if (child.isFile && isSyncPath(path)) {
                    out[path] = child
                }
            }
        }
        if (root.isDirectory) walk(root, "")
        return out
    }

    /** Local and server hashes for every path we know about. */
    fun localHashes(root: File): Map<String, String> =
        collectLocalFiles(root).mapValues { sha256Hex(it.value) }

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

    fun isValidVaultName(name: String): Boolean = name.isNotBlank() && vaultNameChars.matches(name)

    private fun hostOf(url: String): String? =
        runCatching { URI(url.trim()).host?.lowercase() }.getOrNull()

    fun isLocalHost(url: String): Boolean =
        hostOf(url) in setOf("localhost", "127.0.0.1", "::1", "10.0.2.2")

    /** Plain http is only for a server on this device (or the emulator's host). */
    fun cleartextAllowed(url: String): Boolean {
        val scheme = runCatching { URI(url.trim()).scheme?.lowercase() }.getOrNull() ?: return false
        return scheme == "https" || (scheme == "http" && isLocalHost(url))
    }

    /** A path the server gave us that stays inside the vault. */
    fun isSafeRelativePath(path: String): Boolean {
        if (path.isEmpty() || path.startsWith("/") || path.contains('\\')) return false
        return path.split("/").none { it.isEmpty() || it == "." || it == ".." }
    }

    /** The base map as text: one `hash path` line each, paths may hold spaces. */
    fun encodeBase(base: Map<String, String>): String =
        base.entries.sortedBy { it.key }.joinToString("\n") { "${it.value} ${it.key}" }

    fun decodeBase(text: String?): Map<String, String> {
        if (text.isNullOrBlank()) return emptyMap()
        val out = mutableMapOf<String, String>()
        for (line in text.lines()) {
            val split = line.indexOf(' ')
            if (split > 0 && split < line.lastIndex) out[line.substring(split + 1)] = line.substring(0, split)
        }
        return out
    }

    /** The page's own title, for naming a conflict copy. */
    fun pageTitle(path: String, sourceText: String?): String {
        val name = path.substringAfterLast('/')
        if (path.startsWith("Notes/") && sourceText != null) {
            val first = sourceText.lineSequence().firstOrNull { it.isNotBlank() } ?: ""
            if (first.startsWith("# ")) return first.drop(2).trim()
        }
        return name.removeSuffix(".whorl")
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

    fun isDayPath(path: String): Boolean = '/' !in path && dayFile.matches(path.substringAfterLast('/'))
}

/** The vault-relative path of the page a [PageRef] opens, for comparing with sync's. */
fun vaultPathOf(ref: PageRef): String = when (ref) {
    is PageRef.Day -> "${ref.date}.whorl"
    is PageRef.Note -> "Notes/${ref.fileName}"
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

    fun config(): SyncConfig = SyncConfig(
        url = prefs.getString("server_url", "") ?: "",
        token = prefs.getString("token", "") ?: "",
        vaultName = prefs.getString("vault_name", "Journal") ?: "Journal",
    )

    fun saveConfig(config: SyncConfig) {
        prefs.edit()
            .putString("server_url", config.url.trim())
            .putString("token", config.token.trim())
            .putString("vault_name", config.vaultName.trim().ifEmpty { "Journal" })
            .apply()
    }

    private fun revOf(vaultName: String): Long = prefs.getLong("rev_$vaultName", 0L)

    private fun baseOf(vaultName: String): MutableMap<String, String> =
        SyncLogic.decodeBase(prefs.getString("base_$vaultName", null)).toMutableMap()

    private fun saveState(vaultName: String, rev: Long, base: Map<String, String>) {
        prefs.edit()
            .putLong("rev_$vaultName", rev)
            .putString("base_$vaultName", SyncLogic.encodeBase(base))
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
                showStatus("Use https for this server; http is only for localhost.")
                return@withContext emptySet<String>()
            }
            syncing = true
            showStatus("Syncing…")
            val changed = mutableSetOf<String>()
            try {
                // A 409 on push means the server moved under us: pull again.
                var round = 0
                while (round < 3) {
                    round++
                    if (!syncRound(config, editedPath, changed)) break
                }
                val time = java.time.LocalTime.now().format(DateTimeFormatter.ofPattern("HH:mm"))
                showStatus("Synced at $time")
            } catch (e: SyncFailure) {
                showStatus(e.message ?: "Sync failed")
            } catch (e: IOException) {
                showStatus("Couldn't reach the server")
            } catch (e: Exception) {
                showStatus("Sync failed")
            } finally {
                syncing = false
            }
            changed
        }
    }

    /** Returns true when a push met a 409 and another round should follow. */
    private fun syncRound(config: SyncConfig, editedPath: String?, changed: MutableSet<String>): Boolean {
        val vaultName = config.vaultName
        var rev = revOf(vaultName)
        val base = baseOf(vaultName)
        val changes = getChanges(config, rev)
        var deferred = false

        for (change in changes.files) {
            val path = change.path
            if (!SyncLogic.isSafeRelativePath(path)) continue
            val file = File(vault.root, path)
            val localHash = if (file.isFile) SyncLogic.sha256Hex(file) else null
            val action = SyncLogic.pullDecision(base[path], localHash, change.hash, path == editedPath)
            when (action) {
                PullAction.AlreadyEqual -> setBase(base, path, change.hash)
                PullAction.Defer -> deferred = true
                PullAction.ApplyServer -> {
                    applyServer(config, path, change.hash)
                    setBase(base, path, change.hash)
                    changed += path
                }
                PullAction.Conflict -> {
                    // The local text is kept as a copy before the server's takes its place.
                    if (file.isFile) {
                        changed += writeConflictCopy(path, file.readBytes())
                    }
                    applyServer(config, path, change.hash)
                    setBase(base, path, change.hash)
                    changed += path
                }
                PullAction.ProtectedConflict -> {
                    // The page is being written in: their text stays and goes up,
                    // and the server's version is kept as the copy.
                    val serverBytes = download(config, path, change.hash)
                    if (serverBytes != null) changed += writeConflictCopy(path, serverBytes)
                    setBase(base, path, change.hash)
                }
            }
            saveState(vaultName, rev, base)
        }
        if (!deferred) {
            rev = maxOf(rev, changes.rev)
            saveState(vaultName, rev, base)
        }

        // Push whatever differs from base, including the conflict copies just made.
        val local = SyncLogic.localHashes(vault.root)
        for (path in (base.keys + local.keys).sorted()) {
            when (SyncLogic.pushDecision(base[path], local[path])) {
                PushAction.None -> continue
                PushAction.Put -> {
                    val bytes = File(vault.root, path).readBytes()
                    val uploaded = upload(config, path, bytes, base[path])
                    if (uploaded == null) {
                        saveState(vaultName, rev, base)
                        return true
                    }
                    base[path] = uploaded
                }
                PushAction.Delete -> {
                    if (!deleteRemote(config, path, base[path])) {
                        saveState(vaultName, rev, base)
                        return true
                    }
                    base.remove(path)
                }
            }
            saveState(vaultName, rev, base)
        }
        return false
    }

    private fun setBase(base: MutableMap<String, String>, path: String, hash: String?) {
        if (hash == null) base.remove(path) else base[path] = hash
    }

    private data class Changes(val rev: Long, val files: List<ServerChange>)

    private fun getChanges(config: SyncConfig, since: Long): Changes {
        val url = "${config.url.trimEnd('/')}/api/v/${SyncLogic.encodeSegment(config.vaultName)}" +
            "/changes?since=$since"
        val (code, body, _) = request(config, "GET", url)
        if (code != 200) throw failure(code)
        val json = runCatching { JSONObject(body.toString(Charsets.UTF_8)) }
            .getOrElse { throw SyncFailure("The server sent something unreadable") }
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
        return Changes(json.optLong("rev", since), files)
    }

    /** The server's bytes for [path], checked against [expectedHash]; null when absent. */
    private fun download(config: SyncConfig, path: String, expectedHash: String?): ByteArray? {
        if (expectedHash == null) return null
        val url = fileUrl(config, path)
        val (code, body, headers) = request(config, "GET", url)
        if (code == 404) return null
        if (code != 200) throw failure(code)
        val headerHash = headers["x-hash"]
        if (headerHash != null && headerHash != expectedHash) {
            throw SyncFailure("The server sent different bytes than it described")
        }
        if (SyncLogic.sha256Hex(body) != expectedHash) {
            throw SyncFailure("The server sent different bytes than it described")
        }
        return body
    }

    private fun applyServer(config: SyncConfig, path: String, hash: String?) {
        val file = File(vault.root, path)
        if (hash == null) {
            file.delete()
            return
        }
        val bytes = download(config, path, hash)
        if (bytes == null) {
            file.delete()
            return
        }
        writeAtomic(file, bytes)
    }

    /** The hash the server now holds, or null on a 409. */
    private fun upload(config: SyncConfig, path: String, body: ByteArray, base: String?): String? {
        val (code, response, _) = request(
            config, "PUT", fileUrl(config, path), body,
            extra = mapOf("X-Base" to (base ?: "none")),
        )
        if (code == 409) return null
        if (code != 200) throw failure(code)
        val hash = runCatching {
            JSONObject(response.toString(Charsets.UTF_8)).optString("hash")
        }.getOrNull()
        return hash?.ifEmpty { null } ?: SyncLogic.sha256Hex(body)
    }

    /** False on a 409. */
    private fun deleteRemote(config: SyncConfig, path: String, base: String?): Boolean {
        val (code, _, _) = request(
            config, "DELETE", fileUrl(config, path),
            extra = mapOf("X-Base" to (base ?: "none")),
        )
        if (code == 409) return false
        if (code != 200) throw failure(code)
        return true
    }

    private fun fileUrl(config: SyncConfig, path: String): String =
        "${config.url.trimEnd('/')}/api/v/${SyncLogic.encodeSegment(config.vaultName)}" +
            "/file/${SyncLogic.encodePath(path)}"

    private fun failure(code: Int): SyncFailure = when (code) {
        401 -> SyncFailure("The server refused the token (401)")
        404 -> SyncFailure("The server couldn't find that (404)")
        else -> SyncFailure("The server answered $code")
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
            for ((name, value) in extra) setRequestProperty(name, value)
            if (body != null) {
                doOutput = true
                setRequestProperty("Content-Type", "application/octet-stream")
                setFixedLengthStreamingMode(body.size)
            }
        }
        try {
            if (body != null) connection.outputStream.use { it.write(body) }
            val code = connection.responseCode
            val stream = if (code in 200..399) connection.inputStream else connection.errorStream
            val bytes = stream?.use { it.readBytes() } ?: ByteArray(0)
            val headers = connection.headerFields.entries
                .filter { it.key != null }
                .associate { it.key.lowercase() to it.value.firstOrNull().orEmpty() }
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
    private fun writeConflictCopy(path: String, bytes: ByteArray): String {
        val now = LocalDateTime.now()
        if (path.endsWith(".whorl")) {
            val text = decodeText(bytes)
            val title = SyncLogic.conflictTitle(
                SyncLogic.pageTitle(path, text), deviceName(), now,
            )
            val name = vault.freeNoteName(title)
            val target = vault.noteFile(name)
            target.parentFile?.mkdirs()
            if (text != null && !isSealed(bytes)) {
                val body = if (path.startsWith("Notes/")) vault.bodyOf(text) else text
                target.writeBytes(("# $title\n\n$body").toByteArray(Charsets.UTF_8))
            } else {
                target.writeBytes(bytes)
            }
            return "Notes/$name"
        }
        val dir = path.substringBeforeLast('/', "")
        val fileName = path.substringAfterLast('/')
        val stem = fileName.substringBeforeLast('.', fileName)
        val extension = fileName.substringAfterLast('.', "").let { if (it.isEmpty()) "" else ".$it" }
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

    private fun isSealed(bytes: ByteArray): Boolean =
        bytes.size >= 6 && bytes[0] == 'W'.code.toByte() && bytes[1] == 'H'.code.toByte() &&
            bytes[2] == 'O'.code.toByte() && bytes[3] == 'R'.code.toByte() &&
            bytes[4] == 'L'.code.toByte() && bytes[5] == 0.toByte()

    /** The bytes as text, or null when they are not valid UTF-8 text. */
    private fun decodeText(bytes: ByteArray): String? {
        if (bytes.contains(0)) return null
        return runCatching {
            Charsets.UTF_8.newDecoder()
                .onMalformedInput(java.nio.charset.CodingErrorAction.REPORT)
                .onUnmappableCharacter(java.nio.charset.CodingErrorAction.REPORT)
                .decode(java.nio.ByteBuffer.wrap(bytes)).toString()
        }.getOrNull()
    }
}

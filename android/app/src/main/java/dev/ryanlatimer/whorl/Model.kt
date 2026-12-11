package dev.ryanlatimer.whorl

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.input.TextFieldValue
import java.io.File
import java.text.Normalizer
import java.time.LocalDate
import java.time.LocalDateTime
import java.util.concurrent.atomic.AtomicLong

/**
 * One block of writing: a paragraph of the entry (depth 0) or a thought.
 * On disk the children are the `- ` list under it, as in FORMAT.md.
 */
class Block(text: String) {
    val id: Long = nextId.getAndIncrement()
    var text: String = text
    /** The field's value, kept here so edits survive recomposition without losing the caret. */
    val field = mutableStateOf(TextFieldValue(text))
    val children: MutableList<Block> = mutableListOf()
    var parent: Block? = null

    val isParagraph: Boolean get() = parent == null

    fun updateText(newText: String) {
        text = newText
        field.value = TextFieldValue(newText)
    }

    fun firstLine(): String =
        text.lineSequence().map { it.trim() }.firstOrNull { it.isNotEmpty() } ?: ""

    /** Words written here and below; a box to tick isn't a word. */
    fun wordCount(): Int = wordsIn(text.drop(checkboxPrefix(text))) + children.sumOf { it.wordCount() }

    companion object {
        private val nextId = AtomicLong(1)
    }
}

fun wordsIn(text: String): Int =
    text.split(Regex("\\s+")).count { word -> word.any { it.isLetterOrDigit() } }

/** The same word count the desktop shows: any token with a letter or a number in it. */
fun stripMarkdownWords(text: String): Int = wordsIn(text.replace(Regex("[#>*`~=_\\[\\]()!]"), " "))

/** Case- and accent-folded, curly quotes straightened: what search matches against. */
fun fold(text: String): String {
    val straight = text.replace('\u2018', '\'').replace('\u2019', '\'')
        .replace('\u201C', '"').replace('\u201D', '"')
    val nfd = Normalizer.normalize(straight, Normalizer.Form.NFD)
    return nfd.replace(Regex("\\p{Mn}+"), "").lowercase()
}

/** A day runs until four in the morning, so a late night still belongs to the day it was. */
fun journalToday(now: LocalDateTime = LocalDateTime.now()): LocalDate =
    if (now.hour < 4) now.toLocalDate().minusDays(1) else now.toLocalDate()

object WhorlFormat {
    private val thoughtLine = Regex("^(\\s*)- (.*)$")

    fun parse(source: String): MutableList<Block> {
        val paragraphs = mutableListOf<Block>()
        // Segments split on blank lines. A segment may hold a paragraph and its thoughts,
        // or (at the start of a file) thoughts alone.
        val segments = mutableListOf<MutableList<String>>()
        var current = mutableListOf<String>()
        for (line in source.lines()) {
            if (line.isBlank()) {
                if (current.isNotEmpty()) { segments.add(current); current = mutableListOf() }
            } else current.add(line)
        }
        if (current.isNotEmpty()) segments.add(current)

        for (segment in segments) {
            val head = mutableListOf<String>()
            val paragraph = Block("")
            var stack = mutableListOf<Block>()
            var lastThought: Block? = null
            var lastDepth = 0
            for (line in segment) {
                val match = thoughtLine.matchEntire(line)
                if (match != null) {
                    val depth = match.groupValues[1].length / 2
                    val thought = Block(match.groupValues[2])
                    if (depth == 0) {
                        thought.parent = paragraph
                        paragraph.children.add(thought)
                        stack = mutableListOf(thought)
                    } else {
                        while (stack.size > depth) stack.removeAt(stack.lastIndex)
                        val parentNode = stack.getOrElse(depth - 1) { paragraph }
                        thought.parent = parentNode
                        parentNode.children.add(thought)
                        while (stack.size < depth) stack.add(parentNode)
                        stack.add(thought)
                    }
                    lastThought = thought
                    lastDepth = depth
                } else if (lastThought == null) {
                    head.add(line)
                } else {
                    // A thought's extra paragraphs, indented under it.
                    val strip = " ".repeat((lastDepth + 1) * 2)
                    val continued = if (line.startsWith(strip)) line.drop(strip.length) else line.trimStart()
                    lastThought.text += "\n" + continued
                    lastThought.field.value = TextFieldValue(lastThought.text)
                }
            }
            paragraph.text = head.joinToString("\n")
            paragraph.field.value = TextFieldValue(paragraph.text)
            // A segment that is only thoughts belongs to the paragraph above it:
            // the list under a paragraph is the thoughts it set off (FORMAT.md).
            if (paragraph.text.isBlank() && paragraph.children.isNotEmpty() && paragraphs.isNotEmpty()) {
                val host = paragraphs.last()
                for (thought in paragraph.children) {
                    thought.parent = host
                    host.children.add(thought)
                }
            } else if (paragraph.text.isNotBlank() || paragraph.children.isNotEmpty() || segments.size == 1) {
                paragraphs.add(paragraph)
            }
        }
        if (paragraphs.isEmpty()) paragraphs.add(Block(""))
        return paragraphs
    }

    fun serialize(paragraphs: List<Block>): String {
        val out = StringBuilder()
        paragraphs.forEachIndexed { index, paragraph ->
            if (index > 0) out.append("\n\n")
            out.append(paragraph.text.trimEnd())
            fun writeThoughts(blocks: List<Block>, depth: Int) {
                for (thought in blocks) {
                    val indent = "  ".repeat(depth)
                    val lines = thought.text.trimEnd().lines()
                    if (lines.isEmpty() || lines.all { it.isBlank() }) {
                        out.append("\n").append(indent).append("- ")
                    } else {
                        out.append("\n").append(indent).append("- ").append(lines.first())
                        for (extra in lines.drop(1)) {
                            out.append("\n").append(indent).append("  ").append(extra)
                        }
                    }
                    writeThoughts(thought.children, depth + 1)
                }
            }
            writeThoughts(paragraph.children, 0)
        }
        out.append("\n")
        return out.toString()
    }
}

/**
 * What's open: a day of the journal, or a note by its path inside Notes, `/` between
 * folders (`Kitchen/Tins/Cake.whorl`). A bare file name is a note at the top of Notes.
 */
sealed interface PageRef {
    data class Day(val date: LocalDate) : PageRef
    data class Note(val path: String) : PageRef
}

/** The folder a note's or folder's path is in, inside Notes: "" for the top. */
fun parentOf(path: String): String = path.substringBeforeLast('/', "")

/** Something went wrong with a file or folder, said the way the app says it. */
class VaultProblem(message: String) : Exception(message)

/** The empty file every folder in Notes holds, so an empty folder still syncs (SYNC.md). */
const val FOLDER_MARKER = ".folder"

/** A page's text as search sees it: folded once, up front. */
class PageText(val ref: PageRef, val title: String, val text: String) {
    val folded: String = fold(title + "\n" + text)
}

/**
 * A line as it reads in a list: no list marker, box, or Markdown punctuation.
 * Used for the drawer's day previews and search snippets.
 */
fun plainLine(line: String): String =
    line.trim()
        .replace(Regex("^(?:[-*+]\\s+|\\d+\\.\\s+)+"), "")
        .replace(Regex("^\\[[ xX]]\\s*"), "")
        .replace(Regex("^#+\\s+"), "")
        .replace(Regex("\\[\\[(.+?)]]"), "$1")
        .replace(Regex("(\\*\\*|==|~~|`)"), "")
        .trim()

data class NoteInfo(
    val file: File,
    /** Where it is inside Notes, as [PageRef.Note] has it. */
    val path: String,
    val title: String,
    /** The page this note came from, when its first line says so. */
    val cameFrom: String?,
    val changed: Long,
    val words: Int,
)

/** Whether [file] is a link: never followed, as it could loop or leave the vault. */
fun isLink(file: File): Boolean =
    runCatching { java.nio.file.Files.isSymbolicLink(file.toPath()) }.getOrDefault(false)

class Vault(val root: File) {
    val notesDir: File get() = File(root, "Notes")

    // Whether the pages are sealed, and if so whether they can be read. A plain vault is
    // neither. While locked the key is gone and no page is read as text; the file names,
    // which sealing leaves as they are, are all a locked vault shows.
    private var lock: Seal.Lock? = null
    private var lockBytes: ByteArray? = null
    private var key: Seal.Key? = null
    /** Its lock file can't be read, so nothing is read or written. */
    var lockDamaged by mutableStateOf(false)
        private set
    /** Sealed, and not open yet: the lock screen stands in for everything else. */
    var locked by mutableStateOf(false)
        private set

    init {
        refreshSeal()
    }

    /** Re-reads the lock file, for when a sync or the desktop put one there (or took it away). */
    fun refreshSeal() {
        val file = File(root, Seal.LOCK_FILE)
        // Exists but not a readable file (a folder, a permission): damaged, and
        // locked, never a plain vault whose pages would be read as text.
        if (!file.exists()) {
            if (lock != null || lockDamaged) {
                lock = null
                lockBytes = null
                lockDamaged = false
                key?.wipe()
                key = null
            }
            locked = false
            return
        }
        val bytes = runCatching { file.readBytes() }.getOrNull()
        if (bytes != null && lockBytes.contentEquals(bytes)) {
            locked = (lock != null || lockDamaged) && key == null
            return
        }
        lockBytes = bytes
        val parsed = bytes?.let { Seal.lockFromBytes(it) }
        // A different lock opens with a different key, so the old one is no use.
        if (parsed?.sameAs(lock) != true) {
            key?.wipe()
            key = null
        }
        lock = parsed
        lockDamaged = parsed == null
        locked = (lock != null || lockDamaged) && key == null
    }

    /** Whether the pages are sealed, locked or not. */
    fun isSealedVault(): Boolean {
        refreshSeal()
        return lock != null || lockDamaged
    }

    /** Whether the pages are sealed and can't be read until the passphrase is given. */
    fun isLocked(): Boolean {
        refreshSeal()
        return locked
    }

    /** Opens a locked vault with its passphrase, and seals any plain page copied in. False if wrong. */
    fun unlock(passphrase: String): Boolean {
        refreshSeal()
        val opened = lock?.unlock(passphrase) ?: return false
        key?.wipe()
        key = opened
        locked = false
        sealPlainPages()
        return true
    }

    /** Takes the vault's pages out of reach, until its passphrase is given again. The key is wiped. */
    fun lock() {
        key?.wipe()
        key = null
        refreshSeal()
        locked = lock != null || lockDamaged
    }

    /** A page copied in plain while the vault was sealed is sealed now. */
    private fun sealPlainPages() {
        val opened = key ?: return
        if (!root.isDirectory) return
        // Never through a linked folder: sealing follows the walk out of the vault.
        val walk = root.walkTopDown().onEnter { dir ->
            dir == root || !runCatching { java.nio.file.Files.isSymbolicLink(dir.toPath()) }.getOrDefault(false)
        }
        for (file in walk) {
            if (!file.isFile || !file.name.endsWith(".whorl")) continue
            val bytes = runCatching { file.readBytes() }.getOrNull() ?: continue
            if (Seal.isSealedPage(bytes)) continue
            val text = Seal.decodeUtf8(bytes) ?: continue
            runCatching { writeBytesWhole(file, opened.seal(text)) }
        }
    }

    /**
     * What a page says. A sealed page is opened with the vault's key, and a plain one is read
     * as it is, so a copy that came in unsealed still opens. Empty while the vault is sealed
     * and locked, never the sealed bytes read as text.
     */
    fun readPageText(file: File): String {
        refreshSeal()
        val bytes = file.readBytes()
        if (Seal.isSealedPage(bytes)) return key?.open(bytes) ?: ""
        return String(bytes, Charsets.UTF_8)
    }

    fun readPageTextOrEmpty(file: File): String =
        runCatching { readPageText(file) }.getOrDefault("")

    /** Saves a page's text, sealed if the vault is. False — and nothing written — while locked. */
    fun writePageText(file: File, text: String): Boolean {
        refreshSeal()
        if (lock != null || lockDamaged) {
            val opened = key ?: return false
            writeBytesWhole(file, opened.seal(text))
            return true
        }
        file.parentFile?.mkdirs()
        file.writeText(text)
        return true
    }

    /** Writes beside the file and then swaps it in, so a crash never leaves half a page. */
    private fun writeBytesWhole(file: File, bytes: ByteArray) {
        file.parentFile?.mkdirs()
        val part = File(file.parentFile ?: root, file.name + ".saving")
        part.writeBytes(bytes)
        if (!part.renameTo(file)) {
            file.writeBytes(bytes)
            part.delete()
        }
    }

    fun dayFile(date: LocalDate): File = File(root, "$date.whorl")
    fun noteFile(path: String): File = File(notesDir, path)
    /** A folder in Notes by its path there; "" is Notes itself. */
    fun folderFile(path: String): File = if (path.isEmpty()) notesDir else File(notesDir, path)
    /** Where [file] is inside Notes, `/` between folders. */
    fun notePath(file: File): String = file.relativeTo(notesDir).invariantSeparatorsPath

    fun dayFiles(): List<File> =
        (root.listFiles() ?: emptyArray())
            .filter { it.isFile && Regex("\\d{4}-\\d{2}-\\d{2}\\.whorl").matches(it.name) }
            .sortedByDescending { it.name }

    fun days(): List<LocalDate> = dayFiles().mapNotNull { f ->
        runCatching { LocalDate.parse(f.name.removeSuffix(".whorl")) }.getOrNull()
    }

    /** Everything in Notes at any depth, never inside a hidden or linked folder. */
    private fun notesWalk(): Sequence<File> =
        notesDir.walkTopDown().onEnter { dir -> dir == notesDir || (!dir.name.startsWith(".") && !isLink(dir)) }

    /** Every note, in Notes or in a folder there, the last one written in first. */
    fun noteFiles(): List<File> =
        notesWalk().filter { it.isFile && it.name.endsWith(".whorl") && !it.name.startsWith(".") }
            .sortedByDescending { it.lastModified() }.toList()

    /** Every folder in Notes, at any depth, by its path there. */
    fun folders(): List<String> =
        notesWalk().filter { it.isDirectory && it != notesDir }.map { notePath(it) }.sorted().toList()

    /** A note's title is the `# ` heading it starts with, or else the name of its file. */
    fun noteTitle(source: String, file: File): String {
        val first = source.lineSequence().firstOrNull { it.isNotBlank() } ?: ""
        if (first.startsWith("# ")) return first.drop(2).trim()
        val stem = file.nameWithoutExtension
        val unnamed = stem.removePrefix("Untitled").all { it == ' ' || it.isDigit() }
        return if (unnamed) "Untitled" else stem
    }

    fun cameFrom(blocks: List<Block>): String? {
        fun walk(block: Block): String? {
            if (block.text.startsWith("Came from ")) {
                val link = Regex("\\[\\[(.+?)]]").find(block.text)
                if (link != null) return link.groupValues[1]
            }
            for (child in block.children) walk(child)?.let { return it }
            return null
        }
        for (block in blocks) walk(block)?.let { return it }
        return null
    }

    fun notes(): List<NoteInfo> {
        refreshSeal()
        if (locked) return emptyList()
        return noteFiles().map { file ->
            val source = readPageTextOrEmpty(file)
            val blocks = WhorlFormat.parse(bodyOf(source))
            NoteInfo(
                file = file,
                path = notePath(file),
                title = noteTitle(source, file),
                cameFrom = cameFrom(blocks),
                changed = file.lastModified(),
                words = blocks.sumOf { it.wordCount() },
            )
        }
    }

    fun bodyOf(source: String): String {
        val trimmed = source.trimStart('\uFEFF', '\n', '\r')
        if (trimmed.startsWith("# ")) {
            val newline = trimmed.indexOf('\n')
            return if (newline >= 0) trimmed.substring(newline + 1) else ""
        }
        return source
    }

    fun readDay(date: LocalDate): MutableList<Block> {
        val file = dayFile(date)
        if (!file.exists()) return mutableListOf(Block(""))
        return WhorlFormat.parse(readPageTextOrEmpty(file))
    }

    fun save(date: LocalDate, paragraphs: List<Block>) {
        if (isLocked()) return
        root.mkdirs()
        val file = dayFile(date)
        // A day with nothing written on it is no day at all: don't leave an empty file.
        if (paragraphs.flatMap { flatten(it) }.all { it.text.isBlank() }) {
            if (file.exists()) file.delete()
            return
        }
        writePageText(file, WhorlFormat.serialize(paragraphs))
    }

    fun readNote(path: String): Pair<String, MutableList<Block>> {
        val file = noteFile(path)
        if (!file.exists()) return "Untitled" to mutableListOf(Block(""))
        val source = readPageTextOrEmpty(file)
        return noteTitle(source, file) to WhorlFormat.parse(bodyOf(source))
    }

    fun saveNote(path: String, title: String, paragraphs: List<Block>) {
        if (isLocked()) return
        val heading = if (title.isNotBlank()) "# $title\n\n" else ""
        writePageText(noteFile(path), heading + WhorlFormat.serialize(paragraphs))
    }

    /** A new, empty note in [folder] (a path inside Notes, "" for the top). */
    fun newNoteFile(folder: String = ""): File {
        val dir = folderFile(folder)
        dir.mkdirs()
        var candidate = File(dir, "Untitled.whorl")
        var n = 2
        while (candidate.exists()) {
            candidate = File(dir, "Untitled $n.whorl")
            n++
        }
        if (!writePageText(candidate, "")) candidate.writeBytes(ByteArray(0))
        return candidate
    }

    /** A title as the name of a file: only what every system allows in one, as on desktop. */
    fun safeStem(title: String): String {
        val plain = title.map { if (it.isISOControl() || "/\\:*?\"<>|".contains(it)) ' ' else it }.joinToString("")
        val short = plain.split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ").take(60)
        val stem = short.trim().trim('.', ' ')
        val head = stem.substringBefore('.').lowercase()
        val device = head in setOf("con", "prn", "aux", "nul") || Regex("^(com|lpt)[1-9]$").matches(head)
        return if (stem.isEmpty() || device) "Untitled" else stem
    }

    /**
     * The path a note with `title` would take in [folder] (inside Notes, "" for the top), as near
     * as there is room for. [except] is the note's own path, which it may keep.
     */
    fun freeNoteName(title: String, except: String? = null, folder: String = ""): String {
        val stem = safeStem(title)
        val prefix = if (folder.isEmpty()) "" else "$folder/"
        var candidate = "$prefix$stem.whorl"
        var n = 2
        while (candidate != except && noteFile(candidate).exists()) {
            candidate = "$prefix$stem $n.whorl"
            n++
        }
        return candidate
    }

    /**
     * A note renamed: its file takes the new title's name, in the folder it is in, and links to
     * it by its old title are rewritten, as on desktop. Returns the path it now has.
     */
    fun renameNote(path: String, oldTitle: String, newTitle: String): String {
        if (isLocked()) return path
        val newName = freeNoteName(newTitle, except = path, folder = parentOf(path))
        if (newName == path) return path
        val from = noteFile(path)
        if (from.exists() && !from.renameTo(noteFile(newName))) return path
        val old = oldTitle.trim()
        if (old.isNotEmpty() && !old.equals(newTitle.trim(), ignoreCase = true)) {
            val link = Regex("""\[\[\s*${Regex.escape(old)}\s*]]""", RegexOption.IGNORE_CASE)
            for (file in dayFiles() + noteFiles()) {
                val text = runCatching { readPageText(file) }.getOrNull() ?: continue
                val rewritten = link.replace(text) { "[[${newTitle.trim()}]]" }
                if (rewritten != text) runCatching { writePageText(file, rewritten) }
            }
        }
        return newName
    }

    // Folders in Notes: made, renamed and deleted; notes moved and deleted; days deleted, as on desktop.

    val deletedDir: File get() = File(root, "Deleted")

    /** A folder's name as typed, made safe as desktop makes it; null when nothing was typed. */
    fun folderName(typed: String): String? = typed.trim().takeIf { it.isNotEmpty() }?.let { safeStem(it) }

    /** A new folder called [name] in [parent] (or the one of that name already there). Returns its path. */
    fun createFolder(parent: String, name: String): String {
        val clean = folderName(name) ?: throw VaultProblem("A folder needs a name.")
        val dir = File(folderFile(parent), clean)
        if (!dir.isDirectory && !dir.mkdirs()) throw VaultProblem("Couldn’t make “$clean”.")
        runCatching { File(dir, FOLDER_MARKER).createNewFile() }
        return notePath(dir)
    }

    /** The folder at [path] renamed to [name], beside where it was. Returns its new path. */
    fun renameFolder(path: String, name: String): String {
        val clean = folderName(name) ?: return path
        val from = folderFile(path)
        val to = File(from.parentFile, clean)
        if (to == from) return path
        // Only the case may be changing, which some systems say is there already.
        val same = runCatching { to.canonicalPath == from.canonicalPath }.getOrDefault(false)
        if (to.exists() && !same) throw VaultProblem("Folder “$clean” already exists.")
        if (!from.renameTo(to)) throw VaultProblem("Couldn’t rename “${from.name}”.")
        return notePath(to)
    }

    /** The folder at [path] goes to Deleted with everything in it, under a free name. */
    fun deleteFolder(path: String) {
        val from = folderFile(path)
        deletedDir.mkdirs()
        val to = numbered(from.name).map { File(deletedDir, it) }.first { !it.exists() }
        if (!from.renameTo(to)) throw VaultProblem("Couldn’t delete “${from.name}”.")
    }

    /** The day at [date] goes to Deleted, under a free name, so nothing written is lost. */
    fun deleteDay(date: LocalDate) {
        val from = dayFile(date)
        if (!from.exists()) return
        deletedDir.mkdirs()
        if (!from.renameTo(freeFile(deletedDir, from.nameWithoutExtension))) {
            throw VaultProblem("Couldn’t delete “$date”.")
        }
    }

    /** The note at [path] goes to Deleted, under a free name, so nothing written is lost. */
    fun deleteNote(path: String) {
        val from = noteFile(path)
        if (!from.exists()) return
        deletedDir.mkdirs()
        if (!from.renameTo(freeFile(deletedDir, from.nameWithoutExtension))) {
            throw VaultProblem("Couldn’t delete “${from.nameWithoutExtension}”.")
        }
    }

    /** The note at [path] moved into [folder] ("" for the top of Notes). Returns its new path. */
    fun moveNote(path: String, folder: String): String {
        if (parentOf(path) == folder) return path
        val from = noteFile(path)
        val dir = folderFile(folder)
        val to = freeFile(dir, from.nameWithoutExtension)
        if (from.exists()) {
            dir.mkdirs()
            if (!from.renameTo(to)) throw VaultProblem("Couldn’t move “${from.nameWithoutExtension}”.")
        }
        return notePath(to)
    }

    private fun numbered(name: String): Sequence<String> =
        sequenceOf(name) + generateSequence(2) { it + 1 }.map { "$name $it" }

    private fun freeFile(dir: File, stem: String): File =
        numbered(safeStem(stem)).map { File(dir, "$it.whorl") }.first { !it.exists() }

    /** Every page's text, for search and backlinks: as [index] reads them, notes titled. */
    fun allTexts(): List<Pair<PageRef, String>> =
        index().map { page ->
            page.ref to if (page.ref is PageRef.Note) page.title + "\n" + page.text else page.text
        }

    /** Every page with its title and text, read once, for search and backlinks. */
    fun index(): List<PageText> {
        val out = mutableListOf<PageText>()
        if (isLocked()) return out
        for (date in days()) {
            val text = readPageTextOrEmpty(dayFile(date))
            val body = WhorlFormat.parse(text).flatMap { flatten(it) }.joinToString("\n") { it.text }
            out.add(PageText(PageRef.Day(date), dayDisplayName(date), body))
        }
        for (file in noteFiles()) {
            val source = readPageTextOrEmpty(file)
            val body = WhorlFormat.parse(bodyOf(source)).flatMap { flatten(it) }.joinToString("\n") { it.text }
            out.add(PageText(PageRef.Note(notePath(file)), noteTitle(source, file), body))
        }
        return out
    }

    fun flatten(block: Block): List<Block> {
        val out = mutableListOf(block)
        for (child in block.children) out.addAll(flatten(child))
        return out
    }

    /** Words written on a day, for the statistics grid. */
    fun dayWords(date: LocalDate): Int {
        val file = dayFile(date)
        if (!file.exists()) return 0
        return WhorlFormat.parse(readPageTextOrEmpty(file)).sumOf { it.wordCount() }
    }
}

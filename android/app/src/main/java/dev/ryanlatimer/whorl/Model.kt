package dev.ryanlatimer.whorl

import androidx.compose.runtime.mutableStateOf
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

/** What's open: a day of the journal, or a note by its file name inside Notes. */
sealed interface PageRef {
    data class Day(val date: LocalDate) : PageRef
    data class Note(val fileName: String) : PageRef
}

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
    val title: String,
    /** The page this note came from, when its first line says so. */
    val cameFrom: String?,
    val changed: Long,
    val words: Int,
)

class Vault(val root: File) {
    val notesDir: File get() = File(root, "Notes")

    fun dayFile(date: LocalDate): File = File(root, "$date.whorl")
    fun noteFile(fileName: String): File = File(notesDir, fileName)

    fun ensureSeeded() {
        root.mkdirs()
        notesDir.mkdirs()
        if (dayFiles().isNotEmpty() || noteFiles().isNotEmpty()) return
        val today = journalToday()
        save(today, WhorlFormat.parse(SAMPLE_TODAY))
        save(today.minusDays(1), WhorlFormat.parse(SAMPLE_YESTERDAY))
        save(today.minusDays(3), WhorlFormat.parse(SAMPLE_THREE_DAYS_AGO))
        save(today.minusDays(6), WhorlFormat.parse(SAMPLE_SIX_DAYS_AGO))
        saveNote("On walking.whorl", "On walking", WhorlFormat.parse(SAMPLE_NOTE_WALKING.replace("YESTERDAY", today.minusDays(1).toString())))
        saveNote("Bread.whorl", "Bread", WhorlFormat.parse(SAMPLE_NOTE_BREAD))
        saveNote(
            "Things to ask Sam.whorl", "Things to ask Sam: a list",
            WhorlFormat.parse(SAMPLE_NOTE_SAM),
        )
        // A little written history behind the curated days, so the drawer and
        // the statistics have something to show on a first launch.
        val pool = listOf(
            "Up early for no reason. The kitchen was cold and the light was good.",
            "Called Sam about the ladder. He has had it since April and denies everything.",
            "A plain day: work, then the long way home, then reading until it got late.",
            "Cooked the lentil thing again. It is better when I do not substitute anything.",
            "Went to the library and came back with four books and no plan for any of them.",
            "The bus was twenty minutes late and nobody minded. Small mercies.",
            "Writing in the morning works better than at midnight. Noted for the tenth time.",
            "Rain all day, the good kind: steady, not dramatic. The garden approves.",
            "[ ] Book the train tickets before they go up again.\n- [x] Check the passport drawer first",
            "Long walk, no phone. Came home with the whole problem solved and promptly forgot it on the stairs.\n- Write it down first next time.",
            "Mum rang. We talked about the house, and about nothing at all, which was better.",
            "Bread day. The starter is finally behaving like it lives here.",
            "- [ ] Mow before the weekend\n- Things are growing faster than I am keeping up with",
            "Finished the report draft at last and did not read it again. Growth.",
        )
        for (back in 2..200) {
            val date = today.minusDays(back.toLong())
            if (dayFile(date).exists()) continue
            val hash = (date.toEpochDay() * 2654435761L % 100 + 100) % 100
            if (back > 6 && hash >= 55) continue
            val count = 1 + (hash % 3).toInt()
            val chosen = (0 until count).map { pool[((hash.toInt() + it * 5) % pool.size + pool.size) % pool.size] }
            save(date, WhorlFormat.parse(chosen.joinToString("\n\n") + "\n"))
        }
    }

    fun dayFiles(): List<File> =
        (root.listFiles() ?: emptyArray())
            .filter { it.isFile && Regex("\\d{4}-\\d{2}-\\d{2}\\.whorl").matches(it.name) }
            .sortedByDescending { it.name }

    fun days(): List<LocalDate> = dayFiles().mapNotNull { f ->
        runCatching { LocalDate.parse(f.name.removeSuffix(".whorl")) }.getOrNull()
    }

    fun noteFiles(): List<File> =
        (notesDir.listFiles() ?: emptyArray())
            .filter { it.isFile && it.name.endsWith(".whorl") }
            .sortedByDescending { it.lastModified() }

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

    fun notes(): List<NoteInfo> = noteFiles().map { file ->
        val source = runCatching { file.readText() }.getOrDefault("")
        val blocks = WhorlFormat.parse(bodyOf(source))
        NoteInfo(
            file = file,
            title = noteTitle(source, file),
            cameFrom = cameFrom(blocks),
            changed = file.lastModified(),
            words = blocks.sumOf { it.wordCount() },
        )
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
        return WhorlFormat.parse(file.readText())
    }

    fun save(date: LocalDate, paragraphs: List<Block>) {
        root.mkdirs()
        val file = dayFile(date)
        // A day with nothing written on it is no day at all: don't leave an empty file.
        if (paragraphs.flatMap { flatten(it) }.all { it.text.isBlank() }) {
            if (file.exists()) file.delete()
            return
        }
        file.writeText(WhorlFormat.serialize(paragraphs))
    }

    fun readNote(fileName: String): Pair<String, MutableList<Block>> {
        val file = noteFile(fileName)
        if (!file.exists()) return "Untitled" to mutableListOf(Block(""))
        val source = file.readText()
        return noteTitle(source, file) to WhorlFormat.parse(bodyOf(source))
    }

    fun saveNote(fileName: String, title: String, paragraphs: List<Block>) {
        notesDir.mkdirs()
        val heading = if (title.isNotBlank()) "# $title\n\n" else ""
        noteFile(fileName).writeText(heading + WhorlFormat.serialize(paragraphs))
    }

    fun newNoteFile(): File {
        notesDir.mkdirs()
        var candidate = File(notesDir, "Untitled.whorl")
        var n = 2
        while (candidate.exists()) {
            candidate = File(notesDir, "Untitled $n.whorl")
            n++
        }
        candidate.writeText("")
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

    /** The file name a note with `title` would take in Notes, as near as there is room for. */
    fun freeNoteName(title: String, except: String? = null): String {
        val stem = safeStem(title)
        var candidate = "$stem.whorl"
        var n = 2
        while (candidate != except && noteFile(candidate).exists()) {
            candidate = "$stem $n.whorl"
            n++
        }
        return candidate
    }

    /**
     * A note renamed: its file takes the new title's name and links to it by its old title are
     * rewritten, as on desktop. Returns the file name it now has.
     */
    fun renameNote(fileName: String, oldTitle: String, newTitle: String): String {
        val newName = freeNoteName(newTitle, except = fileName)
        if (newName == fileName) return fileName
        val from = noteFile(fileName)
        if (from.exists() && !from.renameTo(noteFile(newName))) return fileName
        val old = oldTitle.trim()
        if (old.isNotEmpty() && !old.equals(newTitle.trim(), ignoreCase = true)) {
            val link = Regex("""\[\[\s*${Regex.escape(old)}\s*]]""", RegexOption.IGNORE_CASE)
            for (file in dayFiles() + noteFiles()) {
                val text = runCatching { file.readText() }.getOrNull() ?: continue
                val rewritten = link.replace(text) { "[[${newTitle.trim()}]]" }
                if (rewritten != text) runCatching { file.writeText(rewritten) }
            }
        }
        return newName
    }

    /** Every page's folded text, for search and backlinks. */
    fun allTexts(): List<Pair<PageRef, String>> {
        val out = mutableListOf<Pair<PageRef, String>>()
        for (date in days()) {
            val blocks = WhorlFormat.parse(dayFile(date).readText())
            out.add(PageRef.Day(date) to blocks.flatMap { flatten(it) }.joinToString("\n") { it.text })
        }
        for (note in notes()) {
            val blocks = WhorlFormat.parse(bodyOf(note.file.readText()))
            out.add(
                PageRef.Note(note.file.name) to
                    (note.title + "\n" + blocks.flatMap { flatten(it) }.joinToString("\n") { it.text }),
            )
        }
        return out
    }

    /** Every page with its title and text, read once, for search and backlinks. */
    fun index(): List<PageText> {
        val out = mutableListOf<PageText>()
        for (date in days()) {
            val text = runCatching { dayFile(date).readText() }.getOrDefault("")
            val body = WhorlFormat.parse(text).flatMap { flatten(it) }.joinToString("\n") { it.text }
            out.add(PageText(PageRef.Day(date), dayDisplayName(date), body))
        }
        for (file in noteFiles()) {
            val source = runCatching { file.readText() }.getOrDefault("")
            val body = WhorlFormat.parse(bodyOf(source)).flatMap { flatten(it) }.joinToString("\n") { it.text }
            out.add(PageText(PageRef.Note(file.name), noteTitle(source, file), body))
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
        return WhorlFormat.parse(file.readText()).sumOf { it.wordCount() }
    }
}

private const val SAMPLE_YESTERDAY = """Walked to work the long way today instead of taking the bus. It only adds twenty minutes, and I got in feeling like I'd already had a morning. I used to do this every day and I want to know why I ever stopped.
- I stopped in winter, which was fair enough. But then it was spring and I never started again. The reason went away and the habit stayed.
  - What else am I still not doing because of a winter that ended?
  - Which good habits have I only kept because nothing has knocked them out yet?
- Twenty minutes is nothing. I lose more than that looking at my phone before I get up.
- I could leave my bus pass at home.

It was one of those mornings where everything is wet but it isn't raining. The river was high and brown and moving fast, and there was nobody on the path except a man with two dogs who said good morning as if he did this every day.
- Nobody has said good morning to me on the bus in four years.

Somewhere around the bridge I noticed I'd solved the thing with the report. I hadn't been thinking about it. I'd been looking at the water. It just turned up, whole, as if someone had handed it to me.
- I think better when I'm moving. It isn't really the exercise. It's that there's nothing to answer.
  - Try it on purpose: take one question with me tomorrow and see what comes back.
  - My head seems to need about **ten minutes** of that before it stops.
- Same thing happens in the shower. No wonder.
"""

private const val SAMPLE_TODAY = """The bakery on the corner has gone. New people have the lease; there's a sign up saying something about sourdough.
- I liked the old one. The window was always steamed up.
  - [ ] Ask Sam if he heard anything

Rain by lunch, then clear. The light on the way home was worth the walk."""

private const val SAMPLE_THREE_DAYS_AGO = """Long call with Mum. She asked about the house, and about whether I'm sleeping, in that order, which tells you everything.
- She was right about the course, though. Annoying.
"""

private const val SAMPLE_SIX_DAYS_AGO = """First frost. The car windows were white at seven and gone by eight.

- [x] Untangle the hose before it freezes solid
- [ ] Salt for the step
"""

private const val SAMPLE_NOTE_WALKING = """Came from [[YESTERDAY]].

Walking somewhere instead of through it. The long way is only twenty minutes and buys back the morning.

See [[Bread]] for what the walk is for, some days.
"""

private const val SAMPLE_NOTE_BREAD = """Flour, water, salt, time. The bread has never once needed me to be clever, only to be there when it rises.

- [ ] Feed the starter on Sundays
- [x] Ask Sam where the flour tins went ==note: top shelf==
"""

private const val SAMPLE_NOTE_SAM = """==Things that only Sam knows==

- [ ] The good plumber's name
- [ ] Whether the flat above really floods every spring
- Where he got the ladder.
"""

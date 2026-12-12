package dev.ryanlatimer.whorl

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue

/** A block taken off the page, and exactly where it was, so undo can put it back. */
data class Deleted(val block: Block, val parent: Block?, val index: Int)

/** The editor's state: the open page, its blocks, and what has changed. */
class EditorState(val vault: Vault) {
    var page by mutableStateOf<PageRef>(PageRef.Day(journalToday()))
        private set
    val paragraphs = mutableStateListOf<Block>()
    var titleField by mutableStateOf(TextFieldValue(""))
    var title by mutableStateOf("")
    var focusedId by mutableStateOf<Long?>(null)
    /** Bumped whenever the tree's shape changes, so plain lists recompose. */
    var structural by mutableIntStateOf(0)
    var saveSignal by mutableIntStateOf(0)
    /** Bumped after every write, so the drawer, backlinks and statistics reload. */
    var sidebarTick by mutableIntStateOf(0)
    /** Bumped on every open, so the page scrolls back to its top. */
    var opened by mutableIntStateOf(0)
    var deleted by mutableStateOf<Deleted?>(null)
    var undoTick by mutableIntStateOf(0)
    /** The drawer's folders folded shut, by path inside Notes. */
    val closedFolders = mutableStateListOf<String>()
    private var dirty = false
    /** The note's title as it was opened with, so a retitle can be told from writing in the body. */
    private var titleAtOpen = ""
    private val focusers = mutableMapOf<Long, FocusRequester>()
    val titleFocus = FocusRequester()
    var focusTitle by mutableStateOf(false)

    fun requesterFor(id: Long): FocusRequester = focusers.getOrPut(id) { FocusRequester() }

    /** Typed but not yet written to the page's file. */
    val isDirty: Boolean get() = dirty

    /**
     * Read the open page again from disk, for when a sync changed its file
     * and nobody is writing in it. Does nothing while edits are waiting.
     */
    fun reloadFromDisk() {
        if (dirty) return
        loadPage(page)
    }

    fun open(ref: PageRef, focusTitleField: Boolean = false) {
        // Whatever was typed in the last moments goes to the page it was typed on.
        flush()
        discardIfEmptyNote(except = ref)
        page = ref
        focusedId = null
        deleted = null
        focusers.clear()
        loadPage(ref, selectTitle = focusTitleField)
        opened++
        focusTitle = focusTitleField
    }

    /** Reads [ref] into the fields; the title comes selected when asked to rename. */
    private fun loadPage(ref: PageRef, selectTitle: Boolean = false) {
        when (ref) {
            is PageRef.Day -> {
                paragraphs.clear()
                paragraphs.addAll(vault.readDay(ref.date))
                title = ""
                titleAtOpen = ""
                titleField = TextFieldValue("")
            }
            is PageRef.Note -> {
                val (noteTitle, blocks) = vault.readNote(ref.path)
                val shown = if (noteTitle == "Untitled") "" else noteTitle
                title = shown
                titleAtOpen = shown
                titleField = if (selectTitle && shown.isNotEmpty()) {
                    TextFieldValue(shown, TextRange(0, shown.length))
                } else {
                    TextFieldValue(shown)
                }
                paragraphs.clear()
                paragraphs.addAll(blocks)
            }
        }
        structural++
        sidebarTick++
    }

    /**
     * Locks the vault: what is waiting is written first (sealed, while it is still open),
     * then the key and every word on screen go out of memory until it is unlocked again.
     */
    fun lockVault() {
        flush()
        vault.lock()
        clearScreen()
    }

    /** A sync brought a lock file: drop what is on screen without writing it back. */
    fun clearForLock() = clearScreen()

    private fun clearScreen() {
        paragraphs.clear()
        paragraphs.add(Block(""))
        title = ""
        titleAtOpen = ""
        titleField = TextFieldValue("")
        focusedId = null
        deleted = null
        dirty = false
        structural++
        sidebarTick++
    }

    /** Write the page now if anything is waiting to be written. */
    fun flush() {
        if (!dirty) return
        dirty = false
        when (val ref = page) {
            is PageRef.Day -> vault.save(ref.date, paragraphs)
            is PageRef.Note -> {
                vault.saveNote(ref.path, title, paragraphs)
                // A new title renames the note, as on desktop.
                if (title != titleAtOpen && title.isNotBlank()) {
                    val renamed = vault.renameNote(ref.path, titleAtOpen, title)
                    if (renamed != ref.path) page = PageRef.Note(renamed)
                    titleAtOpen = title
                }
            }
        }
        sidebarTick++
    }

    /**
     * A note or folder at [from] (inside Notes) now lives at [to]: the open note follows it,
     * if it was that note or in that folder. Nothing is read or written.
     */
    fun moved(from: String, to: String) {
        // A folded folder stays folded under its new name, as do those inside it.
        for ((i, folder) in closedFolders.withIndex().toList()) {
            if (folder == from || folder.startsWith("$from/")) closedFolders[i] = to + folder.removePrefix(from)
        }
        val ref = page as? PageRef.Note ?: return
        if (ref.path == from) page = PageRef.Note(to)
        else if (ref.path.startsWith("$from/")) page = PageRef.Note(to + ref.path.removePrefix(from))
    }

    /** A new note left with no title and nothing in it isn't kept. */
    private fun discardIfEmptyNote(except: PageRef) {
        val ref = page as? PageRef.Note ?: return
        if (ref == except) return
        if (title.isBlank() && allBlocks().all { it.text.isBlank() }) {
            vault.noteFile(ref.path).delete()
        }
    }

    fun edited() {
        dirty = true
        saveSignal++
    }

    fun allBlocks(): List<Block> = paragraphs.flatMap { vault.flatten(it) }

    fun find(id: Long?): Block? {
        if (id == null) return null
        fun search(block: Block): Block? {
            if (block.id == id) return block
            for (child in block.children) search(child)?.let { return it }
            return null
        }
        for (paragraph in paragraphs) search(paragraph)?.let { return it }
        return null
    }

    /** The focused block and everything it came from: lit up, like the desktop. */
    fun chainIds(): Set<Long> {
        val focused = find(focusedId) ?: return emptySet()
        val chain = mutableSetOf<Long>()
        var at: Block? = focused
        while (at != null) {
            chain.add(at.id)
            at = at.parent
        }
        return chain
    }

    /** Put the caret in a block at a place in its raw text. */
    fun focusAt(block: Block, offset: Int) {
        val value = block.field.value
        block.field.value = value.copy(selection = TextRange(offset.coerceIn(0, value.text.length)))
        focusedId = block.id
    }

    fun addBranchTo(block: Block) {
        val thought = Block("")
        thought.parent = block
        block.children.add(thought)
        focusedId = thought.id
        structural++
        edited()
    }

    fun addParagraphAfter(block: Block) {
        var top: Block = block
        while (top.parent != null) top = top.parent!!
        val paragraph = Block("")
        val index = paragraphs.indexOf(top)
        paragraphs.add(if (index >= 0) index + 1 else paragraphs.size, paragraph)
        focusedId = paragraph.id
        structural++
        edited()
    }

    fun addParagraphAtEnd() {
        // An empty last paragraph is already the place to write: go there.
        val last = paragraphs.lastOrNull()
        if (last != null && last.text.isBlank() && last.children.isEmpty()) {
            focusAt(last, 0)
            return
        }
        val paragraph = Block("")
        paragraphs.add(paragraph)
        focusedId = paragraph.id
        structural++
        edited()
    }

    fun deleteBlock(block: Block) {
        val parent = block.parent
        if (parent == null) {
            if (paragraphs.size <= 1 && block.children.isEmpty()) {
                setText(block, "", 0)
                return
            }
            val index = paragraphs.indexOf(block)
            paragraphs.remove(block)
            if (paragraphs.isEmpty()) paragraphs.add(Block(""))
            deleted = Deleted(block, null, index)
            focusedId = null
        } else {
            val index = parent.children.indexOf(block)
            parent.children.remove(block)
            deleted = Deleted(block, parent, index)
            focusAt(parent, parent.text.length)
        }
        undoTick++
        structural++
        edited()
    }

    fun undoDelete() {
        val (block, parent, index) = deleted ?: return
        if (parent == null) {
            // Undoing the last paragraph replaces the blank one put in its place.
            val only = paragraphs.singleOrNull()
            if (only != null && only.text.isBlank() && only.children.isEmpty()) paragraphs.clear()
            paragraphs.add(index.coerceIn(0, paragraphs.size), block)
        } else {
            parent.children.add(index.coerceIn(0, parent.children.size), block)
        }
        deleted = null
        undoTick++
        focusedId = null
        structural++
        edited()
    }

    /** Replace a block's text, moving the caret by [shift] so it stays by the same word. */
    private fun setText(block: Block, newText: String, shift: Int) {
        val old = block.field.value
        val start = (old.selection.start + shift).coerceIn(0, newText.length)
        val end = (old.selection.end + shift).coerceIn(0, newText.length)
        block.text = newText
        block.field.value = TextFieldValue(newText, TextRange(start, end))
    }

    /** Tick or untick a block that has a box. */
    fun toggleTick(block: Block) {
        val text = block.text
        val newText = when {
            text.startsWith("[x] ") || text.startsWith("[X] ") -> "[ ] " + text.drop(4)
            text.startsWith("[ ] ") -> "[x] " + text.drop(4)
            else -> return
        }
        setText(block, newText, 0)
        edited()
    }

    /** Give a block a box to tick, or take it away. */
    fun toggleBox(block: Block) {
        if (checkboxPrefix(block.text) > 0) setText(block, block.text.drop(4), -4)
        else setText(block, "[ ] " + block.text, 4)
        edited()
    }

    fun wordCount(): Int = paragraphs.sumOf { it.wordCount() }
}

fun isChecked(text: String): Boolean =
    text.startsWith("[x] ") || text.startsWith("[X] ")

fun checkboxPrefix(text: String): Int = when {
    text.startsWith("[ ] ") || text.startsWith("[x] ") || text.startsWith("[X] ") -> 4
    else -> 0
}

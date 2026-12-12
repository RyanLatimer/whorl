package dev.ryanlatimer.whorl

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.outlined.CreateNewFolder
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.TextButton
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.BarChart
import androidx.compose.material.icons.outlined.Home
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.time.LocalDate
import java.time.YearMonth
import java.time.format.DateTimeFormatter
import java.util.Locale

private val monthFmt: DateTimeFormatter = DateTimeFormatter.ofPattern("MMMM yyyy", Locale.getDefault())
private val dowShortFmt: DateTimeFormatter = DateTimeFormatter.ofPattern("EEE", Locale.getDefault())

private class DrawerData(val notes: List<NoteInfo>, val folders: List<String>, val days: List<Pair<LocalDate, String>>)

/** One row of the notes in the drawer: a folder, or a note, so far in. */
sealed interface NoteRow {
    val depth: Int
    val key: String

    data class Folder(val path: String, override val depth: Int, val count: Int, val closed: Boolean) : NoteRow {
        override val key get() = "folder:$path"
    }

    data class Note(val info: NoteInfo, override val depth: Int) : NoteRow {
        override val key get() = "note:${info.path}"
    }
}

/**
 * The notes as the drawer lists them, as in the desktop sidebar: in each folder its folders by
 * name, then its notes as [notes] has them (the last one written in first). A closed folder's
 * insides aren't listed.
 */
fun noteTree(folders: List<String>, notes: List<NoteInfo>, closed: Collection<String>): List<NoteRow> {
    val notesIn = notes.groupBy { parentOf(it.path) }
    val foldersIn = folders.groupBy { parentOf(it) }
    val out = mutableListOf<NoteRow>()
    fun walk(folder: String, depth: Int) {
        for (child in foldersIn[folder].orEmpty().sortedWith(compareBy(String.CASE_INSENSITIVE_ORDER) { it.substringAfterLast('/') })) {
            val shut = child in closed
            out += NoteRow.Folder(child, depth, notesIn[child].orEmpty().size, shut)
            if (!shut) walk(child, depth + 1)
        }
        for (note in notesIn[folder].orEmpty()) out += NoteRow.Note(note, depth)
    }
    walk("", 0)
    return out
}

/**
 * The days as the drawer lists them, newest first: the written ones, and [today] and the day
 * that's open ([openDay]) even with nothing written in them, as on desktop — so an empty day
 * can still be long-pressed and deleted (it closes it).
 */
fun drawerDays(days: List<Pair<LocalDate, String>>, today: LocalDate, openDay: LocalDate?): List<Pair<LocalDate, String>> {
    // Each date once: the drawer keys its rows by date, and a repeated key crashes it — which
    // the open day being today, empty, did on every launch.
    val listed = days.distinctBy { it.first }.toMutableList()
    val have = listed.mapTo(mutableSetOf()) { it.first }
    for (date in listOf(today, openDay)) {
        if (date != null && have.add(date)) listed += date to ""
    }
    return listed.sortedByDescending { it.first }
}

/** What the drawer is asking about, in a dialog over it. */
private sealed interface Ask {
    data class NewFolder(val parent: String) : Ask
    data class RenameFolder(val path: String) : Ask
    data class DeleteFolder(val path: String) : Ask
    data class MoveNote(val path: String) : Ask
    data class DeleteNote(val path: String, val title: String) : Ask
    data class DeleteDay(val date: LocalDate) : Ask
}

/** The drawer: notes in their folders, then days by month, as in the desktop sidebar. */
@Composable
fun DrawerSheet(
    colors: WhorlColors,
    state: EditorState,
    atHome: Boolean,
    onHome: () -> Unit,
    onSearch: () -> Unit,
    onOpenPage: (PageRef) -> Unit,
    onRenameNote: (PageRef) -> Unit,
    /** A new note in this folder ("" for the top of Notes). */
    onNewNote: (String) -> Unit,
    onNewFolder: (parent: String, name: String) -> Unit,
    onRenameFolder: (path: String, name: String) -> Unit,
    onDeleteFolder: (String) -> Unit,
    onMoveNote: (path: String, folder: String) -> Unit,
    onDeleteNote: (String) -> Unit,
    onDeleteDay: (LocalDate) -> Unit,
    onStats: () -> Unit,
    onSettings: () -> Unit,
    onLockVault: (() -> Unit)? = null,
) {
    // Read off the main thread: a long journal is a lot of files.
    val data by produceState<DrawerData?>(null, state.sidebarTick) {
        value = withContext(Dispatchers.IO) {
            DrawerData(
                notes = state.vault.notes(),
                folders = state.vault.folders(),
                days = state.vault.days().map { it to firstContentLine(state.vault, state.vault.dayFile(it)) },
            )
        }
    }
    val page = state.page
    val today = journalToday()
    val byMonth = remember(data, page, today) {
        drawerDays(data?.days.orEmpty(), today, (page as? PageRef.Day)?.date).groupBy { YearMonth.from(it.first) }
    }
    val rows = remember(data, state.closedFolders.toList()) {
        noteTree(data?.folders.orEmpty(), data?.notes.orEmpty(), state.closedFolders.toSet())
    }
    // Long-press a row for what can be done with it: the mobile right-click.
    var menu by remember { mutableStateOf<String?>(null) }
    var ask by remember { mutableStateOf<Ask?>(null) }

    when (val asking = ask) {
        null -> {}
        is Ask.NewFolder -> NameDialog(colors, "New folder", "", "Make", onDismiss = { ask = null }) {
            ask = null
            onNewFolder(asking.parent, it)
        }
        is Ask.RenameFolder -> NameDialog(colors, "Rename folder", asking.path.substringAfterLast('/'), "Rename", onDismiss = { ask = null }) {
            ask = null
            onRenameFolder(asking.path, it)
        }
        is Ask.DeleteFolder -> ConfirmDialog(
            colors, "Delete “${asking.path.substringAfterLast('/')}”?",
            "It moves to the Deleted folder with every note in it.", onDismiss = { ask = null },
        ) {
            ask = null
            onDeleteFolder(asking.path)
        }
        is Ask.DeleteNote -> ConfirmDialog(colors, "Delete “${asking.title}”?", "It moves to the Deleted folder.", onDismiss = { ask = null }) {
            ask = null
            onDeleteNote(asking.path)
        }
        is Ask.DeleteDay -> ConfirmDialog(colors, "Delete “${shortDate(asking.date)}”?", "It moves to the Deleted folder.", onDismiss = { ask = null }) {
            ask = null
            onDeleteDay(asking.date)
        }
        is Ask.MoveNote -> MoveDialog(colors, data?.folders.orEmpty(), parentOf(asking.path), onDismiss = { ask = null }) {
            ask = null
            onMoveNote(asking.path, it)
        }
    }

    ModalDrawerSheet(
        modifier = Modifier.width(316.dp),
        drawerShape = RectangleShape,
        drawerContainerColor = colors.page,
        drawerContentColor = colors.ink,
        windowInsets = WindowInsets(0),
    ) {
        Row(Modifier.fillMaxHeight()) {
            Column(Modifier.weight(1f).fillMaxHeight()) {
                Column(Modifier.statusBarsPadding().padding(start = 20.dp, end = 12.dp, top = 14.dp)) {
                    Text("Whorl", fontFamily = GeistPixel, fontSize = 26.sp, color = colors.ink)
                    Spacer(Modifier.height(14.dp))
                    Row(
                        Modifier.fillMaxWidth().height(42.dp)
                            .clip(RoundedCornerShape(Metrics.corner))
                            .border(1.dp, colors.line, RoundedCornerShape(Metrics.corner))
                            .tappable(onClick = onSearch)
                            .padding(horizontal = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Outlined.Search, contentDescription = null, tint = colors.muted, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(10.dp))
                        Text("Search", fontFamily = Geist, fontSize = 15.sp, color = colors.muted)
                    }
                    Spacer(Modifier.height(6.dp))
                    IconRow(colors, "Home", Icons.Outlined.Home, onHome)
                }

                LazyColumn(
                    Modifier.weight(1f).fillMaxWidth(),
                    contentPadding = PaddingValues(start = 8.dp, end = 8.dp, top = 12.dp, bottom = 12.dp),
                ) {
                    item(key = "notes-head") {
                        Row(
                            Modifier.fillMaxWidth().height(40.dp).padding(start = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            DrawerHeading(colors, "Notes", Modifier.weight(1f))
                            TapIconButton(onClick = { ask = Ask.NewFolder("") }) {
                                Icon(Icons.Outlined.CreateNewFolder, contentDescription = "New folder", tint = colors.soft, modifier = Modifier.size(20.dp))
                            }
                            TapIconButton(onClick = { onNewNote("") }) {
                                Icon(Icons.Rounded.Add, contentDescription = "New note", tint = colors.soft, modifier = Modifier.size(20.dp))
                            }
                        }
                    }
                    if (data != null && rows.isEmpty()) {
                        item(key = "no-notes") {
                            Text(
                                "No notes yet",
                                fontFamily = Geist, fontSize = 14.sp, color = colors.muted,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                            )
                        }
                    }
                    items(rows, key = { it.key }) { row ->
                        val inset = Modifier.padding(start = (row.depth * 16).dp)
                        when (row) {
                            is NoteRow.Folder -> Box(inset) {
                                DrawerItem(
                                    colors, open = false,
                                    onClick = {
                                        if (row.closed) state.closedFolders.remove(row.path) else state.closedFolders.add(row.path)
                                    },
                                    onLongClick = { menu = row.key },
                                    haptic = Haptic.Tick,
                                ) {
                                    Icon(
                                        if (row.closed) Icons.AutoMirrored.Rounded.KeyboardArrowRight else Icons.Rounded.KeyboardArrowDown,
                                        contentDescription = null, tint = colors.muted, modifier = Modifier.size(18.dp),
                                    )
                                    Spacer(Modifier.width(8.dp))
                                    Text(
                                        row.path.substringAfterLast('/'),
                                        fontFamily = Geist, fontSize = 15.sp, color = colors.soft,
                                        maxLines = 1, overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.weight(1f),
                                    )
                                    Text(row.count.toString(), fontFamily = Geist, fontSize = 13.sp, color = colors.muted, style = Tabular)
                                }
                                DrawerMenu(colors, menu == row.key, onDismiss = { menu = null }) {
                                    MenuItem(colors, "New note") { menu = null; onNewNote(row.path) }
                                    MenuItem(colors, "New folder") { menu = null; ask = Ask.NewFolder(row.path) }
                                    MenuItem(colors, "Rename") { menu = null; ask = Ask.RenameFolder(row.path) }
                                    MenuItem(colors, "Delete") { menu = null; ask = Ask.DeleteFolder(row.path) }
                                }
                            }
                            is NoteRow.Note -> Box(inset) {
                                val note = row.info
                                val open = !atHome && page is PageRef.Note && page.path == note.path
                                DrawerItem(
                                    colors, open,
                                    onClick = { onOpenPage(PageRef.Note(note.path)) },
                                    onLongClick = { menu = row.key },
                                ) {
                                    Text(
                                        note.title,
                                        fontFamily = Geist, fontSize = 15.sp,
                                        fontWeight = if (open) FontWeight.Medium else FontWeight.Normal,
                                        color = if (open) colors.ink else colors.soft,
                                        maxLines = 1, overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                DrawerMenu(colors, menu == row.key, onDismiss = { menu = null }) {
                                    MenuItem(colors, "Rename") { menu = null; onRenameNote(PageRef.Note(note.path)) }
                                    MenuItem(colors, "Move to…") { menu = null; ask = Ask.MoveNote(note.path) }
                                    MenuItem(colors, "Delete") { menu = null; ask = Ask.DeleteNote(note.path, note.title) }
                                }
                            }
                        }
                    }

                    item(key = "days-head") {
                        Column {
                            Spacer(Modifier.height(12.dp))
                            DrawerHeading(colors, "Days", Modifier.padding(start = 12.dp, top = 8.dp, bottom = 4.dp))
                        }
                    }
                    for ((month, monthDays) in byMonth) {
                        item(key = "month:$month") {
                            SectionLabel(
                                colors, month.format(monthFmt),
                                Modifier.padding(start = 12.dp, top = 14.dp, bottom = 6.dp),
                            )
                        }
                        items(monthDays, key = { "day:" + it.first }) { (date, snippet) ->
                            val open = !atHome && page is PageRef.Day && page.date == date
                            val isToday = date == today
                            Box {
                                DrawerItem(
                                    colors, open,
                                    onClick = { onOpenPage(PageRef.Day(date)) },
                                    onLongClick = { menu = "day:$date" },
                                ) {
                                    Text(
                                        date.dayOfMonth.toString(),
                                        fontFamily = Geist, fontSize = 15.sp,
                                        fontWeight = FontWeight.Medium,
                                        color = if (open || isToday) colors.ink else colors.soft,
                                        style = Tabular,
                                        textAlign = TextAlign.End,
                                        modifier = Modifier.width(22.dp),
                                    )
                                    Text(
                                        if (isToday) "Today" else date.format(dowShortFmt),
                                        fontFamily = Geist, fontSize = 12.sp,
                                        color = if (isToday) colors.ink else colors.muted,
                                        maxLines = 1,
                                        modifier = Modifier.padding(start = 10.dp).width(44.dp),
                                    )
                                    Text(
                                        snippet.ifBlank { "—" },
                                        fontFamily = Geist, fontSize = 14.sp,
                                        color = if (open) colors.ink else colors.soft,
                                        maxLines = 1, overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.weight(1f),
                                    )
                                }
                                DrawerMenu(colors, menu == "day:$date", onDismiss = { menu = null }) {
                                    MenuItem(colors, "Delete") { menu = null; ask = Ask.DeleteDay(date) }
                                }
                            }
                        }
                    }
                }

                // Always in reach, however long the journal gets.
                Hairline(colors)
                Column(Modifier.navigationBarsPadding().padding(8.dp)) {
                    IconRow(colors, "Statistics", Icons.Outlined.BarChart, onStats)
                    IconRow(colors, "Settings", Icons.Outlined.Settings, onSettings)
                    if (onLockVault != null && state.vault.isSealedVault()) {
                        IconRow(colors, "Lock", Icons.Outlined.Lock, onLockVault)
                    }
                }
            }
            VerticalHairline(colors)
        }
    }
}

@Composable
private fun DrawerHeading(colors: WhorlColors, text: String, modifier: Modifier = Modifier) {
    Text(
        text,
        fontFamily = Geist, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
        color = colors.ink, modifier = modifier,
    )
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun DrawerItem(
    colors: WhorlColors,
    open: Boolean,
    onClick: () -> Unit,
    onLongClick: (() -> Unit)? = null,
    haptic: Haptic = Haptic.Tap,
    content: @Composable RowScope.() -> Unit,
) {
    val haptics = LocalHaptics.current
    val tap = if (onLongClick != null) {
        // The long press is felt already: Compose plays that one.
        Modifier.combinedClickable(onClick = { haptics.play(haptic); onClick() }, onLongClick = onLongClick)
    } else {
        Modifier.tappable(haptic = haptic, onClick = onClick)
    }
    Row(
        Modifier.fillMaxWidth().height(Metrics.rowHeight)
            .clip(RoundedCornerShape(Metrics.smallCorner))
            .background(if (open) colors.on else Color.Transparent)
            .then(tap)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) { content() }
}

@Composable
private fun DrawerMenu(colors: WhorlColors, expanded: Boolean, onDismiss: () -> Unit, content: @Composable () -> Unit) {
    DropdownMenu(
        expanded = expanded, onDismissRequest = onDismiss,
        shape = RoundedCornerShape(Metrics.corner), containerColor = colors.surface,
        border = BorderStroke(1.dp, colors.line), shadowElevation = 0.dp, tonalElevation = 0.dp,
    ) { content() }
}

@Composable
private fun MenuItem(colors: WhorlColors, label: String, onClick: () -> Unit) {
    val haptics = LocalHaptics.current
    DropdownMenuItem(
        text = { Text(label, fontFamily = Geist, fontSize = 15.sp, color = colors.ink) },
        onClick = { haptics.play(Haptic.Tap); onClick() },
    )
}

/** A dialog over the drawer, in the app's own greys. */
@Composable
private fun DrawerDialog(
    colors: WhorlColors,
    title: String,
    action: String,
    onDismiss: () -> Unit,
    onConfirm: (() -> Unit)?,
    haptic: Haptic = Haptic.Done,
    content: @Composable () -> Unit,
) {
    val haptics = LocalHaptics.current
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(Metrics.corner),
        containerColor = colors.page,
        tonalElevation = 0.dp,
        modifier = Modifier.border(1.dp, colors.line, RoundedCornerShape(Metrics.corner)),
        title = { Text(title, fontFamily = Geist, fontSize = 17.sp, fontWeight = FontWeight.Medium, color = colors.ink) },
        text = content,
        dismissButton = {
            TextButton(onClick = { haptics.play(Haptic.Tap); onDismiss() }) { Text("Cancel", fontFamily = Geist, fontSize = 15.sp, color = colors.muted) }
        },
        confirmButton = {
            if (onConfirm != null) {
                TextButton(onClick = { haptics.play(haptic); onConfirm() }) { Text(action, fontFamily = Geist, fontSize = 15.sp, color = colors.ink) }
            }
        },
    )
}

/** A folder's name, typed: new, or the old one selected to type over. */
@Composable
private fun NameDialog(colors: WhorlColors, title: String, initial: String, action: String, onDismiss: () -> Unit, onDone: (String) -> Unit) {
    var name by remember { mutableStateOf(TextFieldValue(initial, TextRange(0, initial.length))) }
    val haptics = LocalHaptics.current
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    val done = { if (name.text.isNotBlank()) onDone(name.text) }
    // Nothing happens without a name.
    val feel = if (name.text.isNotBlank()) Haptic.Done else Haptic.Wrong
    DrawerDialog(colors, title, action, onDismiss, onConfirm = done, haptic = feel) {
        BasicTextField(
            value = name,
            onValueChange = { name = it.copy(text = it.text.replace('\n', ' ')) },
            singleLine = true,
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences, imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = { haptics.play(feel); done() }),
            textStyle = TextStyle(fontFamily = Geist, fontSize = 15.sp, color = colors.ink),
            cursorBrush = SolidColor(colors.ink),
            decorationBox = { inner ->
                Box {
                    if (name.text.isEmpty()) Text("Folder name", fontFamily = Geist, fontSize = 15.sp, color = colors.muted)
                    inner()
                }
            },
            modifier = Modifier.fillMaxWidth().focusRequester(focus)
                .clip(RoundedCornerShape(Metrics.corner))
                .background(colors.surface)
                .border(1.dp, colors.line, RoundedCornerShape(Metrics.corner))
                .padding(horizontal = 14.dp, vertical = 12.dp),
        )
    }
}

@Composable
private fun ConfirmDialog(colors: WhorlColors, title: String, text: String, onDismiss: () -> Unit, onConfirm: () -> Unit) {
    DrawerDialog(colors, title, "Delete", onDismiss, onConfirm, haptic = Haptic.Heavy) {
        Text(text, fontFamily = Geist, fontSize = 15.sp, color = colors.soft)
    }
}

/** Where a note goes: the top of Notes, or any folder in it. Where it is now can't be picked. */
@Composable
private fun MoveDialog(colors: WhorlColors, folders: List<String>, from: String, onDismiss: () -> Unit, onMove: (String) -> Unit) {
    DrawerDialog(colors, "Move to", "", onDismiss, onConfirm = null) {
        LazyColumn(Modifier.heightIn(max = 360.dp)) {
            items(listOf("") + folders) { folder ->
                val here = folder == from
                Row(
                    Modifier.fillMaxWidth().height(Metrics.rowHeight)
                        .clip(RoundedCornerShape(Metrics.smallCorner))
                        .background(if (here) colors.on else Color.Transparent)
                        .tappable(enabled = !here, haptic = Haptic.Done) { onMove(folder) }
                        .padding(start = (12 + 16 * folder.count { it == '/' }).dp, end = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Outlined.Folder, contentDescription = null, tint = colors.muted, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(10.dp))
                    Text(
                        if (folder.isEmpty()) "Notes" else folder.substringAfterLast('/'),
                        fontFamily = Geist, fontSize = 15.sp, color = if (here) colors.muted else colors.ink,
                        maxLines = 1, overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

/** The first thing written on a page, as it reads, for the drawer. */
fun firstContentLine(vault: Vault, file: File): String {
    if (!file.exists()) return ""
    val text = vault.readPageTextOrEmpty(file)
    for (line in text.lineSequence()) {
        if (line.isBlank() || line.trimStart().startsWith("# ")) continue
        val plain = plainLine(line)
        if (plain.isNotEmpty()) return plain.take(64)
    }
    return ""
}

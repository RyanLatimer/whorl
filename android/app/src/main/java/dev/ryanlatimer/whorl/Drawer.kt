package dev.ryanlatimer.whorl

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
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
import androidx.compose.material3.IconButton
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

private class DrawerData(val notes: List<NoteInfo>, val days: List<Pair<LocalDate, String>>)

/** The drawer: notes, then days by month, as in the desktop sidebar. */
@Composable
fun DrawerSheet(
    colors: WhorlColors,
    state: EditorState,
    atHome: Boolean,
    onHome: () -> Unit,
    onSearch: () -> Unit,
    onOpenPage: (PageRef) -> Unit,
    onRenameNote: (PageRef) -> Unit,
    onNewNote: () -> Unit,
    onStats: () -> Unit,
    onSettings: () -> Unit,
    onLockVault: (() -> Unit)? = null,
) {
    // Read off the main thread: a long journal is a lot of files.
    val data by produceState<DrawerData?>(null, state.sidebarTick) {
        value = withContext(Dispatchers.IO) {
            DrawerData(
                notes = state.vault.notes(),
                days = state.vault.days().map { it to firstContentLine(state.vault, state.vault.dayFile(it)) },
            )
        }
    }
    val page = state.page
    val today = journalToday()
    val byMonth = remember(data) { data?.days.orEmpty().groupBy { YearMonth.from(it.first) } }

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
                            .clickable(onClick = onSearch)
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
                            IconButton(onClick = onNewNote) {
                                Icon(Icons.Rounded.Add, contentDescription = "New note", tint = colors.soft, modifier = Modifier.size(20.dp))
                            }
                        }
                    }
                    val notes = data?.notes.orEmpty()
                    if (data != null && notes.isEmpty()) {
                        item(key = "no-notes") {
                            Text(
                                "No notes yet",
                                fontFamily = Geist, fontSize = 14.sp, color = colors.muted,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                            )
                        }
                    }
                    items(notes, key = { "note:" + it.file.name }) { note ->
                        val open = !atHome && page is PageRef.Note && page.fileName == note.file.name
                        DrawerItem(
                            colors, open,
                            onClick = { onOpenPage(PageRef.Note(note.file.name)) },
                            // Long-press a note to rename it: the mobile double-click.
                            onLongClick = { onRenameNote(PageRef.Note(note.file.name)) },
                        ) {
                            Text(
                                note.title,
                                fontFamily = Geist, fontSize = 15.sp,
                                fontWeight = if (open) FontWeight.Medium else FontWeight.Normal,
                                color = if (open) colors.ink else colors.soft,
                                maxLines = 1, overflow = TextOverflow.Ellipsis,
                            )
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
                            DrawerItem(colors, open, onClick = { onOpenPage(PageRef.Day(date)) }) {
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
                        }
                    }
                }

                // Always in reach, however long the journal gets.
                Hairline(colors)
                Column(Modifier.navigationBarsPadding().padding(8.dp)) {
                    IconRow(colors, "Statistics", Icons.Outlined.BarChart, onStats)
                    IconRow(colors, "Settings", Icons.Outlined.Settings, onSettings)
                    if (onLockVault != null && state.vault.isSealedVault()) {
                        IconRow(colors, "Lock vault", Icons.Outlined.Lock, onLockVault)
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
    content: @Composable () -> Unit,
) {
    val tap = if (onLongClick != null) {
        Modifier.combinedClickable(onClick = onClick, onLongClick = onLongClick)
    } else {
        Modifier.clickable(onClick = onClick)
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

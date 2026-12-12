package dev.ryanlatimer.whorl

import android.os.Build
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Menu
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material3.Icon
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.time.DayOfWeek
import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.roundToInt

// ---------------------------------------------------------------------------
// Statistics: figures, streaks, and a year of days.

private class Stats(
    val wordsByDay: Map<LocalDate, Int>,
    val totalWords: Int,
    val daysWritten: Int,
    val current: Int,
    val longest: Int,
    val notes: Int,
    val noteWords: Int,
)

private fun computeStats(vault: Vault): Stats {
    val today = journalToday()
    // A note has no date of its own, so its words go on the day it was last changed.
    val notes = vault.notes()
    val wordsByDay = vault.days().associateWith { vault.dayWords(it) }.toMutableMap()
    for (note in notes) {
        if (note.changed > 0) {
            val day = journalToday(LocalDateTime.ofInstant(Instant.ofEpochMilli(note.changed), ZoneId.systemDefault()))
            wordsByDay[day] = (wordsByDay[day] ?: 0) + note.words
        }
    }
    // What's been deleted was still written, so it counts where it would have.
    var undated = 0
    for ((day, words) in deletedWords(vault)) {
        if (day != null) wordsByDay[day] = (wordsByDay[day] ?: 0) + words else undated += words
    }
    val written = wordsByDay.filterValues { it > 0 }.keys.sorted()
    val writtenSet = written.toHashSet()
    var current = 0
    var cursor = today
    // A streak isn't broken until today is over.
    if (cursor !in writtenSet) cursor = cursor.minusDays(1)
    while (cursor in writtenSet) {
        current++
        cursor = cursor.minusDays(1)
    }
    var longest = 0
    var run = 0
    var previous: LocalDate? = null
    for (day in written) {
        run = if (previous != null && day == previous.plusDays(1)) run + 1 else 1
        longest = maxOf(longest, run)
        previous = day
    }
    return Stats(wordsByDay, wordsByDay.values.sum() + undated, written.size, current, longest, notes.size, notes.sumOf { it.words })
}

/** A deleted day named for its date, or its date and a number when that day was deleted again. */
private val deletedDay = Regex("""(\d{4}-\d{2}-\d{2})(?: \d+)?\.whorl""")

/**
 * The words in each page in Deleted, with the day they were written on: a deleted day's own
 * date, or the day a note was last changed (moving it to Deleted keeps that), as on the desktop.
 */
private fun deletedWords(vault: Vault): List<Pair<LocalDate?, Int>> =
    vault.deletedDir.walkTopDown()
        .onEnter { dir -> dir == vault.deletedDir || (!dir.name.startsWith(".") && !isLink(dir)) }
        .filter { it.isFile && it.name.endsWith(".whorl") && !it.name.startsWith(".") }
        .mapNotNull { file ->
            val source = vault.readPageTextOrEmpty(file)
            if (source.isBlank()) return@mapNotNull null
            val date = deletedDay.matchEntire(file.name)?.let { runCatching { LocalDate.parse(it.groupValues[1]) }.getOrNull() }
            val words = WhorlFormat.parse(if (date != null) source else vault.bodyOf(source)).sumOf { it.wordCount() }
            val day = date ?: file.lastModified().takeIf { it > 0 }?.let {
                journalToday(LocalDateTime.ofInstant(Instant.ofEpochMilli(it), ZoneId.systemDefault()))
            }
            day to words
        }
        .toList()

private val monthShortFmt: DateTimeFormatter = DateTimeFormatter.ofPattern("MMM", Locale.getDefault())
private val Cell = 14.dp
private val CellGap = 3.dp

@Composable
fun StatsScreen(
    colors: WhorlColors,
    vault: Vault,
    state: EditorState,
    onBack: () -> Unit,
    onOpenDay: (LocalDate) -> Unit,
) {
    val stats by produceState<Stats?>(null, state.sidebarTick) {
        value = withContext(Dispatchers.IO) { computeStats(vault) }
    }
    val scroll = rememberScrollState()

    Column(Modifier.fillMaxSize().background(colors.page)) {
        ScreenBar(colors, "Statistics", onBack, scrolled = scroll.value > 0)
        Column(
            Modifier.weight(1f).fillMaxWidth().verticalScroll(scroll)
                .navigationBarsPadding()
                .padding(horizontal = Metrics.gutter, vertical = 8.dp),
        ) {
            val s = stats
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Figure(colors, s?.totalWords?.let(::grouped), "Words", Modifier.weight(1f))
                Figure(colors, s?.daysWritten?.let(::grouped), "Days written", Modifier.weight(1f))
            }
            Spacer(Modifier.height(10.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Figure(colors, s?.current?.let { "$it" }, "Current streak", Modifier.weight(1f))
                Figure(colors, s?.longest?.let { "$it" }, "Longest streak", Modifier.weight(1f))
            }
            Spacer(Modifier.height(10.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Figure(colors, s?.notes?.let(::grouped), "Notes", Modifier.weight(1f))
                Figure(colors, s?.noteWords?.let(::grouped), "Words in notes", Modifier.weight(1f))
            }
            if (s != null && s.daysWritten > 0) {
                Spacer(Modifier.height(10.dp))
                val average = (s.totalWords.toFloat() / s.daysWritten).roundToInt()
                Text(
                    "About ${grouped(average)} words on a day you write.",
                    fontFamily = Geist, fontSize = 13.sp, color = colors.muted,
                    
                )
            }

            Spacer(Modifier.height(32.dp))
            SectionLabel(colors, "A year of days")
            Spacer(Modifier.height(12.dp))
            YearGrid(colors, s?.wordsByDay.orEmpty(), onOpenDay)

            Spacer(Modifier.height(14.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Less", fontFamily = Geist, fontSize = 12.sp, color = colors.muted)
                Spacer(Modifier.width(8.dp))
                for (level in 0..4) {
                    Box(Modifier.size(11.dp).clip(RoundedCornerShape(2.5.dp)).background(shade(colors, level)))
                    Spacer(Modifier.width(3.dp))
                }
                Spacer(Modifier.width(5.dp))
                Text("More", fontFamily = Geist, fontSize = 12.sp, color = colors.muted)
            }
            Spacer(Modifier.height(6.dp))
            Text(
                "Tap a square to open that day.",
                fontFamily = Geist, fontSize = 12.sp, color = colors.muted,
            )
            Spacer(Modifier.height(24.dp))
        }
    }
}

private fun grouped(n: Int): String = String.format(Locale.getDefault(), "%,d", n)

private fun level(words: Int): Int = when {
    words <= 0 -> 0
    words < 50 -> 1
    words < 200 -> 2
    words < 500 -> 3
    else -> 4
}

private fun shade(colors: WhorlColors, level: Int): Color = when (level) {
    0 -> colors.line
    1 -> colors.ink.copy(alpha = 0.32f)
    2 -> colors.ink.copy(alpha = 0.54f)
    3 -> colors.ink.copy(alpha = 0.78f)
    else -> colors.ink
}

/** Weeks as columns, months along the top, ending on this week, scrolled to it. */
@Composable
private fun YearGrid(colors: WhorlColors, wordsByDay: Map<LocalDate, Int>, onOpenDay: (LocalDate) -> Unit) {
    val today = journalToday()
    val weeks = remember(today) {
        val start = today.minusDays(364)
        var weekStart = start.minusDays((start.dayOfWeek.value - 1).toLong())
        val out = mutableListOf<List<LocalDate>>()
        while (!weekStart.isAfter(today)) {
            out.add((0..6).map { weekStart.plusDays(it.toLong()) })
            weekStart = weekStart.plusWeeks(1)
        }
        out
    }
    val scroll = rememberScrollState()
    val haptics = LocalHaptics.current
    val weekPx = with(LocalDensity.current) { (Cell + CellGap).toPx() }
    LaunchedEffect(scroll.maxValue, weekPx) {
        scroll.scrollTo(scroll.maxValue)
        // Then each week is felt as it goes by, but not the jump to this one.
        snapshotFlow { (scroll.value / weekPx).toInt() }.drop(1).collect { haptics.play(Haptic.Flick) }
    }

    Row {
        // Weekday initials down the side, every other row, as calendars do.
        Column(Modifier.padding(top = 18.dp, end = 6.dp)) {
            for (day in DayOfWeek.entries) {
                Box(Modifier.height(Cell + CellGap), contentAlignment = Alignment.CenterStart) {
                    if (day == DayOfWeek.MONDAY || day == DayOfWeek.WEDNESDAY || day == DayOfWeek.FRIDAY) {
                        Text(
                            day.getDisplayName(java.time.format.TextStyle.SHORT, Locale.getDefault()).take(3),
                            fontFamily = Geist, fontSize = 10.sp, color = colors.muted,
                        )
                    }
                }
            }
        }
        Row(Modifier.horizontalScroll(scroll)) {
            weeks.forEachIndexed { index, week ->
                Column(Modifier.padding(end = CellGap)) {
                    // The month's name over the week it starts in.
                    Box(Modifier.width(Cell).height(18.dp)) {
                        val first = week.firstOrNull { it.dayOfMonth == 1 }
                        if (first != null && index < weeks.lastIndex - 1) {
                            Text(
                                first.format(monthShortFmt),
                                fontFamily = Geist, fontSize = 10.sp, color = colors.muted,
                                softWrap = false,
                                modifier = Modifier.wrapContentWidth(Alignment.Start, unbounded = true),
                            )
                        }
                    }
                    for (date in week) {
                        val future = date.isAfter(today)
                        Box(
                            Modifier.padding(bottom = CellGap).size(Cell)
                                .clip(RoundedCornerShape(3.dp))
                                .background(if (future) Color.Transparent else shade(colors, level(wordsByDay[date] ?: 0)))
                                .then(
                                    if (date == today) Modifier.border(1.5.dp, colors.ink, RoundedCornerShape(3.dp))
                                    else Modifier,
                                )
                                .then(if (!future) Modifier.tappable(haptic = Haptic.Tick) { onOpenDay(date) } else Modifier),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun Figure(colors: WhorlColors, value: String?, label: String, modifier: Modifier = Modifier) {
    Column(
        modifier
            .clip(RoundedCornerShape(Metrics.corner))
            .border(1.dp, colors.line, RoundedCornerShape(Metrics.corner))
            .padding(horizontal = 16.dp, vertical = 14.dp),
    ) {
        Text(
            value ?: "–",
            fontFamily = GeistPixel, fontSize = 32.sp, lineHeight = 38.sp, color = colors.ink,
            maxLines = 1,
        )
        Spacer(Modifier.height(2.dp))
        Text(label, fontFamily = Geist, fontSize = 13.sp, color = colors.muted, maxLines = 1)
    }
}

// ---------------------------------------------------------------------------
// Settings.

/** The text sizes offered: a few clear steps rather than a fiddly slider. */
private val Sizes = listOf(0.9f to "Small", 1f to "Default", 1.15f to "Large", 1.3f to "Larger")

@Composable
fun SettingsScreen(
    colors: WhorlColors,
    vault: Vault,
    themeMode: ThemeMode,
    zoom: Float,
    onThemeMode: (ThemeMode) -> Unit,
    onZoom: (Float) -> Unit,
    onBack: () -> Unit,
    syncConfig: SyncConfig,
    syncStatus: String,
    syncing: Boolean,
    onSyncConfig: (url: String, token: String, vaultName: String) -> Unit,
    onSyncNow: () -> Unit,
    onLockVault: () -> Unit = {},
    serverStatus: String = "Not checked",
    serverBusy: Boolean = false,
    serverTooOld: Boolean = false,
    onCheckServer: () -> Unit = {},
    onUpdateServer: () -> Unit = {},
) {
    val scroll = rememberScrollState()
    // Asking the server about itself, fresh each time Settings opens.
    LaunchedEffect(Unit) { onCheckServer() }
    val context = LocalContext.current
    val version = remember {
        runCatching {
            val pm = context.packageManager
            val info = if (Build.VERSION.SDK_INT >= 33) {
                pm.getPackageInfo(context.packageName, android.content.pm.PackageManager.PackageInfoFlags.of(0))
            } else {
                @Suppress("DEPRECATION") pm.getPackageInfo(context.packageName, 0)
            }
            info.versionName
        }.getOrNull() ?: ""
    }
    // This copy of Whorl itself: the newest release, once checked for.
    val updater = remember(context) { AppUpdater(context) }
    val updateScope = rememberCoroutineScope()
    val haptics = LocalHaptics.current
    var appUpdateStatus by remember { mutableStateOf("") }
    var appUpdateBusy by remember { mutableStateOf(false) }
    var availableRelease by remember { mutableStateOf<Release?>(null) }

    fun checkAppUpdate() {
        if (appUpdateBusy) return
        appUpdateBusy = true
        appUpdateStatus = "Checking…"
        updateScope.launch {
            try {
                val newest = updater.latest(version)
                if (newest == null) {
                    appUpdateStatus = "Up to date"
                } else {
                    availableRelease = newest
                    appUpdateStatus = "${newest.version} is out"
                }
                haptics.play(Haptic.Done)
            } catch (e: Exception) {
                appUpdateStatus = "Couldn’t check for updates"
                // Leaving Settings ends it too, and that's no failure.
                if (e !is CancellationException) haptics.play(Haptic.Wrong)
            } finally {
                appUpdateBusy = false
            }
        }
    }

    fun downloadAppUpdate() {
        val release = availableRelease ?: return
        if (appUpdateBusy) return
        appUpdateBusy = true
        appUpdateStatus = "Downloading…"
        updateScope.launch {
            try {
                val apk = updater.download(release)
                haptics.play(Haptic.Done)
                appUpdateStatus = if (updater.install(apk)) {
                    "Opening the installer…"
                } else {
                    "Allow installs for Whorl in system Settings, then tap Download again"
                }
            } catch (e: Exception) {
                appUpdateStatus = e.message?.takeIf { it.contains("damaged") }
                    ?: "Couldn’t download the update"
                // Leaving Settings ends it too, and that's no failure.
                if (e !is CancellationException) haptics.play(Haptic.Wrong)
            } finally {
                appUpdateBusy = false
            }
        }
    }

    Column(Modifier.fillMaxSize().background(colors.page)) {
        ScreenBar(colors, "Settings", onBack, scrolled = scroll.value > 0)
        Column(
            Modifier.weight(1f).fillMaxWidth().verticalScroll(scroll)
                .navigationBarsPadding()
                .padding(horizontal = Metrics.gutter),
        ) {
            SettingsSection(colors, "Theme") {
                Segmented(
                    colors,
                    options = ThemeMode.entries.map { it.name },
                    selected = themeMode.ordinal,
                    onSelect = { onThemeMode(ThemeMode.entries[it]) },
                )
            }

            SettingsSection(colors, "Text size") {
                val selected = Sizes.indices.minBy { kotlin.math.abs(Sizes[it].first - zoom) }
                Segmented(
                    colors,
                    options = Sizes.map { it.second },
                    selected = selected,
                    onSelect = { onZoom(Sizes[it].first) },
                )
                Spacer(Modifier.height(12.dp))
                // What the writing will look like.
                Box(
                    Modifier.fillMaxWidth()
                        .clip(RoundedCornerShape(Metrics.corner))
                        .border(1.dp, colors.line, RoundedCornerShape(Metrics.corner))
                        .padding(horizontal = 14.dp, vertical = 12.dp),
                ) {
                    Text(
                        "The light on the way home was worth the walk.",
                        fontFamily = Geist, fontSize = 17.sp * zoom, lineHeight = 27.sp * zoom,
                        color = colors.ink,
                    )
                }
            }

            SettingsSection(colors, "Sync") {
                var urlField by remember { mutableStateOf(TextFieldValue(syncConfig.url)) }
                var tokenField by remember { mutableStateOf(TextFieldValue(syncConfig.token)) }
                var vaultField by remember { mutableStateOf(TextFieldValue(syncConfig.vaultName)) }
                fun saveSync() = onSyncConfig(urlField.text, tokenField.text, vaultField.text)
                SyncField(colors, "Server", urlField, placeholder = "https://whorl.example.com") { urlField = it; saveSync() }
                Spacer(Modifier.height(10.dp))
                SyncField(colors, "Token", tokenField, PasswordVisualTransformation(), placeholder = "Paste the token from your server") {
                    tokenField = it; saveSync()
                }
                Spacer(Modifier.height(10.dp))
                SyncField(colors, "Vault on server", vaultField, placeholder = "Journal") { vaultField = it; saveSync() }
                Text(
                    syncStatus,
                    fontFamily = Geist, fontSize = 13.sp, color = colors.muted,
                    modifier = Modifier.padding(top = 10.dp),
                )
                Spacer(Modifier.height(10.dp))
                Box(
                    Modifier.fillMaxWidth().height(44.dp)
                        .clip(RoundedCornerShape(Metrics.corner))
                        .border(1.dp, colors.line, RoundedCornerShape(Metrics.corner))
                        .then(if (syncing) Modifier else Modifier.tappable { saveSync(); onSyncNow() }),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        if (syncing) "Syncing…" else "Sync now",
                        fontFamily = Geist, fontSize = 14.sp,
                        color = if (syncing) colors.muted else colors.ink,
                    )
                }
                Text(
                    "One server for every device, with a token for each one. Use https unless your server is on this device.",
                    fontFamily = Geist, fontSize = 14.sp, lineHeight = 21.sp, color = colors.muted,
                    modifier = Modifier.padding(top = 10.dp),
                )
                Spacer(Modifier.height(18.dp))
                SectionLabel(colors, "Server update", Modifier.padding(bottom = 6.dp))
                Text(
                    serverStatus,
                    fontFamily = Geist, fontSize = 13.sp, color = colors.muted,
                )
                Spacer(Modifier.height(10.dp))
                val serverEnabled = !serverBusy && !serverTooOld &&
                    syncConfig.url.isNotBlank() && syncConfig.token.isNotBlank()
                Box(
                    Modifier.fillMaxWidth().height(44.dp)
                        .clip(RoundedCornerShape(Metrics.corner))
                        .border(1.dp, colors.line, RoundedCornerShape(Metrics.corner))
                        .then(if (serverEnabled) Modifier.tappable { saveSync(); onUpdateServer() } else Modifier),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        when {
                            !serverBusy -> "Update server"
                            serverStatus.startsWith("Updating") -> "Updating…"
                            else -> "Checking…"
                        },
                        fontFamily = Geist, fontSize = 14.sp,
                        color = if (serverEnabled) colors.ink else colors.muted,
                    )
                }
                Text(
                    "The server updates itself to the newest release and is back in a moment. Any device can ask it.",
                    fontFamily = Geist, fontSize = 14.sp, lineHeight = 21.sp, color = colors.muted,
                    modifier = Modifier.padding(top = 10.dp),
                )
            }

            SettingsSection(colors, "Journal") {
                Column(
                    Modifier.fillMaxWidth()
                        .clip(RoundedCornerShape(Metrics.corner))
                        .background(colors.surface)
                        .border(1.dp, colors.line, RoundedCornerShape(Metrics.corner))
                        .padding(horizontal = 14.dp, vertical = 12.dp),
                ) {
                    Text(
                        vault.root.absolutePath,
                        fontFamily = GeistMono, fontSize = 12.sp, lineHeight = 18.sp, color = colors.soft,
                    )
                }
                if (vault.isSealedVault()) {
                    Spacer(Modifier.height(10.dp))
                    Box(
                        Modifier.fillMaxWidth().height(44.dp)
                            .clip(RoundedCornerShape(Metrics.corner))
                            .border(1.dp, colors.line, RoundedCornerShape(Metrics.corner))
                            .tappable { onLockVault() },
                        contentAlignment = Alignment.Center,
                    ) {
                        Text("Lock", fontFamily = Geist, fontSize = 14.sp, color = colors.ink)
                    }
                }
                Text(
                    if (vault.isSealedVault()) {
                        "Pages are encrypted. File and folder names aren’t. A day runs until 4am, so a late night still counts."
                    } else {
                        "Pages are plain text, readable by the desktop app. A day runs until 4am, so a late night still counts."
                    },
                    fontFamily = Geist, fontSize = 14.sp, lineHeight = 21.sp, color = colors.muted,
                    modifier = Modifier.padding(top = 10.dp),
                )
            }

            SettingsSection(colors, "About") {
                Row(verticalAlignment = Alignment.Bottom) {
                    Text("Whorl", fontFamily = GeistPixel, fontSize = 22.sp, color = colors.ink)
                    if (version.isNotEmpty()) {
                        Text(
                            "  $version for Android",
                            fontFamily = Geist, fontSize = 13.sp, color = colors.muted,
                            modifier = Modifier.padding(bottom = 3.dp),
                        )
                    }
                }
                Text(
                    "A journal and notebook that shows which thought led to which. Tap a paragraph, then Thought, and what it led to hangs beneath it.",
                    fontFamily = Geist, fontSize = 14.sp, lineHeight = 21.sp, color = colors.muted,
                    modifier = Modifier.padding(top = 6.dp),
                )
                if (appUpdateStatus.isNotEmpty()) {
                    Text(
                        appUpdateStatus,
                        fontFamily = Geist, fontSize = 13.sp, color = colors.muted,
                        modifier = Modifier.padding(top = 12.dp),
                    )
                }
                Spacer(Modifier.height(10.dp))
                val release = availableRelease
                if (release == null) {
                    Box(
                        Modifier.fillMaxWidth().height(44.dp)
                            .clip(RoundedCornerShape(Metrics.corner))
                            .border(1.dp, colors.line, RoundedCornerShape(Metrics.corner))
                            .then(if (appUpdateBusy) Modifier else Modifier.tappable { checkAppUpdate() }),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            if (appUpdateBusy) "Checking…" else "Check for updates",
                            fontFamily = Geist, fontSize = 14.sp,
                            color = if (appUpdateBusy) colors.muted else colors.ink,
                        )
                    }
                } else {
                    Box(
                        Modifier.fillMaxWidth().height(44.dp)
                            .clip(RoundedCornerShape(Metrics.corner))
                            .background(colors.ink)
                            .then(if (appUpdateBusy) Modifier else Modifier.tappable { downloadAppUpdate() }),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            if (appUpdateBusy) "Downloading…" else "Download ${release.version}",
                            fontFamily = Geist, fontSize = 14.sp,
                            color = colors.page,
                        )
                    }
                }
            }
            Spacer(Modifier.height(24.dp))
        }
    }
}

/** One labelled settings field, boxed like the Journal path under it. */
@Composable
private fun SyncField(
    colors: WhorlColors,
    label: String,
    value: TextFieldValue,
    visualTransformation: VisualTransformation = VisualTransformation.None,
    placeholder: String = "",
    onValueChange: (TextFieldValue) -> Unit,
) {
    Column {
        SectionLabel(colors, label, Modifier.padding(bottom = 6.dp))
        BasicTextField(
            value = value,
            onValueChange = onValueChange,
            singleLine = true,
            visualTransformation = visualTransformation,
            cursorBrush = SolidColor(colors.ink),
            decorationBox = { inner ->
                Box {
                    if (value.text.isEmpty() && placeholder.isNotEmpty()) {
                        Text(
                            placeholder,
                            fontFamily = Geist, fontSize = 14.sp, color = colors.muted,
                            maxLines = 1,
                        )
                    }
                    inner()
                }
            },
            textStyle = androidx.compose.ui.text.TextStyle(
                fontFamily = GeistMono, fontSize = 13.sp, color = colors.ink,
            ),
            modifier = Modifier.fillMaxWidth()
                .clip(RoundedCornerShape(Metrics.corner))
                .background(colors.surface)
                .border(1.dp, colors.line, RoundedCornerShape(Metrics.corner))
                .padding(horizontal = 14.dp, vertical = 12.dp),
        )
    }
}

@Composable
private fun SettingsSection(colors: WhorlColors, title: String, content: @Composable () -> Unit) {
    Column(Modifier.padding(top = 20.dp, bottom = 8.dp)) {
        SectionLabel(colors, title, Modifier.padding(bottom = 10.dp))
        content()
    }
}

// ---------------------------------------------------------------------------
// The lock screen: a sealed vault, waiting for its passphrase. Nothing else
// from the vault is shown until it opens.

@Composable
fun LockScreen(
    colors: WhorlColors,
    vault: Vault,
    onUnlocked: () -> Unit,
) {
    var passphrase by remember { mutableStateOf(TextFieldValue("")) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val haptics = LocalHaptics.current
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }

    fun submit() {
        if (busy || passphrase.text.isEmpty()) return
        busy = true
        error = null
        val entered = passphrase.text
        passphrase = TextFieldValue("")
        scope.launch {
            // Deriving the key takes a moment: never on the main thread.
            val opened = withContext(Dispatchers.IO) { vault.unlock(entered) }
            busy = false
            haptics.outcome(opened)
            if (opened) onUnlocked() else error = "Wrong passphrase."
        }
    }

    Column(
        Modifier.fillMaxSize().background(colors.page).statusBarsPadding().imePadding()
            .padding(horizontal = Metrics.gutter),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        DotField(colors, Modifier.fillMaxWidth().height(80.dp))
        Spacer(Modifier.height(16.dp))
        Text("Whorl", fontFamily = GeistPixel, fontSize = 40.sp, color = colors.ink)
        Spacer(Modifier.height(10.dp))
        SectionLabel(colors, "Encrypted vault")
        Spacer(Modifier.height(10.dp))
        if (vault.lockDamaged) {
            Text(
                "This vault’s lock file can’t be read, so its pages stay encrypted.",
                fontFamily = Geist, fontSize = 14.sp, lineHeight = 21.sp, color = colors.muted,
            )
        } else {
            BasicTextField(
                value = passphrase,
                onValueChange = { passphrase = it },
                singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { submit() }),
                decorationBox = { inner ->
                    Box {
                        if (passphrase.text.isEmpty()) {
                            Text(
                                "Passphrase",
                                fontFamily = Geist, fontSize = 15.sp, color = colors.muted,
                                maxLines = 1,
                            )
                        }
                        inner()
                    }
                },
                textStyle = androidx.compose.ui.text.TextStyle(
                    fontFamily = GeistMono, fontSize = 15.sp, color = colors.ink,
                ),
                cursorBrush = SolidColor(colors.ink),
                modifier = Modifier.fillMaxWidth().widthIn(max = 440.dp)
                    .clip(RoundedCornerShape(Metrics.corner))
                    .background(colors.surface)
                    .border(1.dp, colors.line, RoundedCornerShape(Metrics.corner))
                    .focusRequester(focus)
                    .padding(horizontal = 14.dp, vertical = 12.dp),
            )
            Spacer(Modifier.height(10.dp))
            Box(
                Modifier.fillMaxWidth().widthIn(max = 440.dp).height(44.dp)
                    .clip(RoundedCornerShape(Metrics.corner))
                    .background(colors.ink)
                    .then(if (busy) Modifier else Modifier.tappable { submit() }),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    if (busy) "Opening…" else "Unlock",
                    fontFamily = Geist, fontSize = 14.sp,
                    color = if (busy) colors.page.copy(alpha = 0.6f) else colors.page,
                )
            }
            if (error != null) {
                Text(
                    error!!,
                    fontFamily = Geist, fontSize = 13.sp, color = colors.soft,
                    modifier = Modifier.padding(top = 10.dp),
                )
            }
            Text(
                "Encryption can be turned on or off in the desktop app.",
                fontFamily = Geist, fontSize = 12.sp, color = colors.muted,
                modifier = Modifier.padding(top = 16.dp),
            )
        }
    }
}

// ---------------------------------------------------------------------------
// Home: nothing open. The day and Whorl at the top, Today to start writing,
// then the notes last written in.

private val homeDateFmt: DateTimeFormatter = DateTimeFormatter.ofPattern("EEEE, MMMM d", Locale.getDefault())

@Composable
fun HomeScreen(
    colors: WhorlColors,
    state: EditorState,
    onMenu: () -> Unit,
    onSearch: () -> Unit,
    onToday: () -> Unit,
    onNewNote: () -> Unit,
    onOpenNote: (PageRef) -> Unit,
) {
    val recent by produceState<List<NoteInfo>>(emptyList(), state.sidebarTick) {
        value = withContext(Dispatchers.IO) { state.vault.notes().take(6) }
    }

    Column(Modifier.fillMaxSize().background(colors.page)) {
        Row(
            Modifier.fillMaxWidth().statusBarsPadding().height(Metrics.barHeight).padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TapIconButton(onClick = onMenu) {
                Icon(Icons.Outlined.Menu, contentDescription = "Notes and days", tint = colors.ink)
            }
            Spacer(Modifier.weight(1f))
            TapIconButton(onClick = onSearch) {
                Icon(Icons.Outlined.Search, contentDescription = "Search", tint = colors.ink)
            }
        }

        Column(
            Modifier.weight(1f).fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(start = Metrics.gutter, end = Metrics.gutter, bottom = 24.dp),
        ) {
            SectionLabel(colors, journalToday().format(homeDateFmt))
            Text("Whorl", fontFamily = GeistPixel, fontSize = 40.sp, color = colors.ink)

            Spacer(Modifier.height(24.dp))
            HomeButton(colors, "Today", primary = true, onClick = onToday)
            Spacer(Modifier.height(10.dp))
            HomeButton(colors, "New note", primary = false, onClick = onNewNote)

            if (recent.isNotEmpty()) {
                Spacer(Modifier.height(28.dp))
                SectionLabel(colors, "Recent", Modifier.padding(bottom = 4.dp))
                for (note in recent) {
                    Text(
                        note.title, fontFamily = Geist, fontSize = 15.sp, color = colors.ink,
                        maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                        modifier = Modifier.fillMaxWidth().height(Metrics.rowHeight)
                            .clip(RoundedCornerShape(Metrics.smallCorner))
                            .tappable { onOpenNote(PageRef.Note(note.path)) }
                            .wrapContentHeight(Alignment.CenterVertically),
                    )
                }
            }
        }
    }
}

/** A wide button on home: Today filled in ink, the rest outlined. */
@Composable
private fun HomeButton(colors: WhorlColors, label: String, primary: Boolean, onClick: () -> Unit) {
    val shape = RoundedCornerShape(Metrics.corner)
    Box(
        Modifier.fillMaxWidth().height(52.dp).clip(shape)
            .then(if (primary) Modifier.background(colors.ink) else Modifier.border(1.dp, colors.line, shape))
            .tappable(onClick = onClick)
            .padding(horizontal = 16.dp),
        contentAlignment = Alignment.CenterStart,
    ) {
        Text(label, fontFamily = Geist, fontSize = 16.sp, color = if (primary) colors.page else colors.ink)
    }
}


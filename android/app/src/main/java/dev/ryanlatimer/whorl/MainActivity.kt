package dev.ryanlatimer.whorl

import android.content.Context
import android.os.Bundle
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import java.io.File
import java.time.LocalDate
import android.graphics.Color as AndroidColor

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent { WhorlApp(this) }
    }
}

enum class Route { Page, Search, Stats, Settings }
enum class ThemeMode { System, Light, Dark }

@Composable
fun WhorlApp(activity: ComponentActivity) {
    val context = LocalContext.current
    val view = LocalView.current
    val haptics = remember(view) { Haptics(view) }
    val prefs = remember { context.getSharedPreferences("whorl", Context.MODE_PRIVATE) }
    var themeMode by remember {
        mutableStateOf(
            runCatching { ThemeMode.valueOf(prefs.getString("theme_mode", "System") ?: "System") }
                .getOrDefault(ThemeMode.System),
        )
    }
    var zoom by remember { mutableFloatStateOf(prefs.getFloat("zoom", 1f)) }
    val systemDark = isSystemInDarkTheme()
    val dark = when (themeMode) {
        ThemeMode.System -> systemDark
        ThemeMode.Light -> false
        ThemeMode.Dark -> true
    }
    val colors = remember(dark) { whorlColors(dark) }

    // The status and navigation bar icons follow Whorl's theme, not the system's,
    // so a light page under a dark system still has dark icons on it.
    LaunchedEffect(dark) {
        val style = if (dark) SystemBarStyle.dark(AndroidColor.TRANSPARENT)
        else SystemBarStyle.light(AndroidColor.TRANSPARENT, AndroidColor.TRANSPARENT)
        activity.enableEdgeToEdge(statusBarStyle = style, navigationBarStyle = style)
    }

    val vault = remember {
        val base = context.getExternalFilesDir(null) ?: context.filesDir
        Vault(File(base, "Journal"))
    }
    val state = remember {
        EditorState(vault).also {
            it.open(PageRef.Day(journalToday()))
            it.closedFolders.addAll(prefs.getStringSet("closed_folders", null).orEmpty())
        }
    }
    // The drawer's folders stay folded as they were left, the next time the app opens too.
    LaunchedEffect(state) {
        snapshotFlow { state.closedFolders.toSet() }.drop(1).collect {
            prefs.edit().putStringSet("closed_folders", it).apply()
        }
    }
    var route by remember { mutableStateOf(Route.Page) }
    /** Nothing open: home stands in place of the page, which is still loaded underneath. */
    var atHome by remember { mutableStateOf(true) }
    val drawerState = rememberDrawerState(DrawerValue.Closed)
    val scope = rememberCoroutineScope()
    // A swipe on the drawer, felt where it would open or shut if let go. A tap that moves it
    // has been felt already.
    LaunchedEffect(drawerState, haptics) {
        snapshotFlow { drawerState.targetValue }.drop(1).collect { haptics.playIfQuiet(Haptic.Threshold) }
    }
    val sync = remember { SyncController(context, vault) }
    var syncJob by remember { mutableStateOf<Job?>(null) }
    var foreground by remember { mutableStateOf(true) }
    /** When the app last went into the background: a sealed vault locks again after ten minutes there. */
    var stoppedAt by remember { mutableLongStateOf(0L) }

    /**
     * Sync in the background, never overlapping. The page is written first,
     * and while it is being written in, sync keeps its text (see Sync.kt).
     * Afterwards a changed page on screen is read again, unless writing in
     * it has started since.
     */
    fun triggerSync(force: Boolean = false) {
        // Settings saves the server as it is typed, half a vault name at a
        // time: no automatic sync may use that. Sync now, and the lock
        // screen (sealed bytes move without the key), still may.
        if (!force && route == Route.Settings && !vault.locked) return
        if (syncJob?.isActive == true) return
        syncJob = scope.launch {
            val edited = state.focusedId != null || state.isDirty
            state.flush()
            val editedPath = if (edited) vaultPathOf(state.page) else null
            val wasLocked = vault.isLocked()
            val changed = sync.syncNow(editedPath)
            // Only a sync that was asked for is felt, not the ones that run by themselves.
            if (force) haptics.outcome(sync.synced)
            // A sync may have brought the lock file (or taken it away): say so, and take
            // what is on screen out of memory if the vault has just locked.
            vault.refreshSeal()
            if (!wasLocked && vault.locked) state.clearForLock()
            if (changed.isNotEmpty()) {
                state.sidebarTick++
                val stillEdited = state.focusedId != null || state.isDirty
                if (!stillEdited && vaultPathOf(state.page) in changed) state.reloadFromDisk()
            }
        }
    }

    // Kept here, so a trip to Settings and back leaves the page where it was.
    val pageScroll = rememberScrollState()
    LaunchedEffect(state.opened) { pageScroll.scrollTo(0) }

    // Sync on launch, a few seconds after the writing settles, on return,
    // and every thirty seconds while the app is in front.
    LaunchedEffect(Unit) { triggerSync() }
    LaunchedEffect(state.saveSignal) {
        if (state.saveSignal > 0) {
            delay(3_000)
            triggerSync()
        }
    }
    LaunchedEffect(Unit) {
        while (true) {
            delay(30_000)
            if (foreground) triggerSync()
        }
    }

    // Never lose the last few words: write as soon as the app leaves the screen.
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) {
        state.flush()
        stoppedAt = System.currentTimeMillis()
        foreground = false
    }
    // The files may have changed while away (a sync, the desktop): read again. A sealed
    // vault left in the background for ten minutes locks again before anything is read.
    LifecycleEventEffect(Lifecycle.Event.ON_START) {
        vault.refreshSeal()
        if (!vault.locked && stoppedAt > 0 && vault.isSealedVault() &&
            System.currentTimeMillis() - stoppedAt >= 10 * 60 * 1000L
        ) {
            state.lockVault()
        }
        stoppedAt = 0
        state.sidebarTick++
        foreground = true
        triggerSync()
    }

    fun persistTheme(mode: ThemeMode) {
        themeMode = mode
        prefs.edit().putString("theme_mode", mode.name).apply()
    }
    fun persistZoom(value: Float) {
        zoom = value
        prefs.edit().putFloat("zoom", value).apply()
    }
    fun go(to: Route) {
        route = to
        scope.launch { drawerState.close() }
    }
    fun openPage(ref: PageRef) {
        state.open(ref)
        atHome = false
        go(Route.Page)
    }
    /** A new note in [folder] (inside Notes, "" for the top), opened to name it. */
    fun newNote(folder: String = "") {
        val file = vault.newNoteFile(folder)
        state.open(PageRef.Note(vault.notePath(file)), focusTitleField = true)
        atHome = false
        go(Route.Page)
    }
    /**
     * A change from the drawer (a note or folder in Notes, or a day): the open page is written
     * first (its title may move it), a problem is said in a toast, the drawer reads again, and a
     * sync follows soon, as after an edit.
     */
    fun changeNotes(change: (current: (String) -> String) -> Unit) {
        val before = (state.page as? PageRef.Note)?.path
        state.flush()
        val after = (state.page as? PageRef.Note)?.path
        try {
            // A note's path from the drawer, as it is now that the open one is written.
            change { path -> if (path == before && after != null) after else path }
        } catch (e: VaultProblem) {
            haptics.play(Haptic.Wrong)
            Toast.makeText(context, e.message, Toast.LENGTH_SHORT).show()
        }
        state.sidebarTick++
        state.saveSignal++
    }
    /** The open note just went to Deleted: home, with nothing of it left to write back. */
    fun leaveIfGone(gone: String) {
        val open = state.page as? PageRef.Note ?: return
        if (open.path == gone || open.path.startsWith("$gone/")) {
            state.open(PageRef.Day(journalToday()))
            atHome = true
        }
    }
    /** The open day just went to Deleted: home, with nothing of it left to write back. */
    fun leaveIfGoneDay(gone: LocalDate) {
        val open = state.page as? PageRef.Day ?: return
        if (open.date == gone) {
            state.open(PageRef.Day(journalToday()))
            atHome = true
        }
    }
    fun newFolder(parent: String, name: String) = changeNotes {
        val made = vault.createFolder(parent, name)
        state.closedFolders.remove(parent)
        state.closedFolders.remove(made)
    }
    fun renameFolder(path: String, name: String) = changeNotes {
        val to = vault.renameFolder(path, name)
        if (to != path) state.moved(path, to)
    }
    fun deleteFolder(path: String) = changeNotes {
        vault.deleteFolder(path)
        state.closedFolders.removeAll { it == path || it.startsWith("$path/") }
        leaveIfGone(path)
    }
    fun moveNote(path: String, folder: String) = changeNotes { current ->
        val from = current(path)
        state.moved(from, vault.moveNote(from, folder))
        state.closedFolders.remove(folder)
    }
    fun deleteNote(path: String) = changeNotes { current ->
        vault.deleteNote(current(path))
        leaveIfGone(current(path))
    }
    fun deleteDay(date: LocalDate) = changeNotes {
        vault.deleteDay(date)
        leaveIfGoneDay(date)
    }
    /** A note from the drawer, to rename: opened with its title focused and selected. */
    fun renameNote(ref: PageRef) {
        state.open(ref, focusTitleField = true)
        atHome = false
        go(Route.Page)
    }
    fun goHome() {
        state.flush()
        atHome = true
        go(Route.Page)
    }
    /** Lock now, from the drawer or Settings: the page is written (sealed) first. */
    fun lockVault() {
        state.lockVault()
        atHome = true
        go(Route.Page)
    }
    /** The passphrase opened the vault: read the page that was open again, decrypted. */
    fun unlocked() {
        state.open(state.page)
    }

    CompositionLocalProvider(LocalHaptics provides haptics) {
    WhorlTheme(colors) {
        BackHandler(enabled = route != Route.Page) { route = Route.Page }

        if (vault.locked) {
            // A sealed vault, locked: the passphrase screen, and nothing else from the vault.
            // Sync still runs (its triggers are above), moving the sealed bytes as they are.
            LockScreen(colors = colors, vault = vault, onUnlocked = ::unlocked)
        } else {
        ModalNavigationDrawer(
            drawerState = drawerState,
            gesturesEnabled = route == Route.Page,
            scrimColor = androidx.compose.ui.graphics.Color.Black.copy(alpha = if (dark) 0.6f else 0.32f),
            drawerContent = {
                DrawerSheet(
                    colors = colors,
                    state = state,
                    atHome = atHome,
                    onHome = ::goHome,
                    onSearch = { go(Route.Search) },
                    onOpenPage = ::openPage,
                    onRenameNote = ::renameNote,
                    onNewNote = ::newNote,
                    onNewFolder = ::newFolder,
                    onRenameFolder = ::renameFolder,
                    onDeleteFolder = ::deleteFolder,
                    onMoveNote = ::moveNote,
                    onDeleteNote = ::deleteNote,
                    onDeleteDay = ::deleteDay,
                    onStats = { go(Route.Stats) },
                    onSettings = { go(Route.Settings) },
                    onLockVault = ::lockVault,
                )
            },
        ) {
            AnimatedContent(
                targetState = route,
                transitionSpec = { fadeIn(tween(180)) togetherWith fadeOut(tween(120)) },
                label = "route",
                modifier = Modifier.fillMaxSize().background(colors.page),
            ) { shown ->
                Box(Modifier.fillMaxSize().background(colors.page)) {
                    when (shown) {
                        Route.Page -> if (atHome) {
                            HomeScreen(
                                colors = colors,
                                state = state,
                                onMenu = { scope.launch { drawerState.open() } },
                                onSearch = { route = Route.Search },
                                onToday = { openPage(PageRef.Day(journalToday())) },
                                onNewNote = { newNote() },
                                onOpenNote = ::openPage,
                            )
                        } else {
                            PageScreen(
                                colors = colors,
                                zoom = zoom,
                                state = state,
                                scroll = pageScroll,
                                onMenu = { scope.launch { drawerState.open() } },
                                onSearch = { route = Route.Search },
                                onOpenPage = { ref ->
                                    state.open(ref)
                                },
                            )
                        }
                        Route.Search -> SearchScreen(
                            colors = colors,
                            vault = vault,
                            onClose = { route = Route.Page },
                            onOpenPage = ::openPage,
                            onNewNote = { newNote() },
                            onStats = { route = Route.Stats },
                            onSettings = { route = Route.Settings },
                        )
                        Route.Stats -> StatsScreen(
                            colors = colors,
                            vault = vault,
                            state = state,
                            onBack = { route = Route.Page },
                            onOpenDay = { date -> openPage(PageRef.Day(date)) },
                        )
                        Route.Settings -> SettingsScreen(
                            colors = colors,
                            vault = vault,
                            themeMode = themeMode,
                            zoom = zoom,
                            onThemeMode = ::persistTheme,
                            onZoom = ::persistZoom,
                            onBack = { route = Route.Page },
                            syncConfig = sync.config(),
                            syncStatus = sync.status,
                            syncing = sync.syncing,
                            onSyncConfig = { url, token, vaultName ->
                                sync.saveConfig(SyncConfig(url, token, vaultName))
                            },
                            onSyncNow = { triggerSync(force = true) },
                            onLockVault = ::lockVault,
                            serverStatus = sync.serverStatus,
                            serverBusy = sync.serverBusy,
                            serverTooOld = sync.serverTooOld,
                            onCheckServer = { scope.launch { sync.checkServer() } },
                            onUpdateServer = { scope.launch { haptics.outcome(sync.updateServer()) } },
                        )
                    }
                }
            }
        }

        // Registered last, so back closes the drawer before anything else.
        BackHandler(enabled = drawerState.isOpen) { scope.launch { drawerState.close() } }
        }
    }
    }
}

package dev.ryanlatimer.whorl

import android.content.Context
import android.os.Bundle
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.io.File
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
    val state = remember { EditorState(vault).also { it.open(PageRef.Day(journalToday())) } }
    var route by remember { mutableStateOf(Route.Page) }
    /** Nothing open: home stands in place of the page, which is still loaded underneath. */
    var atHome by remember { mutableStateOf(true) }
    val drawerState = rememberDrawerState(DrawerValue.Closed)
    val scope = rememberCoroutineScope()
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
    fun newNote() {
        val file = vault.newNoteFile()
        state.open(PageRef.Note(file.name), focusTitleField = true)
        atHome = false
        go(Route.Page)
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
                                onNewNote = ::newNote,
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
                            onNewNote = ::newNote,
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

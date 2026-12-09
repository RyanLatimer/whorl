package dev.ryanlatimer.whorl

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.outlined.BarChart
import androidx.compose.material.icons.outlined.CalendarToday
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.EditNote
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.outlined.Today
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private class Hit(val page: PageText, val snippet: AnnotatedString)

/** Search: the palette, as a screen. */
@Composable
fun SearchScreen(
    colors: WhorlColors,
    vault: Vault,
    onClose: () -> Unit,
    onOpenPage: (PageRef) -> Unit,
    onNewNote: () -> Unit,
    onStats: () -> Unit,
    onSettings: () -> Unit,
) {
    var query by remember { mutableStateOf(TextFieldValue("")) }
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }

    // The vault is read once, when search opens; each keystroke only filters.
    val index by produceState<List<PageText>?>(null) {
        value = withContext(Dispatchers.IO) { vault.index() }
    }
    val hits = remember(query.text, index, colors) {
        val words = fold(query.text.trim()).split(Regex("\\s+")).filter { it.isNotBlank() }
        val pages = index
        if (words.isEmpty() || pages == null) emptyList()
        else pages.filter { page -> words.all { page.folded.contains(it) } }
            .take(60)
            .map { Hit(it, snippetFor(it, words, colors)) }
    }
    val list = rememberLazyListState()
    val scrolled by remember { derivedStateOf { list.firstVisibleItemIndex > 0 || list.firstVisibleItemScrollOffset > 0 } }

    Column(Modifier.fillMaxSize().background(colors.page).statusBarsPadding().imePadding()) {
        Row(
            Modifier.fillMaxWidth().height(64.dp).padding(start = 4.dp, end = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(onClick = onClose) {
                Icon(Icons.AutoMirrored.Outlined.ArrowBack, contentDescription = "Back", tint = colors.ink)
            }
            Spacer(Modifier.width(4.dp))
            Row(
                Modifier.weight(1f).height(44.dp)
                    .clip(RoundedCornerShape(Metrics.corner))
                    .background(colors.surface)
                    .border(1.dp, colors.line, RoundedCornerShape(Metrics.corner))
                    .padding(start = 12.dp, end = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Outlined.Search, contentDescription = null, tint = colors.muted, modifier = Modifier.size(18.dp))
                Box(Modifier.weight(1f).padding(start = 10.dp), contentAlignment = Alignment.CenterStart) {
                    if (query.text.isEmpty()) {
                        Text(
                            "Search days and notes",
                            fontFamily = Geist, fontSize = 15.sp, color = colors.muted, maxLines = 1,
                        )
                    }
                    BasicTextField(
                        value = query,
                        onValueChange = { query = it },
                        textStyle = TextStyle(fontFamily = Geist, fontSize = 15.sp, color = colors.ink),
                        cursorBrush = SolidColor(colors.ink),
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                        keyboardActions = KeyboardActions(onSearch = { keyboard?.hide() }),
                        modifier = Modifier.fillMaxWidth().focusRequester(focus),
                    )
                }
                if (query.text.isNotEmpty()) {
                    IconButton(onClick = { query = TextFieldValue("") }, modifier = Modifier.size(36.dp)) {
                        Icon(Icons.Rounded.Close, contentDescription = "Clear", tint = colors.muted, modifier = Modifier.size(18.dp))
                    }
                } else {
                    Spacer(Modifier.width(8.dp))
                }
            }
        }
        Hairline(colors, alpha = if (scrolled) 1f else 0f)

        LazyColumn(
            state = list,
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(start = 8.dp, end = 8.dp, top = 8.dp, bottom = 24.dp),
        ) {
            when {
                query.text.isBlank() -> {
                    item {
                        SectionLabel(colors, "Go to", Modifier.padding(start = 12.dp, top = 8.dp, bottom = 8.dp))
                    }
                    item { IconRow(colors, "Today", Icons.Outlined.Today, { onOpenPage(PageRef.Day(journalToday())) }) }
                    item { IconRow(colors, "New note", Icons.Outlined.EditNote, onNewNote) }
                    item { IconRow(colors, "Statistics", Icons.Outlined.BarChart, onStats) }
                    item { IconRow(colors, "Settings", Icons.Outlined.Settings, onSettings) }
                }
                index == null -> item {
                    Text(
                        "Searching…",
                        fontFamily = Geist, fontSize = 14.sp, color = colors.muted,
                        modifier = Modifier.padding(12.dp),
                    )
                }
                hits.isEmpty() -> item {
                    Column(Modifier.fillMaxWidth().padding(top = 48.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                        Text("Nothing found", fontFamily = Geist, fontSize = 15.sp, color = colors.soft)
                        Spacer(Modifier.height(4.dp))
                        Text(
                            "No day or note mentions “${query.text.trim()}”.",
                            fontFamily = Geist, fontSize = 13.sp, color = colors.muted,
                        )
                    }
                }
                else -> {
                    item {
                        SectionLabel(
                            colors,
                            "${hits.size}${if (hits.size == 60) "+" else ""} ${if (hits.size == 1) "result" else "results"}",
                            Modifier.padding(start = 12.dp, top = 8.dp, bottom = 4.dp),
                        )
                    }
                    items(hits, key = { it.page.ref.toString() }) { hit -> ResultRow(colors, hit, onOpenPage) }
                }
            }
        }
    }
}

@Composable
private fun ResultRow(colors: WhorlColors, hit: Hit, onOpenPage: (PageRef) -> Unit) {
    val ref = hit.page.ref
    Row(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(Metrics.smallCorner))
            .clickable { onOpenPage(ref) }
            .padding(horizontal = 12.dp, vertical = 12.dp),
    ) {
        Icon(
            if (ref is PageRef.Day) Icons.Outlined.CalendarToday else Icons.Outlined.Description,
            contentDescription = null, tint = colors.muted,
            modifier = Modifier.padding(top = 1.dp).size(18.dp),
        )
        Spacer(Modifier.width(14.dp))
        Column(Modifier.weight(1f)) {
            val (label, sub) = when (ref) {
                is PageRef.Day -> dayListLabel(ref.date)
                is PageRef.Note -> hit.page.title to "Note"
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    label,
                    fontFamily = Geist, fontSize = 15.sp, fontWeight = FontWeight.Medium, color = colors.ink,
                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (sub != null) {
                    Text("  ·  $sub", fontFamily = Geist, fontSize = 13.sp, color = colors.muted, maxLines = 1)
                }
            }
            if (hit.snippet.isNotEmpty()) {
                Text(
                    hit.snippet,
                    fontFamily = Geist, fontSize = 14.sp, lineHeight = 20.sp, color = colors.muted,
                    maxLines = 2, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(top = 3.dp),
                )
            }
        }
    }
}

/** The line the words were found on, trimmed to show them, with the words picked out. */
private fun snippetFor(page: PageText, words: List<String>, colors: WhorlColors): AnnotatedString {
    val line = page.text.lineSequence()
        .map { plainLine(it) }
        .firstOrNull { line -> words.any { fold(line).contains(it) } }
        ?: return AnnotatedString("")
    // Folding keeps lengths for everything but combining marks, which plain text rarely has.
    val folded = fold(line).takeIf { it.length == line.length } ?: line.lowercase()
    val first = words.mapNotNull { w -> folded.indexOf(w).takeIf { it >= 0 } }.minOrNull() ?: 0
    val start = if (first > 48) (line.lastIndexOf(' ', first - 24).takeIf { it >= 0 } ?: (first - 24)) + 1 else 0
    val shown = (if (start > 0) "…" else "") + line.substring(start)
    val shownFolded = (if (start > 0) "…" else "") + folded.substring(start)
    return buildAnnotatedString {
        append(shown)
        for (w in words) {
            var at = shownFolded.indexOf(w)
            while (at >= 0) {
                addStyle(SpanStyle(color = colors.ink, fontWeight = FontWeight.Medium), at, at + w.length)
                at = shownFolded.indexOf(w, at + w.length)
            }
        }
    }
}

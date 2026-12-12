package dev.ryanlatimer.whorl

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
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
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.Notes
import androidx.compose.material.icons.outlined.SubdirectoryArrowRight
import androidx.compose.material.icons.outlined.CheckBox
import androidx.compose.material.icons.outlined.CheckBoxOutlineBlank
import androidx.compose.material.icons.outlined.ChevronLeft
import androidx.compose.material.icons.outlined.ChevronRight
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Menu
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material3.Icon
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
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.util.Locale

// ---------------------------------------------------------------------------
// Names for days.

private val weekdayFmt: DateTimeFormatter = DateTimeFormatter.ofPattern("EEEE", Locale.getDefault())
private val dateLineFmt: DateTimeFormatter = DateTimeFormatter.ofPattern("EEEE, MMMM d", Locale.getDefault())
private val dateLineYearFmt: DateTimeFormatter = DateTimeFormatter.ofPattern("EEEE, MMMM d, yyyy", Locale.getDefault())
private val shortDateFmt: DateTimeFormatter = DateTimeFormatter.ofPattern("EEE, MMM d", Locale.getDefault())

/** The day's name: Today, Yesterday, this week's weekday, or a date further back. */
fun dayDisplayName(date: LocalDate): String {
    val today = journalToday()
    return when {
        date == today -> "Today"
        date == today.minusDays(1) -> "Yesterday"
        date.isBefore(today) && date.isAfter(today.minusDays(7)) -> date.format(weekdayFmt)
        else -> date.format(DateTimeFormatter.ofPattern("MMMM d", Locale.getDefault()))
    }
}

/**
 * The line under the day's name: whatever the name leaves out. The full date
 * under Today or a weekday; just the weekday (and year) under a date.
 */
fun dayDateLine(date: LocalDate): String {
    val thisYear = date.year == journalToday().year
    val named = dayDisplayName(date)
    val nameIsDate = named.any { it.isDigit() }
    return when {
        nameIsDate && thisYear -> date.format(weekdayFmt)
        nameIsDate -> date.format(weekdayFmt) + ", " + date.year
        thisYear -> date.format(dateLineFmt)
        else -> date.format(dateLineYearFmt)
    }
}

fun shortDate(date: LocalDate): String = date.format(shortDateFmt)

/** A day in a list: its name, and the date beside it only when the name doesn't already say it. */
fun dayListLabel(date: LocalDate): Pair<String, String?> {
    val today = journalToday()
    return when (date) {
        today, today.minusDays(1) -> dayDisplayName(date) to shortDate(date)
        else -> shortDate(date) to (if (date.year != today.year) date.year.toString() else null)
    }
}

fun pageBarName(page: PageRef, noteTitle: String): String = when (page) {
    is PageRef.Day -> dayDisplayName(page.date)
    is PageRef.Note -> noteTitle.ifBlank { "Untitled" }
}

private val HeaderHeight = 150.dp
private val BlockPadH = 14.dp
private val BlockPadV = 10.dp
/** How far a thought sits in from what it came from, and where the rail runs. */
private val Indent = 24.dp
private val RailX = 12.dp
private val Gap = 8.dp
private val BlockShape = RoundedCornerShape(Metrics.corner)

// ---------------------------------------------------------------------------
// The page: dots, the day's name, and the writing.

@Composable
fun PageScreen(
    colors: WhorlColors,
    zoom: Float,
    state: EditorState,
    scroll: ScrollState,
    onMenu: () -> Unit,
    onSearch: () -> Unit,
    onOpenPage: (PageRef) -> Unit,
) {
    val chain = remember(state.focusedId, state.structural) { state.chainIds() }
    val words = remember(state.saveSignal, state.structural) { state.wordCount() }
    val page = state.page
    val today = journalToday()
    val focusManager = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    val headerPx = with(LocalDensity.current) { HeaderHeight.toPx() }
    val titleShown by remember { derivedStateOf { scroll.value > headerPx * 0.72f } }
    val scrolled by remember { derivedStateOf { scroll.value > 0 } }

    LaunchedEffect(state.saveSignal) {
        if (state.saveSignal > 0) {
            delay(600)
            state.flush()
        }
    }
    LaunchedEffect(state.undoTick) {
        if (state.deleted != null) {
            delay(5000)
            state.deleted = null
        }
    }
    LaunchedEffect(state.focusTitle) {
        if (state.focusTitle) {
            delay(120)
            runCatching { state.titleFocus.requestFocus() }
            state.focusTitle = false
        }
    }

    fun stopEditing() {
        focusManager.clearFocus()
        keyboard?.hide()
        state.focusedId = null
    }
    BackHandler(enabled = state.focusedId != null) { stopEditing() }

    Column(Modifier.fillMaxSize().background(colors.page).imePadding()) {
        PageBar(colors, state, page, today, titleShown, scrolled, onMenu, onSearch, onOpenPage)

        Box(Modifier.weight(1f).fillMaxWidth()) {
            Column(
                Modifier.fillMaxSize().verticalScroll(scroll)
                    .padding(horizontal = Metrics.gutter),
            ) {
                PageHeader(colors, zoom, state, page, onOpenPage)
                Spacer(Modifier.height(16.dp))

                val structuralTick = state.structural
                state.paragraphs.forEachIndexed { index, paragraph ->
                    if (index > 0) {
                        val after = state.paragraphs[index - 1].children.isNotEmpty()
                        Spacer(Modifier.height(if (after) 22.dp else 12.dp))
                    }
                    BlockView(
                        block = paragraph,
                        colors = colors,
                        zoom = zoom,
                        state = state,
                        chain = chain,
                        tick = structuralTick,
                        onOpenPage = onOpenPage,
                        placeholder = if (state.paragraphs.size == 1) emptyPrompt(page) else "Write…",
                    )
                }

                Row(
                    Modifier.padding(top = 10.dp)
                        .clip(RoundedCornerShape(Metrics.smallCorner))
                        .tappable { state.addParagraphAtEnd() }
                        .padding(start = BlockPadH - 2.dp, end = 14.dp, top = 10.dp, bottom = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Rounded.Add, contentDescription = null, tint = colors.muted, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(8.dp))
                    Text("Paragraph", fontFamily = Geist, fontSize = 14.sp, color = colors.muted)
                }

                Backlinks(colors, state, onOpenPage)
                Spacer(Modifier.height(40.dp))
            }

            // Undo, briefly, floating over the page.
            Appear(
                visible = state.deleted != null,
                modifier = Modifier.align(Alignment.BottomCenter).padding(12.dp),
                enter = fadeIn(tween(150)) + slideInVertically { it / 2 },
                exit = fadeOut(tween(150)) + slideOutVertically { it / 2 },
            ) {
                Row(
                    Modifier.fillMaxWidth()
                        .clip(RoundedCornerShape(Metrics.corner))
                        .background(colors.ink)
                        .padding(start = 16.dp, end = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        if (state.deleted?.parent == null) "Paragraph deleted" else "Thought deleted",
                        fontFamily = Geist, fontSize = 14.sp, color = colors.page,
                        modifier = Modifier.weight(1f),
                    )
                    Text(
                        "Undo",
                        fontFamily = Geist, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                        color = colors.page,
                        modifier = Modifier.clip(RoundedCornerShape(Metrics.smallCorner))
                            .tappable(haptic = Haptic.Done) { state.undoDelete() }
                            .padding(horizontal = 14.dp, vertical = 14.dp),
                    )
                }
            }
        }

        val focused = state.find(state.focusedId)
        if (focused != null) {
            EditBar(colors, state, focused, onDone = ::stopEditing)
        } else {
            FootBar(colors, page, today, words, onOpenPage)
        }
    }
}

/** AnimatedVisibility, free of whichever Row or Column it happens to sit in. */
@Composable
private fun Appear(
    visible: Boolean,
    modifier: Modifier = Modifier,
    enter: androidx.compose.animation.EnterTransition,
    exit: androidx.compose.animation.ExitTransition,
    content: @Composable () -> Unit,
) {
    AnimatedVisibility(visible = visible, modifier = modifier, enter = enter, exit = exit) { content() }
}

private fun emptyPrompt(page: PageRef): String = when (page) {
    is PageRef.Day -> if (page.date == journalToday()) "What's on your mind?" else "Nothing written this day"
    is PageRef.Note -> "Start writing…"
}

@Composable
private fun PageBar(
    colors: WhorlColors,
    state: EditorState,
    page: PageRef,
    today: LocalDate,
    titleShown: Boolean,
    scrolled: Boolean,
    onMenu: () -> Unit,
    onSearch: () -> Unit,
    onOpenPage: (PageRef) -> Unit,
) {
    val lineAlpha by animateFloatAsState(if (scrolled) 1f else 0f, label = "bar line")
    Column(Modifier.fillMaxWidth().background(colors.page).statusBarsPadding()) {
        Row(
            Modifier.fillMaxWidth().height(Metrics.barHeight).padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TapIconButton(onClick = onMenu) {
                Icon(Icons.Outlined.Menu, contentDescription = "Notes and days", tint = colors.ink)
            }
            Box(Modifier.weight(1f).padding(start = 4.dp)) {
                // The page's name, once its own heading has scrolled away.
                Appear(
                    visible = titleShown,
                    enter = fadeIn(tween(160)) + slideInVertically { it / 3 },
                    exit = fadeOut(tween(120)) + slideOutVertically { it / 3 },
                ) {
                    Text(
                        pageBarName(page, state.title),
                        fontFamily = GeistPixel,
                        fontSize = 18.sp,
                        color = colors.ink,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (page !is PageRef.Day || page.date != today) {
                Text(
                    "Today",
                    fontFamily = Geist, fontSize = 13.sp, fontWeight = FontWeight.Medium,
                    color = colors.ink,
                    modifier = Modifier
                        .clip(RoundedCornerShape(50))
                        .border(1.dp, colors.line, RoundedCornerShape(50))
                        .tappable { onOpenPage(PageRef.Day(today)) }
                        .padding(horizontal = 14.dp, vertical = 7.dp),
                )
                Spacer(Modifier.width(4.dp))
            }
            TapIconButton(onClick = onSearch) {
                Icon(Icons.Outlined.Search, contentDescription = "Search", tint = colors.ink)
            }
        }
        Hairline(colors, alpha = lineAlpha)
    }
}

@Composable
private fun PageHeader(
    colors: WhorlColors,
    zoom: Float,
    state: EditorState,
    page: PageRef,
    onOpenPage: (PageRef) -> Unit,
) {
    Box(Modifier.fillMaxWidth().height(HeaderHeight)) {
        DotField(colors, Modifier.fillMaxSize())
        Column(Modifier.align(Alignment.BottomStart).fillMaxWidth()) {
            when (page) {
                is PageRef.Day -> {
                    Text(
                        dayDisplayName(page.date),
                        fontFamily = GeistPixel,
                        fontSize = 44.sp * zoom,
                        lineHeight = 50.sp * zoom,
                        color = colors.ink,
                        maxLines = 1,
                    )
                    Spacer(Modifier.height(2.dp))
                    SectionLabel(colors, dayDateLine(page.date))
                }
                is PageRef.Note -> {
                    BasicTextField(
                        value = state.titleField,
                        onValueChange = { changed ->
                            // A title is one line: a newline from a paste becomes a space.
                            val clean = changed.copy(text = changed.text.replace('\n', ' '))
                            state.titleField = clean
                            state.title = clean.text
                            state.edited()
                        },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(
                            capitalization = KeyboardCapitalization.Sentences,
                            imeAction = ImeAction.Next,
                        ),
                        keyboardActions = KeyboardActions(onNext = {
                            state.paragraphs.firstOrNull()?.let { state.focusAt(it, it.text.length) }
                        }),
                        textStyle = TextStyle(
                            fontFamily = GeistPixel,
                            fontSize = 34.sp * zoom,
                            lineHeight = 42.sp * zoom,
                            color = colors.ink,
                        ),
                        cursorBrush = SolidColor(colors.ink),
                        modifier = Modifier.fillMaxWidth()
                            .focusRequester(state.titleFocus)
                            .onFocusChanged { if (it.isFocused) state.focusedId = null },
                        decorationBox = { inner ->
                            Box(contentAlignment = Alignment.CenterStart) {
                                if (state.titleField.text.isEmpty()) {
                                    Text(
                                        "Untitled",
                                        fontFamily = GeistPixel,
                                        fontSize = 34.sp * zoom,
                                        lineHeight = 42.sp * zoom,
                                        color = colors.wire,
                                    )
                                }
                                inner()
                            }
                        },
                    )
                    Spacer(Modifier.height(2.dp))
                    val cameFrom = remember(state.structural, state.saveSignal) {
                        state.vault.cameFrom(state.paragraphs)
                    }
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        SectionLabel(colors, "Note")
                        if (cameFrom != null && cameFrom != state.title) {
                            val cameFromDay = runCatching { LocalDate.parse(cameFrom) }.getOrNull()
                            Text(
                                "  ·  came from ",
                                fontFamily = Geist, fontSize = 12.sp, color = colors.muted,
                            )
                            Text(
                                cameFromDay?.let { dayListLabel(it).first } ?: cameFrom,
                                fontFamily = Geist, fontSize = 12.sp, color = colors.soft,
                                textDecoration = TextDecoration.Underline,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.tappable {
                                    resolveLink(state.vault, cameFrom)?.let(onOpenPage)
                                },
                            )
                        }
                    }
                }
            }
        }
    }
}

/** The bar over the keyboard while a block is in hand. */
@Composable
private fun EditBar(colors: WhorlColors, state: EditorState, focused: Block, onDone: () -> Unit) {
    val boxed = checkboxPrefix(focused.field.value.text) > 0
    Column(Modifier.fillMaxWidth().background(colors.surface)) {
        Hairline(colors)
        Row(
            Modifier.fillMaxWidth().navigationBarsPadding().height(52.dp)
                .padding(horizontal = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ToolButton(colors, "Thought", Icons.Outlined.SubdirectoryArrowRight) {
                state.addBranchTo(focused)
            }
            ToolButton(colors, "Paragraph", Icons.AutoMirrored.Outlined.Notes) {
                state.addParagraphAfter(focused)
            }
            ToolButton(
                colors, "Box",
                if (boxed) Icons.Outlined.CheckBox else Icons.Outlined.CheckBoxOutlineBlank,
                active = boxed,
                haptic = if (boxed) Haptic.Off else Haptic.On,
            ) { state.toggleBox(focused) }
            Spacer(Modifier.weight(1f))
            TapIconButton(onClick = { state.deleteBlock(focused) }, haptic = Haptic.Heavy) {
                Icon(
                    Icons.Outlined.Delete, contentDescription = "Delete, with what it led to",
                    tint = colors.muted, modifier = Modifier.size(20.dp),
                )
            }
            Text(
                "Done",
                fontFamily = Geist, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                color = colors.page,
                modifier = Modifier
                    .clip(RoundedCornerShape(50))
                    .background(colors.ink)
                    .tappable(onClick = onDone)
                    .padding(horizontal = 16.dp, vertical = 8.dp),
            )
            Spacer(Modifier.width(6.dp))
        }
    }
}

@Composable
private fun ToolButton(
    colors: WhorlColors,
    label: String,
    icon: ImageVector,
    active: Boolean = false,
    haptic: Haptic = Haptic.Tap,
    onClick: () -> Unit,
) {
    Row(
        Modifier.height(40.dp)
            .clip(RoundedCornerShape(Metrics.smallCorner))
            .tappable(haptic = haptic, onClick = onClick)
            .padding(horizontal = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = if (active) colors.ink else colors.soft, modifier = Modifier.size(18.dp))
        Spacer(Modifier.width(6.dp))
        Text(label, fontFamily = Geist, fontSize = 13.sp, color = if (active) colors.ink else colors.soft)
    }
}

/** Day turning and the word count, along the bottom while reading. */
@Composable
private fun FootBar(
    colors: WhorlColors,
    page: PageRef,
    today: LocalDate,
    words: Int,
    onOpenPage: (PageRef) -> Unit,
) {
    Column(Modifier.fillMaxWidth().background(colors.page)) {
        Hairline(colors)
        Row(
            Modifier.fillMaxWidth().navigationBarsPadding().height(52.dp)
                .padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val day = page as? PageRef.Day
            if (day != null) {
                TapIconButton(onClick = { onOpenPage(PageRef.Day(day.date.minusDays(1))) }, haptic = Haptic.Tick) {
                    Icon(Icons.Outlined.ChevronLeft, contentDescription = "The day before", tint = colors.ink)
                }
            } else {
                Spacer(Modifier.width(48.dp))
            }
            Text(
                buildString {
                    if (day != null && day.date != today) append(shortDate(day.date)).append("  ·  ")
                    append("$words ${if (words == 1) "word" else "words"}")
                },
                fontFamily = Geist,
                fontSize = 12.sp,
                color = colors.muted,
                style = Tabular,
                textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                modifier = Modifier.weight(1f),
            )
            if (day != null) {
                val later = day.date.isBefore(today)
                TapIconButton(
                    onClick = { onOpenPage(PageRef.Day(day.date.plusDays(1))) },
                    enabled = later,
                    haptic = Haptic.Tick,
                ) {
                    Icon(
                        Icons.Outlined.ChevronRight,
                        contentDescription = "The day after",
                        tint = if (later) colors.ink else colors.line,
                    )
                }
            } else {
                Spacer(Modifier.width(48.dp))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// A block, and the thoughts it led to.

/** Where things are, for the one tap handler on a block. Not state: it never redraws. */
private class BlockCoords {
    var box: LayoutCoordinates? = null
    var text: LayoutCoordinates? = null
    var check: LayoutCoordinates? = null
    var layout: TextLayoutResult? = null
}

@Composable
fun BlockView(
    block: Block,
    colors: WhorlColors,
    zoom: Float,
    state: EditorState,
    chain: Set<Long>,
    tick: Int,
    onOpenPage: (PageRef) -> Unit,
    placeholder: String,
    depth: Int = 0,
) {
    @Suppress("UNUSED_VARIABLE") val structural = tick
    val value = block.field.value
    val text = value.text
    val focused = block.id == state.focusedId
    val inChain = block.id in chain
    val isParagraph = depth == 0
    val boxed = block.children.isNotEmpty() || !isParagraph || focused
    val fontSize = (if (isParagraph) 17.sp else 15.sp) * zoom
    val lineHeight = (if (isParagraph) 27.sp else 23.sp) * zoom
    val prefix = checkboxPrefix(text)
    val ticked = isChecked(text)
    val textColor = when {
        ticked && !focused -> colors.muted
        focused || inChain -> colors.ink
        else -> colors.soft
    }
    val style = TextStyle(fontFamily = Geist, fontSize = fontSize, lineHeight = lineHeight, color = textColor)
    val borderColor = when {
        focused -> colors.near
        inChain -> colors.wire
        else -> colors.line
    }
    val coords = remember { BlockCoords() }
    val haptics = LocalHaptics.current
    fun toggleTick() {
        haptics.toggle(on = !isChecked(block.text))
        state.toggleTick(block)
    }
    val rendered = remember(text, prefix, colors) { renderMarkdown(text.drop(prefix), colors) }
    val density = LocalDensity.current
    val checkSize = 18.dp * zoom
    val checkTop = with(density) { ((lineHeight.toDp() - checkSize) / 2).coerceAtLeast(0.dp) }

    Column {
        Row(
            Modifier.fillMaxWidth()
                .then(
                    if (boxed) Modifier.clip(BlockShape)
                        .background(if (focused) colors.hover else Color.Transparent)
                        .border(1.dp, borderColor, BlockShape)
                    else Modifier,
                )
                .onGloballyPositioned { coords.box = it }
                .then(
                    if (focused) Modifier
                    else Modifier.pointerInput(block.id, rendered) {
                        detectTapGestures { pos ->
                            val box = coords.box ?: return@detectTapGestures
                            // The box to tick, with some room around it for a thumb.
                            coords.check?.let { check ->
                                val p = check.localPositionOf(box, pos)
                                val slop = 12.dp.toPx()
                                if (p.x >= -slop && p.y >= -slop &&
                                    p.x <= check.size.width + slop && p.y <= check.size.height + slop
                                ) {
                                    toggleTick()
                                    return@detectTapGestures
                                }
                            }
                            val textCoords = coords.text
                            val layout = coords.layout
                            if (textCoords != null && layout != null && rendered.text.isNotEmpty()) {
                                val p = textCoords.localPositionOf(box, pos)
                                val offset = layout.getOffsetForPosition(p)
                                val inside = p.y in 0f..layout.size.height.toFloat() &&
                                    p.x in 0f..layout.size.width.toFloat()
                                if (inside) {
                                    val link = rendered.text.getStringAnnotations("link", offset, offset).firstOrNull()
                                    if (link != null) {
                                        val target = resolveLink(state.vault, link.item)
                                        // A link to nothing says so, in the hand.
                                        haptics.play(if (target != null) Haptic.Tap else Haptic.Wrong)
                                        target?.let(onOpenPage)
                                        return@detectTapGestures
                                    }
                                }
                                haptics.play(Haptic.Tick)
                                state.focusAt(block, prefix + rendered.rawIndex[offset.coerceIn(0, rendered.rawIndex.lastIndex)])
                            } else {
                                haptics.play(Haptic.Tick)
                                state.focusAt(block, text.length)
                            }
                        }
                    },
                )
                .padding(horizontal = BlockPadH, vertical = BlockPadV),
            verticalAlignment = Alignment.Top,
        ) {
            if (prefix > 0) {
                CheckMark(
                    colors, ticked, checkSize,
                    Modifier.padding(top = checkTop)
                        .onGloballyPositioned { coords.check = it }
                        .then(if (focused) Modifier.tappable(role = Role.Checkbox, haptic = null) { toggleTick() } else Modifier)
                        .semantics {
                            role = Role.Checkbox
                            stateDescription = if (ticked) "Ticked" else "Not ticked"
                            onClick { toggleTick(); true }
                        },
                )
                Spacer(Modifier.width(10.dp))
            } else {
                coords.check = null
            }
            if (focused) {
                BodyField(block, prefix, style, colors, placeholder = if (isParagraph) placeholder else "A thought…", state)
            } else {
                val shown = if (rendered.text.isEmpty()) {
                    AnnotatedString(if (isParagraph) placeholder else "An empty thought")
                } else rendered.text
                Text(
                    shown,
                    style = if (rendered.text.isEmpty()) style.copy(color = colors.wire) else style,
                    onTextLayout = { coords.layout = it },
                    modifier = Modifier.weight(1f)
                        .onGloballyPositioned { coords.text = it }
                        .semantics { contentDescription = shown.text },
                )
            }
        }

        if (block.children.isNotEmpty()) {
            val chainIndex = block.children.indexOfFirst { it.id in chain }
            val childLine = 23.sp * zoom
            Column(
                Modifier.padding(start = Indent, top = Gap),
                verticalArrangement = Arrangement.spacedBy(Gap),
            ) {
                block.children.forEachIndexed { index, child ->
                    Box(
                        Modifier.drawConnector(
                            colors = colors,
                            lineHeight = childLine,
                            last = index == block.children.lastIndex,
                            throughLit = chainIndex >= 0 && index < chainIndex,
                            stubLit = index == chainIndex,
                        ),
                    ) {
                        BlockView(child, colors, zoom, state, chain, tick, onOpenPage, placeholder, depth + 1)
                    }
                }
            }
        }
    }
}

/**
 * The field for the block in hand. The box to tick stays drawn beside it, so
 * the field edits only the words after `[ ] `; the caret is mapped across.
 */
@Composable
private fun BodyField(
    block: Block,
    prefix: Int,
    style: TextStyle,
    colors: WhorlColors,
    placeholder: String,
    state: EditorState,
) {
    val haptics = LocalHaptics.current
    val full = block.field.value
    fun shift(range: TextRange, by: Int, max: Int) =
        TextRange((range.start + by).coerceIn(0, max), (range.end + by).coerceIn(0, max))
    val body = full.text.drop(prefix)
    val bodyValue = TextFieldValue(
        body,
        shift(full.selection, -prefix, body.length),
        full.composition?.let { shift(it, -prefix, body.length) },
    )
    val requester = state.requesterFor(block.id)
    LaunchedEffect(block.id) { runCatching { requester.requestFocus() } }

    // Keep the caret on screen: as the words run onto new lines, and as the
    // keyboard comes up. The field only does this itself when it takes focus.
    val caretView = remember { BringIntoViewRequester() }
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    val density = LocalDensity.current
    val imeBottom = WindowInsets.ime.getBottom(density)
    LaunchedEffect(bodyValue.text, bodyValue.selection, layout, imeBottom) {
        val laid = layout ?: return@LaunchedEffect
        val caret = laid.getCursorRect(bodyValue.selection.end.coerceIn(0, laid.layoutInput.text.length))
        // A line's room above and below, so the caret isn't pressed to the edge.
        val room = with(density) { 24.dp.toPx() }
        caretView.bringIntoView(Rect(caret.left, caret.top - room, caret.right, caret.bottom + room))
    }

    BasicTextField(
        value = bodyValue,
        onValueChange = { changed ->
            val head = block.field.value.text.take(checkboxPrefix(block.field.value.text))
            val newText = head + changed.text
            // `[ ] ` typed out has just become a box.
            if (head.isEmpty() && checkboxPrefix(newText) > 0) haptics.play(Haptic.On)
            block.field.value = TextFieldValue(
                newText,
                shift(changed.selection, head.length, newText.length),
                changed.composition?.let { shift(it, head.length, newText.length) },
            )
            block.text = newText
            state.edited()
        },
        textStyle = style,
        cursorBrush = SolidColor(colors.ink),
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
        onTextLayout = { layout = it },
        modifier = Modifier.fillMaxWidth()
            .bringIntoViewRequester(caretView)
            .focusRequester(requester)
            .onFocusChanged { if (it.isFocused) state.focusedId = block.id },
        decorationBox = { inner ->
            Box {
                if (body.isEmpty()) Text(placeholder, style = style.copy(color = colors.wire))
                inner()
            }
        },
    )
}

/**
 * The line a thought hangs from: down the rail from what it came from, and in
 * to its first line. The last one turns the corner. The way to the thought in
 * hand is drawn brighter, as on the desktop.
 */
private fun Modifier.drawConnector(
    colors: WhorlColors,
    lineHeight: TextUnit,
    last: Boolean,
    throughLit: Boolean,
    stubLit: Boolean,
): Modifier = this.drawBehind {
    val x = -RailX.toPx()
    val y = BlockPadV.toPx() + 1.dp.toPx() + lineHeight.toPx() / 2f
    val top = -Gap.toPx()
    val w = 1.dp.toPx()
    val dim = colors.wire
    val lit = colors.ink.copy(alpha = 0.75f)
    if (last) {
        val r = 6.dp.toPx()
        val path = Path().apply {
            moveTo(x, top)
            lineTo(x, y - r)
            quadraticTo(x, y, x + r, y)
            lineTo(0f, y)
        }
        drawPath(path, if (stubLit) lit else dim, style = Stroke(w))
    } else {
        drawLine(if (throughLit) lit else dim, Offset(x, y), Offset(x, size.height), w)
        drawLine(if (throughLit || stubLit) lit else dim, Offset(x, top), Offset(x, y), w)
        drawLine(if (stubLit) lit else dim, Offset(x, y), Offset(0f, y), w)
    }
}

// ---------------------------------------------------------------------------
// Markdown as it reads.

/** Text with its markers drawn away, and for each shown character, where it is in the raw text. */
class Rendered(val text: AnnotatedString, val rawIndex: IntArray)

/** Markdown as it reads: markers drawn away, as when the caret is elsewhere. */
fun renderMarkdown(text: String, colors: WhorlColors): Rendered {
    val patterns = listOf(
        Regex("\\*\\*(.+?)\\*\\*") to SpanStyle(fontWeight = FontWeight.SemiBold),
        Regex("~~(.+?)~~") to SpanStyle(textDecoration = TextDecoration.LineThrough),
        Regex("`([^`]+?)`") to SpanStyle(fontFamily = GeistMono, background = colors.on),
        Regex("==(.+?)==") to SpanStyle(background = colors.highlight, color = Color(0xFF0A0A0A)),
        Regex("\\[\\[(.+?)]]") to SpanStyle(textDecoration = TextDecoration.Underline),
        Regex("(?<!\\*)\\*([^*]+?)\\*(?!\\*)") to SpanStyle(fontStyle = FontStyle.Italic),
    )
    val map = ArrayList<Int>(text.length + 1)
    val annotated = buildAnnotatedString {
        var base = 0
        var rest = text
        while (rest.isNotEmpty()) {
            var best: Pair<MatchResult, SpanStyle>? = null
            for ((regex, style) in patterns) {
                val match = regex.find(rest) ?: continue
                if (best == null || match.range.first < best.first.range.first) best = match to style
            }
            if (best == null) {
                append(rest)
                for (i in rest.indices) map.add(base + i)
                break
            }
            val (match, style) = best
            val plain = rest.substring(0, match.range.first)
            append(plain)
            for (i in plain.indices) map.add(base + i)
            val group = match.groups[1]!!
            val inner = group.value
            val isLink = match.value.startsWith("[[")
            if (isLink) pushStringAnnotation("link", inner)
            pushStyle(style)
            append(inner)
            pop()
            if (isLink) pop()
            for (i in inner.indices) map.add(base + group.range.first + i)
            base += match.range.last + 1
            rest = rest.substring(match.range.last + 1)
        }
    }
    map.add(text.length)
    return Rendered(annotated, map.toIntArray())
}

// ---------------------------------------------------------------------------
// What links here.

@Composable
private fun Backlinks(
    colors: WhorlColors,
    state: EditorState,
    onOpenPage: (PageRef) -> Unit,
) {
    val page = state.page
    val name = when (page) {
        is PageRef.Day -> page.date.toString()
        is PageRef.Note -> state.title
    }
    val linked by produceState(emptyList<PageText>(), name, page, state.sidebarTick) {
        value = if (name.isBlank()) emptyList() else withContext(Dispatchers.IO) {
            state.vault.index().filter { it.ref != page && it.text.contains("[[$name]]", ignoreCase = true) }
        }
    }
    if (linked.isEmpty()) return
    Spacer(Modifier.height(28.dp))
    SectionLabel(colors, "Linked from")
    Spacer(Modifier.height(8.dp))
    Column(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(Metrics.corner))
            .border(1.dp, colors.line, RoundedCornerShape(Metrics.corner)),
    ) {
        linked.forEachIndexed { index, item ->
            if (index > 0) Hairline(colors)
            Row(
                Modifier.fillMaxWidth().tappable { onOpenPage(item.ref) }
                    .padding(horizontal = BlockPadH, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val (label, sub) = when (val ref = item.ref) {
                    is PageRef.Day -> dayListLabel(ref.date)
                    is PageRef.Note -> item.title to "Note"
                }
                Text(
                    label,
                    fontFamily = Geist, fontSize = 15.sp, color = colors.ink,
                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (sub != null) {
                    Text("  ·  $sub", fontFamily = Geist, fontSize = 13.sp, color = colors.muted, maxLines = 1)
                }
            }
        }
    }
}

fun resolveLink(vault: Vault, target: String): PageRef? {
    val asDate = runCatching { LocalDate.parse(target.trim()) }.getOrNull()
    if (asDate != null) return PageRef.Day(asDate)
    val notes = vault.notes()
    val byTitle = notes.firstOrNull { it.title.equals(target.trim(), ignoreCase = true) }
    if (byTitle != null) return PageRef.Note(byTitle.path)
    val byStem = notes.firstOrNull {
        it.file.nameWithoutExtension.equals(target.trim(), ignoreCase = true)
    }
    return byStem?.let { PageRef.Note(it.path) }
}

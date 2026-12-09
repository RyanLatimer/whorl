package dev.ryanlatimer.whorl

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** Shared measurements, so every screen lines up with every other. */
object Metrics {
    /** Left and right margin of every screen's content. */
    val gutter = 20.dp
    val barHeight = 56.dp
    val rowHeight = 44.dp
    val corner = 10.dp
    val smallCorner = 8.dp
}

/** Numbers that line up in columns. */
val Tabular = TextStyle(fontFeatureSettings = "tnum")

@Composable
fun Hairline(colors: WhorlColors, modifier: Modifier = Modifier, alpha: Float = 1f) {
    Box(modifier.fillMaxWidth().height(1.dp).alpha(alpha).background(colors.line))
}

@Composable
fun VerticalHairline(colors: WhorlColors, modifier: Modifier = Modifier) {
    Box(modifier.fillMaxHeight().width(1.dp).background(colors.line))
}

/** Small capitals over a section, the same on every screen. */
@Composable
fun SectionLabel(colors: WhorlColors, text: String, modifier: Modifier = Modifier) {
    Text(
        text.uppercase(),
        fontFamily = Geist,
        fontSize = 11.sp,
        letterSpacing = 1.sp,
        fontWeight = FontWeight.Medium,
        color = colors.muted,
        modifier = modifier,
    )
}

/**
 * The bar along the top of a secondary screen: back, and its name. The hairline
 * under it only shows once the content has scrolled beneath it.
 */
@Composable
fun ScreenBar(
    colors: WhorlColors,
    title: String,
    onBack: () -> Unit,
    scrolled: Boolean,
    actions: @Composable () -> Unit = {},
) {
    val lineAlpha by animateFloatAsState(if (scrolled) 1f else 0f, label = "bar line")
    Column(Modifier.fillMaxWidth().background(colors.page).statusBarsPadding()) {
        Row(
            Modifier.fillMaxWidth().height(Metrics.barHeight).padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(onClick = onBack) {
                Icon(Icons.AutoMirrored.Outlined.ArrowBack, contentDescription = "Back", tint = colors.ink)
            }
            Spacer(Modifier.width(4.dp))
            Text(
                title,
                fontFamily = GeistPixel,
                fontSize = 20.sp,
                color = colors.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            actions()
        }
        Hairline(colors, alpha = lineAlpha)
    }
}

/** One choice of several, joined into a single control. */
@Composable
fun Segmented(
    colors: WhorlColors,
    options: List<String>,
    selected: Int,
    onSelect: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val shape = RoundedCornerShape(Metrics.corner)
    Row(
        modifier.fillMaxWidth().height(44.dp)
            .clip(shape)
            .border(1.dp, colors.line, shape)
            .padding(4.dp),
    ) {
        options.forEachIndexed { index, label ->
            val on = index == selected
            Box(
                Modifier.weight(1f).fillMaxHeight()
                    .clip(RoundedCornerShape(Metrics.corner - 3.dp))
                    .background(if (on) colors.on else Color.Transparent)
                    .clickable(role = Role.RadioButton) { onSelect(index) },
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    label,
                    fontFamily = Geist,
                    fontSize = 14.sp,
                    fontWeight = if (on) FontWeight.Medium else FontWeight.Normal,
                    color = if (on) colors.ink else colors.muted,
                    maxLines = 1,
                )
            }
        }
    }
}

/** A list row with an icon, as in the drawer's footer and the search commands. */
@Composable
fun IconRow(
    colors: WhorlColors,
    label: String,
    icon: ImageVector,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    trailing: String? = null,
) {
    Row(
        modifier.fillMaxWidth().height(Metrics.rowHeight)
            .clip(RoundedCornerShape(Metrics.smallCorner))
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = colors.muted, modifier = Modifier.size(20.dp))
        Spacer(Modifier.width(14.dp))
        Text(
            label,
            fontFamily = Geist, fontSize = 15.sp, color = colors.ink,
            modifier = Modifier.weight(1f),
        )
        if (trailing != null) {
            Text(trailing, fontFamily = Geist, fontSize = 13.sp, color = colors.muted)
        }
    }
}

/** A box to tick, drawn rather than borrowed, so it matches the hairlines. */
@Composable
fun CheckMark(colors: WhorlColors, ticked: Boolean, size: Dp, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(size * 0.24f)
    Box(
        modifier.size(size).clip(shape)
            .background(if (ticked) colors.ink else Color.Transparent)
            .border(1.5.dp, if (ticked) colors.ink else colors.wire, shape),
        contentAlignment = Alignment.Center,
    ) {
        if (ticked) {
            Icon(
                Icons.Rounded.Check, contentDescription = null,
                tint = colors.page, modifier = Modifier.size(size * 0.8f),
            )
        }
    }
}

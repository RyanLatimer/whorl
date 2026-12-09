package dev.ryanlatimer.whorl

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.text.selection.LocalTextSelectionColors
import androidx.compose.foundation.text.selection.TextSelectionColors
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlin.math.floor
import kotlin.math.pow

/**
 * Black, white and the greys between. The same colours as the desktop (theme.rs)
 * and as ryanlatimer.dev. The brightest line on the page is where you are.
 */
data class WhorlColors(
    val dark: Boolean,
    val page: Color,
    val raised: Color,
    /** Bars and cards that sit above the page: a step off it in both themes. */
    val surface: Color,
    val ink: Color,
    val soft: Color,
    val muted: Color,
    val line: Color,
    val wire: Color,
    val near: Color,
    val speck: Color,
    val hover: Color,
    val on: Color,
    val highlight: Color,
)

fun whorlColors(dark: Boolean): WhorlColors {
    fun grey(d: Int, l: Int): Color {
        val v = if (dark) d else l
        return Color(v, v, v)
    }
    val page = grey(0x00, 0xff)
    val ink = grey(0xed, 0x0a)
    return WhorlColors(
        dark = dark,
        page = page,
        raised = grey(0x0a, 0xff),
        surface = grey(0x0d, 0xf6),
        ink = ink,
        soft = grey(0xc4, 0x3a),
        muted = grey(0x8f, 0x73),
        line = grey(0x26, 0xe5),
        wire = grey(0x52, 0xb0),
        near = grey(0x76, 0x8a),
        speck = grey(0x3a, 0xc4),
        hover = ink.copy(alpha = 0.06f),
        on = ink.copy(alpha = 0.10f),
        highlight = (if (dark) Color(0xFFfacc15) else Color(0xFFfde047))
            .copy(alpha = if (dark) 0.8f else 0.9f),
    )
}

val Geist = FontFamily(
    Font(R.font.geist, FontWeight.Normal),
    Font(R.font.geist, FontWeight.Medium),
    Font(R.font.geist, FontWeight.SemiBold),
    Font(R.font.geist_italic, FontWeight.Normal, FontStyle.Italic),
)
val GeistPixel = FontFamily(Font(R.font.geist_pixel, FontWeight.Normal))
val GeistMono = FontFamily(Font(R.font.geist_mono, FontWeight.Normal))

/**
 * Material underneath, coloured as Whorl, so that everything Material draws for
 * us (ripples, selection handles, the drawer's scrim) is in the same greys.
 */
@Composable
fun WhorlTheme(colors: WhorlColors, content: @Composable () -> Unit) {
    val scheme = if (colors.dark) {
        darkColorScheme(
            primary = colors.ink, onPrimary = colors.page,
            secondary = colors.soft, onSecondary = colors.page,
            background = colors.page, onBackground = colors.ink,
            surface = colors.page, onSurface = colors.ink,
            surfaceVariant = colors.surface, onSurfaceVariant = colors.soft,
            surfaceContainerLow = colors.surface, surfaceContainer = colors.surface,
            outline = colors.wire, outlineVariant = colors.line,
            scrim = Color.Black,
        )
    } else {
        lightColorScheme(
            primary = colors.ink, onPrimary = colors.page,
            secondary = colors.soft, onSecondary = colors.page,
            background = colors.page, onBackground = colors.ink,
            surface = colors.page, onSurface = colors.ink,
            surfaceVariant = colors.surface, onSurfaceVariant = colors.soft,
            surfaceContainerLow = colors.surface, surfaceContainer = colors.surface,
            outline = colors.wire, outlineVariant = colors.line,
            scrim = Color.Black,
        )
    }
    MaterialTheme(colorScheme = scheme) {
        CompositionLocalProvider(
            LocalContentColor provides colors.ink,
            LocalTextSelectionColors provides TextSelectionColors(
                handleColor = colors.ink,
                backgroundColor = colors.ink.copy(alpha = 0.22f),
            ),
            content = content,
        )
    }
}

/**
 * The field of dots from ryanlatimer.dev (dots.wgsl, ported): pitch 7, radius 1.1,
 * solid along the top, thinning out to nothing by the same hash.
 */
@Composable
fun DotField(colors: WhorlColors, modifier: Modifier = Modifier) {
    Canvas(modifier = modifier) {
        val pitch = 7.dp.toPx()
        val radius = 1.1.dp.toPx()
        val height = size.height
        val cols = floor(size.width / pitch).toInt()
        val rows = floor(height / pitch).toInt()
        for (row in 0..rows) {
            val shown = (1.0 - (row * pitch) / height).coerceAtLeast(0.0).pow(2.4)
            if (shown <= 0.0) continue
            for (col in 0..cols) {
                if (chance(col, row) > shown) continue
                drawCircle(
                    color = colors.speck,
                    radius = radius,
                    center = Offset((col + 0.5f) * pitch, (row + 0.5f) * pitch),
                )
            }
        }
    }
}

private fun chance(x: Int, y: Int): Double {
    var h = (x * 374761393 + y * 668265263) xor 0x5bd1e995.toInt()
    h = (h xor (h ushr 13)) * 1274126177
    return ((h ushr 8) and 0xffffff).toDouble() / 16777215.0
}

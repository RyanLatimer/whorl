package dev.ryanlatimer.whorl

import android.os.SystemClock
import android.view.View
import androidx.compose.foundation.clickable
import androidx.compose.material3.IconButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.core.view.HapticFeedbackConstantsCompat
import androidx.core.view.ViewCompat

/** What the phone can say in the hand. Older Androids get the nearest one they have. */
enum class Haptic(val constant: Int) {
    /** One of many going by: the weeks of the year grid under a finger. */
    Flick(HapticFeedbackConstantsCompat.SEGMENT_FREQUENT_TICK),
    /** A step or a choice: a day turned, a size picked, a folder folded, the caret put down. */
    Tick(HapticFeedbackConstantsCompat.SEGMENT_TICK),
    /** A button or a row. */
    Tap(HapticFeedbackConstantsCompat.CONTEXT_CLICK),
    On(HapticFeedbackConstantsCompat.TOGGLE_ON),
    Off(HapticFeedbackConstantsCompat.TOGGLE_OFF),
    /** The drawer going past the point where it opens or shuts. */
    Threshold(HapticFeedbackConstantsCompat.GESTURE_THRESHOLD_ACTIVATE),
    /** It worked: synced, unlocked, put back. */
    Done(HapticFeedbackConstantsCompat.CONFIRM),
    /** It didn't. */
    Wrong(HapticFeedbackConstantsCompat.REJECT),
    /** Something went away: a thought, a note, a day. */
    Heavy(HapticFeedbackConstantsCompat.LONG_PRESS),
}

/**
 * Plays [Haptic]s through the view, so they follow the phone's own touch feedback setting and
 * need no permission. (Long presses aren't here: Compose plays those itself.)
 */
class Haptics(private val view: View?) {
    private var last = 0L

    fun play(haptic: Haptic) {
        last = SystemClock.uptimeMillis()
        view?.let { ViewCompat.performHapticFeedback(it, haptic.constant) }
    }

    /** Plays [haptic] unless something just played: for what a tap that was already felt sets off. */
    fun playIfQuiet(haptic: Haptic) {
        if (SystemClock.uptimeMillis() - last > 400) play(haptic)
    }

    fun toggle(on: Boolean) = play(if (on) Haptic.On else Haptic.Off)

    fun outcome(good: Boolean) = play(if (good) Haptic.Done else Haptic.Wrong)
}

val LocalHaptics = staticCompositionLocalOf { Haptics(null) }

/** `clickable`, felt. A null [haptic] is for a click that plays its own. */
@Composable
fun Modifier.tappable(
    enabled: Boolean = true,
    role: Role? = null,
    haptic: Haptic? = Haptic.Tap,
    onClick: () -> Unit,
): Modifier {
    val haptics = LocalHaptics.current
    return clickable(enabled = enabled, role = role) {
        haptic?.let(haptics::play)
        onClick()
    }
}

/** `IconButton`, felt. */
@Composable
fun TapIconButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    haptic: Haptic = Haptic.Tap,
    content: @Composable () -> Unit,
) {
    val haptics = LocalHaptics.current
    IconButton(onClick = { haptics.play(haptic); onClick() }, modifier = modifier, enabled = enabled, content = content)
}

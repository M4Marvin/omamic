package audio.omamic.design.components.audio

import android.os.Build
import android.view.HapticFeedbackConstants
import android.view.View

internal fun View.performDetentHaptic() {
    val constant =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            HapticFeedbackConstants.SEGMENT_TICK
        } else {
            HapticFeedbackConstants.CLOCK_TICK
        }
    performHapticFeedback(constant)
}

internal fun View.performMuteHaptic(muted: Boolean) {
    val constant =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            if (muted) HapticFeedbackConstants.REJECT else HapticFeedbackConstants.CONFIRM
        } else {
            if (muted) HapticFeedbackConstants.LONG_PRESS else HapticFeedbackConstants.CONTEXT_CLICK
        }
    performHapticFeedback(constant)
}

internal fun View.performConfirmHaptic() {
    val constant =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            HapticFeedbackConstants.CONFIRM
        } else {
            HapticFeedbackConstants.LONG_PRESS
        }
    performHapticFeedback(constant)
}

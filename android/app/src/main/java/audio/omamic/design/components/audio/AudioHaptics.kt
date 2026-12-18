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

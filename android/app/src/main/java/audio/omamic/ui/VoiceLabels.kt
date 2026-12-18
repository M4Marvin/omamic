package audio.omamic.ui

import android.content.Context
import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import audio.omamic.R
import audio.omamic.native.Suppression
import audio.omamic.native.VoiceDraft

@StringRes
internal fun suppressionLabelRes(suppression: Suppression): Int =
    when (suppression) {
        Suppression.NONE -> R.string.noise_suppression_off
        Suppression.RNNOISE -> R.string.noise_suppression_rnnoise
        Suppression.DEEP_FILTER_NET -> R.string.noise_suppression_deep_filter
    }

@Composable
internal fun suppressionLabel(suppression: Suppression): String =
    stringResource(suppressionLabelRes(suppression))

internal fun voiceRuntimeIsWarning(runtime: String?): Boolean =
    runtime == "Bypassed" || runtime == "Recovering"

@Composable
internal fun voiceRuntimeLabel(runtime: String?): String =
    voiceRuntimeLabel(LocalContext.current, runtime)

internal fun voiceRuntimeLabel(context: Context, runtime: String?): String =
    when (runtime) {
        null -> context.getString(R.string.diag_empty)
        "Off" -> context.getString(R.string.voice_runtime_off)
        "Active" -> context.getString(R.string.voice_runtime_active)
        "Bypassed" -> context.getString(R.string.voice_runtime_bypassed)
        "Recovering" -> context.getString(R.string.voice_runtime_recovering)
        else -> runtime
    }

internal fun eqIsFlat(draft: VoiceDraft?): Boolean =
    draft == null || draft.eq.all { it.toInt() == 0 }

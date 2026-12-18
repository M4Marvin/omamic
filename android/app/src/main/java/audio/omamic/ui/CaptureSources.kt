package audio.omamic.ui

import android.content.Context
import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import audio.omamic.R

internal data class CaptureSourceOption(
    val value: Int,
    @param:StringRes val title: Int,
    @param:StringRes val description: Int,
)

internal val captureSourceOptions: List<CaptureSourceOption> =
    listOf(
        CaptureSourceOption(0, R.string.source_automatic, R.string.source_automatic_description),
        CaptureSourceOption(1, R.string.source_standard, R.string.source_standard_description),
        CaptureSourceOption(7, R.string.source_calls, R.string.source_calls_description),
        CaptureSourceOption(6, R.string.source_speech, R.string.source_speech_description),
        CaptureSourceOption(
            10,
            R.string.source_performance,
            R.string.source_performance_description,
        ),
        CaptureSourceOption(5, R.string.source_camera, R.string.source_camera_description),
        CaptureSourceOption(9, R.string.source_raw, R.string.source_raw_description),
    )

internal fun captureSourceOption(value: Int): CaptureSourceOption? =
    captureSourceOptions.firstOrNull { it.value == value }

internal fun captureSourceLabel(context: Context, value: Int): String =
    captureSourceOption(value)?.let { context.getString(it.title) }
        ?: context.getString(R.string.source_unknown, value)

@Composable
internal fun captureSourceLabel(value: Int): String =
    stringResource(captureSourceOption(value)?.title ?: R.string.source_unknown, value)

package audio.omamic

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import audio.omamic.native.SensitivityMode
import audio.omamic.native.Suppression
import audio.omamic.native.UiView
import audio.omamic.native.VoiceEdit
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.roundToInt

/**
 * The voice-processing card. The draft lives in the core and arrives in the view; every control
 * sends its edit as an event and shows what comes back.
 */
@Composable
internal fun VoiceControls(
    view: UiView,
    enabled: Boolean,
    failure: FailureSurface? = null,
    inputLevel: (() -> Float?)? = null,
    voiceEdit: (VoiceEdit) -> Unit,
) {
    val draft = view.voiceDraft ?: return
    val routes = view.status?.desktopRoutes
    val algorithms =
        listOf(
                Triple(Suppression.NONE, stringResource(R.string.noise_suppression_off), null),
                Triple(
                    Suppression.RNNOISE,
                    "RNNoise",
                    stringResource(R.string.noise_suppression_rnnoise_description),
                ),
                Triple(
                    Suppression.DEEP_FILTER_NET,
                    "DeepFilterNet",
                    stringResource(R.string.noise_suppression_deep_filter_description),
                ),
            )
            .filter { (value, _, _) ->
                routes == null || routes.suppressionAlgorithms.contains(value)
            }
    val thresholdLabel = stringResource(R.string.voice_threshold)
    val bands =
        listOf(
            stringResource(R.string.equalizer_low),
            stringResource(R.string.equalizer_mid),
            stringResource(R.string.equalizer_high),
        )
    var suppressionSheet by remember { mutableStateOf(false) }
    var sensitivitySheet by remember { mutableStateOf(false) }
    SectionCard {
        SettingRow(
            stringResource(R.string.noise_suppression),
            algorithms.firstOrNull { it.first == draft.suppression }?.second
                ?: stringResource(R.string.unavailable),
            enabled = enabled,
            onClick = { suppressionSheet = true },
        )
        RowDivider()
        SettingRow(
            stringResource(R.string.automatic_level),
            stringResource(R.string.automatic_level_description),
            enabled = enabled,
            onClick = { voiceEdit(VoiceEdit.AutoLevel(!draft.autoLevel)) },
        ) {
            Switch(checked = draft.autoLevel, onCheckedChange = null, enabled = enabled)
        }
        RowDivider()
        SettingRow(
            stringResource(R.string.input_sensitivity),
            when (draft.sensitivity) {
                SensitivityMode.AUTOMATIC -> stringResource(R.string.sensitivity_automatic)
                SensitivityMode.MANUAL ->
                    stringResource(R.string.sensitivity_manual_value, draft.threshold.toInt())
                SensitivityMode.OFF -> stringResource(R.string.sensitivity_off)
                else -> stringResource(R.string.sensitivity_off)
            },
            enabled = enabled,
            onClick = { sensitivitySheet = true },
        )
        if (draft.sensitivity == SensitivityMode.MANUAL) {
            Column(Modifier.padding(horizontal = 20.dp)) {
                val level = inputLevel?.let { rememberLevel(it) }
                OmamicSlider(
                    value = draft.threshold.toFloat(),
                    onValueChange = { value ->
                        voiceEdit(
                            VoiceEdit.Threshold(value.roundToInt().coerceIn(-60, -20).toByte())
                        )
                    },
                    valueRange = THRESHOLD_LOW..THRESHOLD_HIGH,
                    enabled = enabled,
                    level = level?.let { state -> { state.value } },
                    contentDescription = thresholdLabel,
                )
                Text(
                    stringResource(
                        if (level == null) R.string.voice_threshold_hint
                        else R.string.voice_threshold_level_hint
                    ),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        RowDivider()
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                stringResource(R.string.equalizer),
                Modifier.weight(1f),
                style = MaterialTheme.typography.bodyLarge,
            )
            if (draft.eq.any { it.toInt() != 0 })
                TextButton(
                    onClick = {
                        draft.eq.indices.forEach { band ->
                            voiceEdit(VoiceEdit.Eq(band = band.toUByte(), gain = 0))
                        }
                    },
                    enabled = enabled,
                ) {
                    Text(
                        stringResource(R.string.action_reset),
                        style = MaterialTheme.typography.labelLarge,
                        color = MaterialTheme.colorScheme.secondary,
                    )
                }
        }
        bands.forEachIndexed { index, label ->
            Column(Modifier.padding(horizontal = 20.dp)) {
                Row(Modifier.fillMaxWidth()) {
                    Text(
                        label,
                        Modifier.weight(1f),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Text(
                        stringResource(
                            R.string.decibels,
                            "${if (draft.eq[index].toInt() > 0) "+" else ""}${draft.eq[index].toInt()}",
                        ),
                        style = OmamicMono.copy(
                            fontSize = MaterialTheme.typography.bodyMedium.fontSize,
                        ),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                OmamicSlider(
                    value = draft.eq[index].toFloat(),
                    onValueChange = { value ->
                        voiceEdit(
                            VoiceEdit.Eq(
                                band = index.toUByte(),
                                gain = value.roundToInt().coerceIn(-12, 12).toByte(),
                            )
                        )
                    },
                    valueRange = -12f..12f,
                    enabled = enabled,
                    bipolar = true,
                    contentDescription = label,
                )
            }
        }
    }
    if (suppressionSheet)
        AudioChoiceSheet(
            stringResource(R.string.noise_suppression),
            dismiss = { suppressionSheet = false },
        ) {
            algorithms.forEach { (value, label, description) ->
                AudioChoiceRow(
                    label,
                    selected = draft.suppression == value,
                    enabled = enabled,
                    description = description,
                ) {
                    suppressionSheet = false
                    voiceEdit(VoiceEdit.Suppression(value))
                }
            }
        }
    if (sensitivitySheet)
        AudioChoiceSheet(
            stringResource(R.string.input_sensitivity),
            dismiss = { sensitivitySheet = false },
        ) {
            listOf(
                    Triple(
                        SensitivityMode.OFF,
                        stringResource(R.string.sensitivity_off),
                        stringResource(R.string.sensitivity_off_description),
                    ),
                    Triple(
                        SensitivityMode.AUTOMATIC,
                        stringResource(R.string.sensitivity_automatic),
                        stringResource(R.string.sensitivity_automatic_description),
                    ),
                    Triple(
                        SensitivityMode.MANUAL,
                        stringResource(R.string.sensitivity_manual),
                        stringResource(R.string.sensitivity_manual_description),
                    ),
                )
                .forEach { (value, label, description) ->
                    AudioChoiceRow(
                        label,
                        selected = draft.sensitivity == value,
                        enabled = enabled,
                        description = description,
                    ) {
                        sensitivitySheet = false
                        voiceEdit(VoiceEdit.Sensitivity(value))
                    }
                }
        }
    // A failed apply resets the card's opinions; the core rebased the draft
    // back to the computer's word already.
    LaunchedEffect(failure) {
        if (failure != null) {
            suppressionSheet = false
            sensitivitySheet = false
        }
    }
}

private const val THRESHOLD_LOW = -60f
private const val THRESHOLD_HIGH = -20f

/** The input level in dB, rising at once and falling 20 dB a second, updated every frame. */
@Composable
private fun rememberLevel(read: () -> Float?): State<Float> {
    val shown = remember { mutableFloatStateOf(THRESHOLD_LOW) }
    LaunchedEffect(read) {
        var last = 0L
        while (true) {
            withFrameNanos { now ->
                val db = read()?.let { 20f * log10(it.coerceAtLeast(0.000001f)) } ?: THRESHOLD_LOW
                val seconds = if (last == 0L) 0f else (now - last) / 1e9f
                last = now
                shown.floatValue =
                    max(db, shown.floatValue - 20f * seconds).coerceAtLeast(THRESHOLD_LOW)
            }
        }
    }
    return shown
}

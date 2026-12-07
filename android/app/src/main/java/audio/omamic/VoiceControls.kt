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
import audio.omamic.native.Suppression
import audio.omamic.UiState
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
    view: UiState,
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
                Triple(
                    Suppression.DPDF_NET,
                    "DPDFNet",
                    stringResource(R.string.noise_suppression_dpdfnet_description),
                ),
            )
    val bands =
        listOf(
            stringResource(R.string.equalizer_low),
            stringResource(R.string.equalizer_mid),
            stringResource(R.string.equalizer_high),
        )
    var suppressionSheet by remember { mutableStateOf(false) }
    var levelSheet by remember { mutableStateOf(false) }
    SectionCard {
        SettingRow(
            stringResource(R.string.noise_suppression),
            algorithms.firstOrNull { it.first == draft.suppression }?.second
                ?: stringResource(R.string.unavailable),
            enabled = enabled,
            onClick = { suppressionSheet = true },
        )
        if (draft.suppression == Suppression.DEEP_FILTER_NET ||
            draft.suppression == Suppression.DPDF_NET) {
            RowDivider()
            SettingRow(
                stringResource(R.string.suppression_level),
                when (draft.levelDb) {
                    9 -> stringResource(R.string.suppression_level_light)
                    18 -> stringResource(R.string.suppression_level_balanced)
                    100 -> stringResource(R.string.suppression_level_max)
                    else -> stringResource(R.string.suppression_level_custom, draft.levelDb)
                },
                enabled = enabled,
                onClick = { levelSheet = true },
            )
        }
        RowDivider()
        SettingRow(
            stringResource(R.string.voice_high_pass),
            stringResource(R.string.voice_high_pass_description),
            enabled = enabled,
            onClick = { voiceEdit(VoiceEdit.HighPass(!draft.highPass)) },
        ) {
            Switch(checked = draft.highPass, onCheckedChange = null, enabled = enabled)
        }
        RowDivider()
        SettingRow(
            stringResource(R.string.voice_gate),
            stringResource(R.string.voice_gate_description),
            enabled = enabled,
            onClick = { voiceEdit(VoiceEdit.VoiceGate(!draft.voiceGate)) },
        ) {
            Switch(checked = draft.voiceGate, onCheckedChange = null, enabled = enabled)
        }
        RowDivider()
        SettingRow(
            stringResource(R.string.automatic_level),
            stringResource(R.string.automatic_level_description),
            enabled = enabled,
            onClick = { voiceEdit(VoiceEdit.AutoLeveling(!draft.autoLeveling)) },
        ) {
            Switch(checked = draft.autoLeveling, onCheckedChange = null, enabled = enabled)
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
                val available = routes == null || routes.suppressionAlgorithms.contains(value)
                AudioChoiceRow(
                    label,
                    selected = draft.suppression == value,
                    enabled = enabled && available,
                    description =
                        if (available) description
                        else stringResource(R.string.noise_suppression_not_installed),
                ) {
                    suppressionSheet = false
                    voiceEdit(VoiceEdit.Suppression(value))
                }
            }
        }
    if (levelSheet)
        AudioChoiceSheet(
            stringResource(R.string.suppression_level),
            dismiss = { levelSheet = false },
        ) {
            listOf(
                    Triple(
                        9,
                        stringResource(R.string.suppression_level_light),
                        stringResource(R.string.suppression_level_light_description),
                    ),
                    Triple(
                        18,
                        stringResource(R.string.suppression_level_balanced),
                        stringResource(R.string.suppression_level_balanced_description),
                    ),
                    Triple(
                        100,
                        stringResource(R.string.suppression_level_max),
                        stringResource(R.string.suppression_level_max_description),
                    ),
                )
                .forEach { (db, label, description) ->
                    AudioChoiceRow(
                        label,
                        selected = draft.levelDb == db,
                        enabled = enabled,
                        description = description,
                    ) {
                        levelSheet = false
                        voiceEdit(VoiceEdit.Level(db.toByte()))
                    }
                }
        }    // A failed apply resets the card's opinions; the core rebased the draft
    // back to the computer's word already.
    LaunchedEffect(failure) {
        if (failure != null) {
            suppressionSheet = false
            levelSheet = false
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

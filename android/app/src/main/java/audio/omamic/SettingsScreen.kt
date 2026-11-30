package audio.omamic

import android.content.ClipData
import android.content.ClipboardManager
import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import audio.omamic.native.Settings
import audio.omamic.native.VoiceEdit
import kotlinx.coroutines.delay

internal val microphoneSources =
    listOf(
        MicrophoneSource(0, R.string.source_automatic, R.string.source_automatic_description),
        MicrophoneSource(1, R.string.source_standard, R.string.source_standard_description),
        MicrophoneSource(7, R.string.source_calls, R.string.source_calls_description),
        MicrophoneSource(6, R.string.source_speech, R.string.source_speech_description),
        MicrophoneSource(10, R.string.source_performance, R.string.source_performance_description),
        MicrophoneSource(5, R.string.source_camera, R.string.source_camera_description),
        MicrophoneSource(9, R.string.source_raw, R.string.source_raw_description),
    )

internal data class MicrophoneSource(
    val value: Int,
    @param:StringRes val title: Int,
    @param:StringRes val description: Int,
)

private const val SOURCE_URL = "https://github.com/M4Marvin/omamic"

@Composable
internal fun SettingsScreen(
    ui: UiState,
    status: Snapshot,
    busy: Boolean,
    edit: (Settings) -> Unit,
    apply: () -> Unit,
    voiceEdit: (VoiceEdit) -> Unit,
    refreshReadings: () -> Unit,
    microphoneLevel: () -> Float?,
    trusted: Boolean,
    setTrusted: (Boolean) -> Unit,
) {
    LaunchedEffect(Unit) {
        while (true) {
            refreshReadings()
            delay(500)
        }
    }
    var sources by remember { mutableStateOf(false) }
    val context = LocalContext.current
    SectionHeader(stringResource(R.string.settings_input))
    SectionCard {
        SettingRow(
            stringResource(R.string.recording_mode),
            recordingModeDescription(context, ui.settings.source, status),
            enabled = !busy,
            onClick = { sources = true },
        )
    }
    if (sources)
        AudioChoiceSheet(stringResource(R.string.recording_mode), dismiss = { sources = false }) {
            microphoneSources.forEach { source ->
                AudioChoiceRow(
                    stringResource(source.title),
                    selected = ui.settings.source == source.value,
                    enabled = !busy,
                    description = stringResource(source.description),
                ) {
                    edit(ui.settings.copy(source = source.value))
                    apply()
                    sources = false
                }
            }
        }
    SectionHeader(stringResource(R.string.settings_processing))
    voiceRuntimeDescription(status)?.let { Notice(it.resolve()) }
    val routes = status.routes
    if (routes == null)
        SectionCard {
            SettingRow(
                stringResource(R.string.voice_not_connected),
                stringResource(R.string.voice_connect_hint),
                enabled = false,
            )
        }
    else
        VoiceControls(
            view = ui.view,
            enabled = !busy && !status.inUse && status.connected,
            failure = ui.session.error,
            inputLevel = microphoneLevel.takeIf { status.running(0) },
            voiceEdit = voiceEdit,
        )
    SectionHeader(stringResource(R.string.pairing_header))
    SectionCard {
        SettingRow(
            stringResource(R.string.trusted_mode),
            stringResource(R.string.trusted_mode_description),
            onClick = { setTrusted(!trusted) },
        ) {
            Switch(checked = trusted, onCheckedChange = null)
        }
    }
    SectionHeader(stringResource(R.string.about))
    val uriHandler = LocalUriHandler.current
    var details by rememberSaveable { mutableStateOf(false) }
    var copied by remember { mutableStateOf(false) }
    SectionCard {
        SettingRow(
            stringResource(R.string.about_version, BuildConfig.VERSION_NAME),
            stringResource(R.string.about_license),
        )
        RowDivider()
        SettingRow(
            stringResource(R.string.source_code),
            "github.com/M4Marvin/omamic",
            onClick = { uriHandler.openUri(SOURCE_URL) },
        )
        RowDivider()
        StoreOptions()
        RowDivider()
        SettingRow(
            stringResource(R.string.diagnostics),
            stringResource(R.string.diagnostics_description),
            onClick = { details = !details },
        ) {
            Text(
                stringResource(if (details) R.string.action_hide else R.string.action_show),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.secondary,
            )
        }
        if (details) {
            val sections = diagnostics(context, ui, status)
            val clipLabel = stringResource(R.string.diagnostics)
            Surface(
                Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                border = BorderStroke(1.dp, LocalOmamicColors.current.border),
            ) {
                Column(
                    Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    sections.forEach { section ->
                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text(
                                section.title.uppercase(),
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            section.rows.forEach { (label, value) ->
                                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                                    Text(
                                        label,
                                        Modifier.weight(1f),
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                    Text(
                                        value,
                                        Modifier.weight(1.4f),
                                        style = OmamicMono.copy(
                                            fontSize = MaterialTheme.typography.bodySmall.fontSize,
                                        ),
                                        textAlign = TextAlign.End,
                                    )
                                }
                            }
                        }
                    }
                }
            }
            Button(
                onClick = {
                    context
                        .getSystemService(ClipboardManager::class.java)
                        .setPrimaryClip(
                            ClipData.newPlainText(
                                clipLabel,
                                diagnosticText(diagnostics(context.inEnglish(), ui, status)),
                            )
                        )
                    copied = true
                },
                colors =
                    ButtonDefaults.buttonColors(
                        containerColor = MaterialTheme.colorScheme.secondary,
                        contentColor = MaterialTheme.colorScheme.onSecondary,
                    ),
                modifier = Modifier.fillMaxWidth().padding(16.dp),
            ) {
                Text(
                    stringResource(
                        if (copied) R.string.diagnostics_copied else R.string.diagnostics_copy
                    ),
                    style = MaterialTheme.typography.labelLarge,
                )
            }
            LaunchedEffect(copied) {
                if (copied) {
                    delay(2000)
                    copied = false
                }
            }
        }
    }
}

package audio.omamic

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import audio.omamic.native.Computer
import audio.omamic.native.SavedComputer
import audio.omamic.native.manualEndpoint
import audio.omamic.native.protocolVersion

@Composable
internal fun Computers(
    ui: UiState,
    selected: SavedComputer?,
    busy: Boolean,
    select: (SavedComputer) -> Unit,
    pair: (Computer) -> Unit,
    confirmPair: () -> Unit,
    cancelPair: () -> Unit,
    refresh: () -> Unit,
) {
    val others = ui.saved.filter { it.fingerprint != ui.selected }
    if (selected != null || others.isNotEmpty()) {
        Text(stringResource(R.string.computers_yours), style = MaterialTheme.typography.titleLarge)
        selected?.let { SelectedComputerCard(it, ui) }
        others.forEach { computer ->
            ChoiceCard(
                computer.name,
                stringResource(R.string.computer_tap_to_switch),
                enabled = !busy,
            ) {
                select(computer)
            }
        }
    }
    AddComputer(ui, busy, pair, confirmPair, cancelPair, refresh)
}

/** The computer this phone uses: its name, the "Using now" tag, and whether it answers. */
@Composable
private fun SelectedComputerCard(computer: SavedComputer, ui: UiState) {
    val reachable = ui.nearby.any { it.fingerprint == computer.fingerprint } || ui.selectedOnUsb
    Surface(
        Modifier.fillMaxWidth(),
        shape = MaterialTheme.shapes.large,
        color = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        Row(
            Modifier.fillMaxWidth().padding(20.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(computer.name, style = MaterialTheme.typography.titleLarge)
                UsingNowTag()
            }
            StatusDot(
                color =
                    if (reachable) LocalOmamicColors.current.success
                    else MaterialTheme.colorScheme.outline,
            )
        }
    }
}

/** The small lavender pill that marks the computer in use. */
@Composable
private fun UsingNowTag() {
    Surface(
        shape = RoundedCornerShape(percent = 50),
        color = MaterialTheme.colorScheme.primaryContainer,
    ) {
        Text(
            stringResource(R.string.computer_using_now),
            Modifier.padding(horizontal = 10.dp, vertical = 2.dp),
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.onPrimaryContainer,
        )
    }
}

@Composable
internal fun AddComputer(
    ui: UiState,
    busy: Boolean,
    pair: (Computer) -> Unit,
    confirmPair: () -> Unit,
    cancelPair: () -> Unit,
    refresh: () -> Unit,
) {
    var manualDialog by remember { mutableStateOf(false) }
    var scanDialog by remember { mutableStateOf(false) }
    ui.pairingName?.let { PairingCard(ui, confirmPair, cancelPair) }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(
            stringResource(R.string.nearby),
            style = MaterialTheme.typography.titleLarge,
            modifier = Modifier.weight(1f),
        )
        IconButton(onClick = refresh, enabled = !busy) {
            Icon(
                painterResource(R.drawable.ic_refresh),
                contentDescription = stringResource(R.string.action_refresh),
            )
        }
    }
    val nearby = ui.nearby.filter { n -> ui.saved.none { it.fingerprint == n.fingerprint } }
    if (nearby.isEmpty() && ui.incompatible.isEmpty())
        Text(
            stringResource(if (ui.discovering) R.string.nearby_looking else R.string.nearby_none),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    nearby.forEach { computer ->
        ChoiceCard(computer.name, stringResource(R.string.nearby_tap_to_pair), enabled = !busy) {
            pair(computer)
        }
    }
    ui.incompatible.forEach { computer ->
        ChoiceCard(
            computer.name,
            stringResource(
                if (computer.newer()) R.string.nearby_update_app
                else R.string.nearby_update_computer
            ),
            enabled = false,
        ) {}
    }
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        OutlinedButton(
            onClick = { scanDialog = true },
            enabled = !busy,
            modifier = Modifier.weight(1f),
            border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
        ) {
            Text(stringResource(R.string.scan_qr))
        }
        OutlinedButton(
            onClick = { manualDialog = true },
            enabled = !busy,
            modifier = Modifier.weight(1f),
            border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
        ) {
            Text(stringResource(R.string.pair_by_ip))
        }
    }
    if (manualDialog) ManualPairDialog(dismiss = { manualDialog = false }, pair = pair)
    if (scanDialog) ScanQrDialog(dismiss = { scanDialog = false }, pair = pair)
}

/** The code moment: the brand bars, the computer's name, and one code to compare. */
@Composable
internal fun PairingCard(ui: UiState, confirmPair: () -> Unit, cancelPair: () -> Unit) {
    val computer = ui.pairingName ?: return
    Surface(
        Modifier.fillMaxWidth(),
        shape = MaterialTheme.shapes.large,
        color = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        Column(
            Modifier.fillMaxWidth().padding(20.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            OmamicBars(
                Modifier.size(width = 54.dp, height = 40.dp),
                color = MaterialTheme.colorScheme.primary,
            )
            Text(
                stringResource(R.string.pairing_with, computer),
                style = MaterialTheme.typography.titleLarge,
            )
            val code = ui.pairingCode
            if (code == null) {
                Text(
                    stringResource(R.string.pairing_waiting),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else {
                Text(
                    stringResource(
                        if (ui.pairingConfirm) R.string.pairing_confirm_if_showed
                        else R.string.pairing_allow_if_shows
                    ),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                CodeDisplay(code)
                Text(
                    stringResource(R.string.pairing_codes_differ),
                    style = MaterialTheme.typography.bodySmall,
                    color = LocalOmamicColors.current.warning,
                )
                if (ui.pairingConfirm) {
                    Button(onClick = confirmPair, modifier = Modifier.fillMaxWidth()) {
                        Text(stringResource(R.string.action_codes_match))
                    }
                }
            }
            TextButton(onClick = cancelPair) { Text(stringResource(R.string.action_cancel)) }
        }
    }
}

/** A tappable computer card; a disabled one is visually retired: dimmed, no affordance. */
@Composable
private fun ChoiceCard(name: String, state: String, enabled: Boolean, action: () -> Unit) {
    Surface(
        onClick = action,
        enabled = enabled,
        modifier =
            Modifier.fillMaxWidth().then(if (enabled) Modifier else Modifier.alpha(0.55f)),
        shape = MaterialTheme.shapes.large,
        color = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        Row(
            Modifier.fillMaxWidth().padding(20.dp),
            horizontalArrangement = Arrangement.spacedBy(16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    name,
                    style = MaterialTheme.typography.titleMedium,
                    color =
                        if (enabled) MaterialTheme.colorScheme.onSurface
                        else MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Text(
                    state,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (enabled) DisclosureIndicator()
        }
    }
}

@Composable
private fun ManualPairDialog(dismiss: () -> Unit, pair: (Computer) -> Unit) {
    var address by remember { mutableStateOf("") }
    var name by remember { mutableStateOf("") }
    val endpoint = manualEndpoint(address)
    val defaultName = stringResource(R.string.computer_default_name)
    AlertDialog(
        onDismissRequest = dismiss,
        containerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
        title = {
            Text(
                stringResource(R.string.pair_by_ip),
                style = MaterialTheme.typography.titleLarge,
            )
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    stringResource(R.string.pair_by_ip_body),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                OutlinedTextField(
                    value = address,
                    onValueChange = { address = it.take(21) },
                    label = { Text(stringResource(R.string.ip_address)) },
                    placeholder = { Text("192.168.1.10") },
                    singleLine = true,
                    // The address is machine data; it speaks mono.
                    textStyle = TextStyle(fontFamily = FontFamily.Monospace),
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it.take(64) },
                    label = { Text(stringResource(R.string.computer_name_optional)) },
                    singleLine = true,
                )
            }
        },
        confirmButton = {
            TextButton(
                onClick = {
                    endpoint?.let {
                        pair(
                            Computer(
                                name = name.trim().ifEmpty { defaultName },
                                fingerprint = "",
                                endpoint = it.toString(),
                                endpoints = listOf(it.toString()),
                                version = protocolVersion().toString(),
                            )
                        )
                        dismiss()
                    }
                },
                enabled = endpoint != null,
            ) {
                Text(stringResource(R.string.action_pair))
            }
        },
        dismissButton = {
            TextButton(onClick = dismiss) { Text(stringResource(R.string.action_cancel)) }
        },
    )
}

@Composable
private fun ScanQrDialog(dismiss: () -> Unit, pair: (Computer) -> Unit) {
    val context = androidx.compose.ui.platform.LocalContext.current
    var rawUri by remember { mutableStateOf("") }
    val parsed = PairingUriParser.parse(rawUri)
    val scanner = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.StartActivityForResult()
    ) { result ->
        val contents = result.data?.getStringExtra("SCAN_RESULT")
            ?: result.data?.dataString
        if (contents != null) {
            val target = PairingUriParser.parse(contents)
            if (target != null) {
                pair(
                    Computer(
                        name = target.name,
                        fingerprint = target.fingerprint,
                        endpoint = target.endpoint,
                        endpoints = listOf(target.endpoint),
                        version = protocolVersion().toString(),
                    )
                )
                dismiss()
            } else {
                rawUri = contents
            }
        }
    }
    AlertDialog(
        onDismissRequest = dismiss,
        containerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
        title = {
            Text(
                stringResource(R.string.scan_qr),
                style = MaterialTheme.typography.titleLarge,
            )
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    stringResource(R.string.scan_qr_body),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Button(
                    onClick = {
                        val intent = android.content.Intent("com.google.zxing.client.android.SCAN").apply {
                            putExtra("SCAN_MODE", "QR_CODE_MODE")
                        }
                        runCatching { scanner.launch(intent) }.onFailure {
                            runCatching {
                                context.startActivity(
                                    android.content.Intent(android.provider.MediaStore.INTENT_ACTION_STILL_IMAGE_CAMERA)
                                )
                            }
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(stringResource(R.string.scan_qr_open_camera))
                }
                OutlinedTextField(
                    value = rawUri,
                    onValueChange = { rawUri = it },
                    label = { Text(stringResource(R.string.scan_qr_uri_label)) },
                    placeholder = { Text("https://omamic.m4marvin.com/pair#v=1&...") },
                    singleLine = true,
                    textStyle = TextStyle(fontFamily = FontFamily.Monospace),
                    isError = rawUri.isNotBlank() && parsed == null,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(
                onClick = {
                    parsed?.let {
                        pair(
                            Computer(
                                name = it.name,
                                fingerprint = it.fingerprint,
                                endpoint = it.endpoint,
                                endpoints = listOf(it.endpoint),
                                version = protocolVersion().toString(),
                            )
                        )
                        dismiss()
                    }
                },
                enabled = parsed != null,
            ) {
                Text(stringResource(R.string.action_pair))
            }
        },
        dismissButton = {
            TextButton(onClick = dismiss) { Text(stringResource(R.string.action_cancel)) }
        },
    )
}

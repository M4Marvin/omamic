package audio.omamic

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import audio.omamic.native.Computer
import audio.omamic.native.Link
import audio.omamic.native.SavedComputer
import audio.omamic.native.SessionState

/**
 * The device card: the connection's whole story, one tappable card. Tapping opens the
 * quick-switch sheet; the card itself never carries a menu.
 */
@Composable
internal fun DeviceCard(
    computer: SavedComputer,
    ui: UiState,
    status: Snapshot,
    busy: Boolean,
    noWifi: Boolean,
    select: (SavedComputer) -> Unit,
    connect: () -> Unit,
    change: () -> Unit,
    forget: () -> Unit,
    pairAgain: (Computer) -> Unit,
    wifiSettings: () -> Unit = {},
) {
    val omamic = LocalOmamicColors.current
    val nearby = ui.nearby.firstOrNull { it.fingerprint == computer.fingerprint }
    val seen = nearby != null || ui.selectedOnUsb
    val connecting =
        status.state == SessionState.RECONNECTING ||
            (ui.session.pending && !status.connected && (!ui.quiet || seen))
    val onUsb = ui.selectedOnUsb || ui.link == Link.USB
    var sheet by remember { mutableStateOf(false) }
    var confirmForget by remember { mutableStateOf(false) }
    Card(
        onClick = { sheet = true },
        shape = RoundedCornerShape(14.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
        border = BorderStroke(1.dp, omamic.border),
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    computer.name,
                    Modifier.weight(1f),
                    style = MaterialTheme.typography.titleMedium,
                )
                Icon(
                    painterResource(R.drawable.ic_chevron_down),
                    contentDescription = null,
                    modifier = Modifier.size(20.dp),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            val (line, dotColor) =
                when {
                    // Wi-Fi off says so at once; it never pretends to connect or stay up.
                    noWifi && !onUsb ->
                        stringResource(R.string.status_no_wifi) to MaterialTheme.colorScheme.error
                    status.connected ->
                        stringResource(
                            if (onUsb) R.string.status_connected_usb else R.string.status_connected
                        ) to omamic.success
                    connecting ->
                        stringResource(R.string.status_connecting) to MaterialTheme.colorScheme.tertiary
                    status.revoked && !status.connected ->
                        stringResource(R.string.status_revoked) to MaterialTheme.colorScheme.error
                    status.inUse ->
                        stringResource(R.string.status_in_use, status.owner.orEmpty()) to
                            MaterialTheme.colorScheme.tertiary
                    nearby != null && ui.session.error != null ->
                        stringResource(R.string.status_not_answering) to omamic.warning
                    else -> stringResource(R.string.status_offline) to MaterialTheme.colorScheme.error
                }
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                StatusDot(dotColor, breathing = connecting)
                Text(line, style = MaterialTheme.typography.bodySmall, color = dotColor)
                // Telemetry only means something on a real connection; the
                // engine keeps a dead one alive for seconds after the radio dies.
                if (!(noWifi && !onUsb))
                    telemetry(status)?.let {
                    Text(
                        "·",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Text(
                        it,
                        style = OmamicMono.copy(fontSize = MaterialTheme.typography.bodySmall.fontSize),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            if (!status.connected && !connecting) {
                Text(
                    when {
                        status.revoked -> stringResource(R.string.hint_pair_again)
                        noWifi && !onUsb -> stringResource(R.string.hint_no_wifi)
                        nearby != null -> stringResource(R.string.hint_firewall)
                        else -> stringResource(R.string.hint_connects_by_itself, computer.name)
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Row(Modifier.padding(top = 4.dp)) {
                    if (status.revoked)
                        nearby?.let {
                            Button(onClick = { pairAgain(it) }, enabled = !busy) {
                                Text(stringResource(R.string.action_pair_again))
                            }
                        }
                    else if (noWifi && !onUsb)
                        Button(onClick = { wifiSettings() }) {
                            Text(stringResource(R.string.action_wifi_settings))
                        }
                    else
                        Button(onClick = connect, enabled = !busy) {
                            Text(stringResource(R.string.action_try_again))
                        }
                }
            }
        }
    }
    if (sheet)
        QuickSwitchSheet(
            ui,
            busy,
            select = select,
            change = change,
            forget = forget,
            dismiss = { sheet = false },
        )
    if (confirmForget)
        AlertDialog(
            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
            onDismissRequest = { confirmForget = false },
            title = { Text(stringResource(R.string.computer_forget_title, computer.name)) },
            text = { Text(stringResource(R.string.computer_forget_body)) },
            confirmButton = {
                TextButton(
                    onClick = {
                        confirmForget = false
                        forget()
                    }
                ) {
                    Text(
                        stringResource(R.string.action_forget),
                        color = MaterialTheme.colorScheme.error,
                    )
                }
            },
            dismissButton = {
                TextButton(onClick = { confirmForget = false }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
}

/** Every saved computer, the live one marked; tapping switches, the footer row adds. */
@Composable
private fun QuickSwitchSheet(
    ui: UiState,
    busy: Boolean,
    select: (SavedComputer) -> Unit,
    change: () -> Unit,
    forget: () -> Unit,
    dismiss: () -> Unit,
) {
    OmamicSheet(stringResource(R.string.screen_computers), dismiss) {
        ui.saved.forEach { computer ->
            val online =
                ui.nearby.any { it.fingerprint == computer.fingerprint } || ui.selectedOnUsb
            val active = computer.fingerprint == ui.selected
            var menu by remember { mutableStateOf(false) }
            Row(
                Modifier.fillMaxWidth()
                    .clickable(enabled = !busy) {
                        select(computer)
                        dismiss()
                    }
                    .padding(horizontal = 12.dp, vertical = 14.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                StatusDot(
                    if (online) LocalOmamicColors.current.success
                    else MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.38f),
                )
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(computer.name, style = MaterialTheme.typography.bodyLarge)
                    Text(
                        computer.endpoint,
                        style = OmamicMono,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (active)
                    Icon(
                        painterResource(R.drawable.ic_check),
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.secondary,
                    )
                Box {
                    IconButton(
                        onClick = { menu = true },
                        modifier =
                            Modifier.semantics {
                                contentDescription = computer.name + " " + computer.endpoint
                            },
                    ) {
                        Icon(
                            painterResource(R.drawable.ic_ellipsis),
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        DropdownMenuItem(
                            text = {
                                Text(
                                    stringResource(R.string.computer_forget),
                                    color = MaterialTheme.colorScheme.error,
                                )
                            },
                            enabled = !busy,
                            onClick = {
                                menu = false
                                forget()
                                dismiss()
                            },
                        )
                    }
                }
            }
        }
        HorizontalDivider(Modifier.padding(horizontal = 16.dp), thickness = 1.dp, color = LocalOmamicColors.current.border)
        Row(
            Modifier.fillMaxWidth()
                .clickable {
                    dismiss()
                    change()
                }
                .padding(horizontal = 20.dp, vertical = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                painterResource(R.drawable.ic_plus),
                contentDescription = null,
                tint = MaterialTheme.colorScheme.secondary,
            )
            Text(
                stringResource(R.string.computers_add),
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.secondary,
            )
        }
    }
}

/** The connection's machine voice: rtt, the live direction's rate, dropped packets. */
internal fun telemetry(status: Snapshot): String? {
    if (!status.connected) return null
    val audio = status.audio
    val rate =
        when {
            status.running(0) -> audio?.inputRate
            status.running(1) -> audio?.outputRate
            else -> listOfNotNull(audio?.inputRate, audio?.outputRate).firstOrNull { it > 0 }
        }
    val parts =
        buildList {
            status.status?.rttMs?.takeIf { it.isFinite() }?.let {
                add(String.format(java.util.Locale.ROOT, "%.0f", it) + " ms")
            }
            rate?.takeIf { it > 0 }?.let { add(sampleRate(it)) }
            status.status?.transportDrops?.let { add("$it drops") }
        }
    return parts.joinToString(" · ").ifEmpty { null }
}

private fun sampleRate(hertz: Int): String {
    val kilohertz =
        if (hertz % 1000 == 0) "${hertz / 1000}"
        else String.format(java.util.Locale.ROOT, "%.1f", hertz / 1000.0)
    return "$kilohertz kHz"
}

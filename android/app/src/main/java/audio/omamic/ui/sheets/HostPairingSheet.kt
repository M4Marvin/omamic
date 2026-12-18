package audio.omamic.ui.sheets

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import audio.omamic.Computer
import audio.omamic.NoteKind
import audio.omamic.R
import audio.omamic.SessionController
import audio.omamic.UiState
import audio.omamic.design.components.DangerButton
import audio.omamic.design.components.GroupedListContainer
import audio.omamic.design.components.GroupedListDivider
import audio.omamic.design.components.ListRow
import audio.omamic.design.components.OmamicBottomSheet
import audio.omamic.design.components.OmamicDialog
import audio.omamic.design.components.OmamicMark
import audio.omamic.design.components.PrimaryButton
import audio.omamic.design.components.SecondaryButton
import audio.omamic.design.components.SurfaceCard
import audio.omamic.design.components.TextInput
import audio.omamic.design.components.audio.performConfirmHaptic
import audio.omamic.design.components.focusRing
import audio.omamic.design.icons.OmamicIcons
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.TypeTokens
import audio.omamic.native.SavedDesktopView
import audio.omamic.native.defaultPort
import audio.omamic.native.manualEndpoint
import audio.omamic.native.protocolVersion
import audio.omamic.newer

@Composable
internal fun HostPairingSheet(
    visible: Boolean,
    ui: UiState,
    controller: SessionController,
    hapticsEnabled: Boolean,
    onDismiss: () -> Unit,
) {
    LaunchedEffect(visible) { if (visible) controller.refreshDiscovery() }
    val context = LocalContext.current
    val colors = LocalThemeColors.current
    val pairing = ui.pairingName != null
    var pendingForget by remember { mutableStateOf<SavedDesktopView?>(null) }
    var manualExpanded by rememberSaveable { mutableStateOf(false) }
    var manualHost by rememberSaveable { mutableStateOf("") }
    var manualPort by rememberSaveable { mutableStateOf(defaultPort().toString()) }
    val defaultName = stringResource(R.string.manual_name_default)
    val manualHostText = manualHost.trim()
    val manualPortText = manualPort.trim()
    val manualPortValid =
        manualPortText.isEmpty() || manualPortText.toIntOrNull()?.let { it in 1..65535 } == true
    val manualCombined =
        when {
            manualHostText.isEmpty() || !manualPortValid -> null
            manualPortText.isEmpty() -> manualHostText
            else -> "$manualHostText:$manualPortText"
        }
    val manualAddress = manualCombined?.let(::manualEndpoint)
    val manualHostError =
        if (manualHostText.isNotBlank() && manualPortValid && manualAddress == null) {
            stringResource(R.string.manual_host_error)
        } else {
            null
        }
    val manualPortError = if (!manualPortValid) stringResource(R.string.manual_port_error) else null
    val focusManager = LocalFocusManager.current
    val message = ui.message?.resolve(context)
    val messageTone = messageColor(ui.messageKind)
    OmamicBottomSheet(
        visible = visible,
        title =
            stringResource(
                if (pairing) R.string.pairing_sheet_title else R.string.hosts_sheet_title
            ),
        titleLeading = { OmamicMark(size = GeometryTokens.size.brandMarkSm) },
        onDismissRequest = onDismiss,
        content = {
            if (message != null && !pairing) {
                Text(text = message, style = TypeTokens.bodySmall, color = messageTone)
            }
            if (pairing) {
                PairingVerification(ui = ui, message = message, messageTone = messageTone)
            } else {
                val selected = ui.selected
                val connected = ui.connected
                val saved = ui.saved
                val nearby =
                    ui.nearby.filter { computer ->
                        saved.none { it.fingerprint == computer.fingerprint }
                    }
                val incompatible =
                    ui.incompatible.filter { computer ->
                        saved.none { it.fingerprint == computer.fingerprint }
                    }
                Text(
                    text = stringResource(R.string.hosts_trusted).uppercase(),
                    style = TypeTokens.monoMicro,
                    color = colors.fg.muted,
                )
                if (saved.isEmpty()) {
                    Text(
                        text = stringResource(R.string.hosts_trusted_empty),
                        style = TypeTokens.bodySmall,
                        color = colors.fg.secondary,
                    )
                } else {
                    GroupedListContainer {
                        saved.forEachIndexed { index, desktop ->
                            val isSelected = desktop.fingerprint == selected
                            val statusSubline =
                                stringResource(
                                    when {
                                        isSelected && connected -> R.string.hosts_connected
                                        isSelected -> R.string.hosts_connect
                                        else -> R.string.hosts_saved
                                    }
                                )
                            ListRow(
                                title = desktop.name,
                                subline = statusSubline,
                                doubleLine = true,
                                selected = isSelected,
                                onClick = {
                                    if (!isSelected || !connected) {
                                        if (!isSelected) controller.select(desktop)
                                        controller.connect()
                                    }
                                    onDismiss()
                                },
                                trailing = {
                                    IconAction(
                                        icon = OmamicIcons.X,
                                        contentDescription =
                                            stringResource(
                                                R.string.hosts_forget_desc,
                                                desktop.name,
                                            ),
                                        onClick = { pendingForget = desktop },
                                    )
                                },
                            )
                            if (index < saved.lastIndex) GroupedListDivider()
                        }
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = stringResource(R.string.nearby).uppercase(),
                        style = TypeTokens.monoMicro,
                        color = colors.fg.muted,
                    )
                    IconAction(
                        icon = OmamicIcons.ArrowClockwise,
                        contentDescription = stringResource(R.string.nearby_refresh_desc),
                        onClick = { controller.refreshDiscovery() },
                    )
                }
                if (nearby.isEmpty() && incompatible.isEmpty()) {
                    Text(
                        text =
                            stringResource(
                                if (ui.discovering) R.string.nearby_looking
                                else R.string.nearby_none
                            ),
                        style = TypeTokens.bodySmall,
                        color = colors.fg.secondary,
                    )
                }
                if (nearby.isNotEmpty() || incompatible.isNotEmpty()) {
                    GroupedListContainer {
                        var first = true
                        nearby.forEach { computer ->
                            if (!first) GroupedListDivider()
                            first = false
                            ListRow(
                                title = computer.name,
                                subline = stringResource(R.string.nearby_tap_to_pair),
                                doubleLine = true,
                                onClick = { controller.pair(computer) },
                                trailing = {
                                    Icon(
                                        imageVector = OmamicIcons.CaretRight,
                                        contentDescription = null,
                                        modifier = Modifier.size(GeometryTokens.size.iconSm),
                                        tint = colors.fg.muted,
                                    )
                                },
                            )
                        }
                        incompatible.forEach { computer ->
                            if (!first) GroupedListDivider()
                            first = false
                            ListRow(
                                title = computer.name,
                                subline =
                                    stringResource(
                                        if (computer.newer()) R.string.nearby_update_app
                                        else R.string.nearby_update_computer
                                    ),
                                enabled = false,
                            )
                        }
                    }
                }
                ManualPairEntry(
                    expanded = manualExpanded,
                    onToggle = { manualExpanded = !manualExpanded },
                    host = manualHost,
                    onHostChange = { manualHost = it.take(64) },
                    port = manualPort,
                    onPortChange = { manualPort = it.take(5) },
                    hostError = manualHostError,
                    portError = manualPortError,
                )
            }
        },
        actions =
            if (pairing) {
                {
                    val view = LocalView.current
                    PrimaryButton(
                        text = stringResource(R.string.action_trust_pair),
                        onClick = {
                            if (ui.pairingConfirm) {
                                if (hapticsEnabled) view.performConfirmHaptic()
                                controller.confirmPair()
                            }
                        },
                        enabled = ui.pairingConfirm,
                    )
                    DangerButton(
                        text = stringResource(R.string.action_reject),
                        onClick = { controller.cancelPair() },
                    )
                }
            } else if (manualExpanded) {
                {
                    PrimaryButton(
                        text = stringResource(R.string.manual_pair),
                        onClick = {
                            manualAddress?.let { address ->
                                focusManager.clearFocus()
                                controller.pair(
                                    Computer(
                                        name = defaultName,
                                        fingerprint = "",
                                        endpoint = address,
                                        endpoints = listOf(address),
                                        version = protocolVersion().toString(),
                                    )
                                )
                            }
                        },
                        enabled = manualAddress != null,
                    )
                }
            } else {
                null
            },
    )
    val forgetTarget = pendingForget
    if (forgetTarget != null) {
        OmamicDialog(
            visible = true,
            title = stringResource(R.string.hosts_forget_title, forgetTarget.name),
            onDismissRequest = { pendingForget = null },
            content = {
                Text(
                    text = stringResource(R.string.hosts_forget_body),
                    style = TypeTokens.body,
                    color = colors.fg.secondary,
                )
            },
            actions = {
                SecondaryButton(
                    text = stringResource(R.string.action_cancel),
                    onClick = { pendingForget = null },
                    fillWidth = false,
                )
                DangerButton(
                    text = stringResource(R.string.action_forget),
                    onClick = {
                        pendingForget = null
                        controller.forget(forgetTarget.fingerprint)
                    },
                    destructiveConfirm = true,
                    fillWidth = false,
                )
            },
        )
    }
}

@Composable
private fun PairingVerification(ui: UiState, message: String?, messageTone: Color) {
    val colors = LocalThemeColors.current
    val name = ui.pairingName ?: ""
    val code = ui.pairingCode
    Column(
        modifier = Modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
    ) {
        Text(
            text = stringResource(R.string.pairing_with, name),
            style = TypeTokens.bodySmall,
            color = colors.fg.secondary,
            textAlign = TextAlign.Center,
        )
        if (code != null) {
            SurfaceCard(
                modifier = Modifier.fillMaxWidth(),
                cornerRadius = GeometryTokens.radius.lg,
                contentPadding = PaddingValues(GeometryTokens.space.step4),
            ) {
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
                ) {
                    Text(
                        text =
                            stringResource(
                                if (ui.pairingConfirm) R.string.pairing_confirm_if_showed
                                else R.string.pairing_allow_if_shows
                            ),
                        style = TypeTokens.bodySmall,
                        color = colors.fg.secondary,
                        textAlign = TextAlign.Center,
                    )
                    Text(
                        text = formatPairingCode(code),
                        style = TypeTokens.monoMetric,
                        color = colors.fg.primary,
                        textAlign = TextAlign.Center,
                    )
                    Text(
                        text = stringResource(R.string.pairing_codes_differ),
                        style = TypeTokens.bodySmall,
                        color = colors.status.warning,
                        textAlign = TextAlign.Center,
                    )
                }
            }
        } else {
            Text(
                text =
                    stringResource(
                        if (ui.pairingComputer == null) R.string.pairing_waiting
                        else R.string.pairing_waiting_final
                    ),
                style = TypeTokens.body,
                color = colors.fg.secondary,
                textAlign = TextAlign.Center,
            )
        }
        if (message != null) {
            Text(
                text = message,
                style = TypeTokens.bodySmall,
                color = messageTone,
                textAlign = TextAlign.Center,
            )
        }
    }
}

@Composable
private fun ManualPairEntry(
    expanded: Boolean,
    onToggle: () -> Unit,
    host: String,
    onHostChange: (String) -> Unit,
    port: String,
    onPortChange: (String) -> Unit,
    hostError: String?,
    portError: String?,
) {
    val colors = LocalThemeColors.current
    ListRow(
        title = stringResource(if (expanded) R.string.manual_collapse else R.string.manual_expand),
        standalone = true,
        onClick = onToggle,
        trailing = {
            Icon(
                imageVector = if (expanded) OmamicIcons.CaretUp else OmamicIcons.CaretDown,
                contentDescription = null,
                modifier = Modifier.size(GeometryTokens.size.iconSm),
                tint = colors.fg.secondary,
            )
        },
    )
    if (expanded) {
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
        ) {
            Text(
                text = stringResource(R.string.manual_host_body),
                style = TypeTokens.bodySmall,
                color = colors.fg.secondary,
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                verticalAlignment = Alignment.Top,
            ) {
                TextInput(
                    value = host,
                    onValueChange = onHostChange,
                    label = stringResource(R.string.manual_host_label),
                    modifier = Modifier.weight(0.68f),
                    placeholder = stringResource(R.string.manual_host_placeholder),
                    error = hostError,
                    mono = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                )
                TextInput(
                    value = port,
                    onValueChange = onPortChange,
                    label = stringResource(R.string.manual_port_label),
                    modifier = Modifier.weight(0.32f),
                    error = portError,
                    mono = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                )
            }
        }
    }
}

@Composable
private fun IconAction(icon: ImageVector, contentDescription: String, onClick: () -> Unit) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val focused by source.collectIsFocusedAsState()
    Box(
        modifier =
            Modifier.size(GeometryTokens.size.hitMin)
                .focusRing(focused, GeometryTokens.radius.full, colors.state.focusRing)
                .clip(CircleShape)
                .clickable(
                    interactionSource = source,
                    indication = null,
                    role = Role.Button,
                    onClick = onClick,
                )
                .semantics { this.contentDescription = contentDescription },
        contentAlignment = Alignment.Center,
    ) {
        if (pressed) {
            Box(Modifier.matchParentSize().background(colors.state.pressed))
        }
        Icon(
            imageVector = icon,
            contentDescription = null,
            modifier = Modifier.size(GeometryTokens.size.iconMd),
            tint = colors.fg.primary,
        )
    }
}

internal fun formatPairingCode(code: String): String {
    val digits = code.filter(Char::isDigit)
    return if (digits.length == 6) "${digits.take(3)} · ${digits.drop(3)}" else code
}

@Composable
private fun messageColor(kind: NoteKind?): Color {
    val colors = LocalThemeColors.current
    return when (kind) {
        NoteKind.PAIRING_FAILED,
        NoteKind.COMPUTER_FORGET_FAILED,
        NoteKind.COMPUTER_SELECT_FAILED,
        NoteKind.ERROR_TEXT -> colors.status.danger
        NoteKind.LOCAL_NETWORK_NEEDED,
        NoteKind.DISCOVERY_UNAVAILABLE,
        NoteKind.DISCOVERY_FAILED,
        NoteKind.ADDRESS_TIMED_OUT,
        NoteKind.ADDRESS_FAILED,
        NoteKind.ADDRESS_UNAVAILABLE,
        NoteKind.ADDRESS_UNAVAILABLE_CODE,
        NoteKind.PERMISSION_DENIED -> colors.status.warning
        else -> colors.fg.secondary
    }
}

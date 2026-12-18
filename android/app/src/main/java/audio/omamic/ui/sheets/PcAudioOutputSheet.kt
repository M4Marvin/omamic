package audio.omamic.ui.sheets

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import audio.omamic.R
import audio.omamic.SessionController
import audio.omamic.UiState
import audio.omamic.design.components.GroupedListContainer
import audio.omamic.design.components.GroupedListDivider
import audio.omamic.design.components.ListRow
import audio.omamic.design.components.OmamicBottomSheet
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.TypeTokens
import audio.omamic.failureText
import audio.omamic.native.Failure
import audio.omamic.native.Link
import audio.omamic.native.Route

@Composable
internal fun PcAudioOutputSheet(
    visible: Boolean,
    ui: UiState,
    controller: SessionController,
    onDismiss: () -> Unit,
) {
    LaunchedEffect(visible) { if (visible) controller.refreshRoutes() }
    val colors = LocalThemeColors.current
    val context = LocalContext.current
    val routes = ui.snapshot?.desktopRoutes
    val routeFailure = ui.listeningError ?: (ui.error as? Failure.AudioUnavailable)
    val routeFailureText =
        routeFailure?.let { failure ->
            val direction = if (ui.listeningError != null) 1 else null
            failureText(failure, direction, ui.desktop, routes?.platform).resolve(context)
        }
    OmamicBottomSheet(
        visible = visible,
        title = stringResource(R.string.pc_audio_output_title),
        onDismissRequest = onDismiss,
        content = {
            if (routeFailureText != null) {
                Box(
                    modifier =
                        Modifier.fillMaxWidth()
                            .clip(RoundedCornerShape(GeometryTokens.radius.sm))
                            .background(colors.status.warningSubtle)
                            .padding(GeometryTokens.space.step3)
                ) {
                    Text(
                        text = routeFailureText,
                        style = TypeTokens.bodySmall,
                        color = colors.status.warning,
                    )
                }
            }
            Text(
                text = stringResource(R.string.route_output_section).uppercase(),
                style = TypeTokens.monoMicro,
                color = colors.fg.muted,
            )
            if (routes == null) {
                Text(
                    text = stringResource(R.string.route_output_unavailable),
                    style = TypeTokens.bodySmall,
                    color = colors.fg.secondary,
                )
            } else {
                val effective = routes.effectiveRoute
                val resolved = routes.resolved
                val routeEnabled = ui.connected && !ui.audioPending
                GroupedListContainer {
                    ListRow(
                        title = stringResource(R.string.route_output_default),
                        subline = stringResource(R.string.route_output_default_description),
                        doubleLine = true,
                        selected = effective == null,
                        enabled = routeEnabled,
                        onClick = {
                            controller.route(Route.Mirror(null))
                            controller.refreshRoutes()
                        },
                    )
                    routes.endpoints.forEach { endpoint ->
                        GroupedListDivider()
                        ListRow(
                            title = endpoint.label.ifBlank { endpoint.name },
                            subline =
                                if (endpoint.name == effective && endpoint.name != resolved)
                                    stringResource(R.string.route_output_waiting)
                                else endpoint.name,
                            doubleLine = true,
                            selected = effective == endpoint.name,
                            enabled = routeEnabled,
                            sublineMono = true,
                            onClick = {
                                controller.route(Route.Mirror(endpoint.name))
                                controller.refreshRoutes()
                            },
                        )
                    }
                }
            }
            Text(
                text = stringResource(R.string.route_link_section).uppercase(),
                style = TypeTokens.monoMicro,
                color = colors.fg.muted,
            )
            val linkLabel =
                when {
                    ui.link == Link.WIFI -> stringResource(R.string.route_link_wifi)
                    ui.link == Link.USB || ui.link == Link.TETHERED || ui.selectedOnUsb ->
                        stringResource(R.string.route_link_usb)
                    else -> stringResource(R.string.route_link_none)
                }
            val endpointLabel = ui.endpoint ?: stringResource(R.string.route_link_unknown)
            Box(
                modifier =
                    Modifier.fillMaxWidth()
                        .clip(RoundedCornerShape(GeometryTokens.radius.sm))
                        .background(colors.bg.surfaceSubtle)
                        .padding(GeometryTokens.space.step3)
            ) {
                Text(
                    text = "$linkLabel · $endpointLabel",
                    style = TypeTokens.monoLabel,
                    color = colors.fg.secondary,
                )
            }
        },
    )
}

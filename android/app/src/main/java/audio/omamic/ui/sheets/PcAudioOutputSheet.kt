package audio.omamic.ui.sheets

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import audio.omamic.R
import audio.omamic.SessionController
import audio.omamic.UiState
import audio.omamic.design.components.GroupedListContainer
import audio.omamic.design.components.GroupedListDivider
import audio.omamic.design.components.ListRow
import audio.omamic.design.components.OmamicBottomSheet
import audio.omamic.design.components.StatusPill
import audio.omamic.design.components.StatusPillTone
import audio.omamic.design.components.SurfaceCard
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.TypeTokens
import audio.omamic.failureText
import audio.omamic.native.Failure
import audio.omamic.native.Route

private const val DIRECTION_PLAYBACK = 1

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
            val direction = if (ui.listeningError != null) DIRECTION_PLAYBACK else null
            failureText(failure, direction, ui.desktop, routes?.platform).resolve(context)
        }
    OmamicBottomSheet(
        visible = visible,
        title = stringResource(R.string.pc_audio_output_title),
        onDismissRequest = onDismiss,
        content = {
            if (routeFailureText != null) {
                SurfaceCard(
                    modifier = Modifier.fillMaxWidth(),
                    cornerRadius = GeometryTokens.radius.sm,
                    contentPadding = PaddingValues(GeometryTokens.space.step3),
                    containerColor = colors.status.warningSubtle,
                    borderColor = colors.status.warning,
                ) {
                    Text(
                        text = routeFailureText,
                        style = TypeTokens.bodySmall,
                        color = colors.status.warning,
                    )
                }
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = stringResource(R.string.route_output_section).uppercase(),
                    style = TypeTokens.monoMicro,
                    color = colors.fg.muted,
                )
                if (ui.audioPending) {
                    StatusPill(
                        label = stringResource(R.string.pc_audio_updating),
                        tone = StatusPillTone.WARNING,
                        showDot = true,
                    )
                }
            }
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
                        val waiting = endpoint.name == effective && endpoint.name != resolved
                        ListRow(
                            title = endpoint.label.ifBlank { endpoint.name },
                            subline =
                                if (waiting) stringResource(R.string.route_output_waiting)
                                else null,
                            doubleLine = waiting,
                            selected = effective == endpoint.name,
                            enabled = routeEnabled,
                            onClick = {
                                controller.route(Route.Mirror(endpoint.name))
                                controller.refreshRoutes()
                            },
                        )
                    }
                }
            }
        },
    )
}

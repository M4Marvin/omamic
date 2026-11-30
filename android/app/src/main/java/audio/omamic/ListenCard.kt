package audio.omamic

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import audio.omamic.native.DesktopRoutes
import audio.omamic.native.Route
import audio.omamic.native.Settings

/**
 * The monitor direction: a quiet card that grows its volume and source controls while
 * it is on. When the connection is gone, the card dims and its controls sleep.
 */
@Composable
internal fun ListenCard(
    settings: Settings,
    status: Snapshot,
    busy: Boolean,
    available: Boolean,
    start: (Settings) -> Unit,
    edit: (Settings) -> Unit,
    apply: () -> Unit,
    route: (ULong, Route) -> Unit,
    refreshRoutes: () -> Unit,
    showToast: (String) -> Unit = {},
) {
    val colors = MaterialTheme.colorScheme
    val omamic = LocalOmamicColors.current
    val takeover = status.generation.takeIf { status.inUse }
    val on = settings.playback
    val title = stringResource(R.string.monitor)
    val subtitle = stringResource(R.string.monitor_description)
    val listeningVolume = stringResource(R.string.volume_listening)
    Surface(
        Modifier.fillMaxWidth()
            .then(if (available) Modifier else Modifier.alpha(0.38f)),
        shape = RoundedCornerShape(14.dp),
        color = colors.surfaceContainer,
        border =
            BorderStroke(
                1.dp,
                if (on) colors.secondary.copy(alpha = 0.35f) else omamic.border,
            ),
    ) {
        Column {
            Row(
                Modifier.fillMaxWidth()
                    .toggleable(
                        value = on,
                        enabled = !busy && available,
                        role = Role.Switch,
                        onValueChange = { next ->
                            start(
                                settings.copy(
                                    playback = next,
                                    input = 0,
                                    output = 0,
                                    takeover = takeover,
                                )
                            )
                        },
                    )
                    .semantics { contentDescription = title }
                    .padding(horizontal = 16.dp, vertical = 14.dp),
                horizontalArrangement = Arrangement.spacedBy(16.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    painterResource(R.drawable.ic_headphones),
                    contentDescription = null,
                    tint = if (on) colors.secondary else colors.onSurfaceVariant,
                )
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(title, style = MaterialTheme.typography.titleMedium)
                    Text(
                        subtitle,
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.onSurfaceVariant,
                    )
                }
                Switch(
                    checked = on,
                    onCheckedChange = null,
                    enabled = !busy && available,
                )
            }
            AnimatedVisibility(
                visible = on && available,
                enter =
                    fadeIn(tween(250, easing = FastOutSlowInEasing)) +
                        expandVertically(
                            expandFrom = Alignment.Top,
                            animationSpec = tween(250, easing = FastOutSlowInEasing),
                        ),
                exit =
                    fadeOut(tween(250, easing = FastOutSlowInEasing)) +
                        shrinkVertically(
                            shrinkTowards = Alignment.Top,
                            animationSpec = tween(250, easing = FastOutSlowInEasing),
                        ),
            ) {
                Column {
                    Column(Modifier.padding(horizontal = 16.dp)) {
                        Row(Modifier.fillMaxWidth()) {
                            Text(
                                stringResource(R.string.volume),
                                Modifier.weight(1f),
                                style = MaterialTheme.typography.bodyLarge,
                            )
                            Text(
                                stringResource(
                                    R.string.volume_percent,
                                    (settings.playbackGain * 100).toInt(),
                                ),
                                style = OmamicMono,
                                color = colors.onSurfaceVariant,
                            )
                        }
                        OmamicSlider(
                            value = settings.playbackGain,
                            onValueChange = { edit(settings.copy(playbackGain = it)) },
                            valueRange = 0f..2f,
                            enabled = !busy && !status.inUse,
                            center = 1f,
                            contentDescription = listeningVolume,
                            onFinished = apply,
                        )
                        // The boost note only exists while the volume actually boosts.
                        if (settings.playbackGain > 1f)
                            Text(
                                stringResource(R.string.volume_boost_hint),
                                style = MaterialTheme.typography.bodySmall,
                                color = colors.onSurfaceVariant,
                            )
                    }
                    HorizontalDivider(
                        Modifier.padding(horizontal = 16.dp, vertical = 6.dp),
                        thickness = 1.dp,
                        color = omamic.border,
                    )
                    ComputerOutput(
                        status.routes,
                        enabled = !busy && status.connected && !status.inUse,
                        route = route,
                        refresh = refreshRoutes,
                    )
                }
            }
            val directionError = status.error(1)?.takeIf { it.kind != FailureKind.HIDDEN }
            val directionToast =
                directionError?.takeIf { it.kind == FailureKind.TOAST }?.text?.resolve()
            LaunchedEffect(directionToast) { directionToast?.let(showToast) }
            directionError
                ?.takeIf { it.kind != FailureKind.TOAST }
                ?.let { surface ->
                    Box(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
                        Notice(surface.text.resolve(), error = surface.kind == FailureKind.BANNER)
                    }
                }
        }
    }
}

@Composable
private fun ComputerOutput(
    routes: DesktopRoutes?,
    enabled: Boolean,
    route: (ULong, Route) -> Unit,
    refresh: () -> Unit,
) {
    var outputs by remember { mutableStateOf(false) }
    SettingRow(
        stringResource(R.string.sound_from),
        routes?.let { routeDescription(it.effective, it) } ?: stringResource(R.string.unavailable),
        enabled = enabled && routes != null,
        onClick = {
            refresh()
            outputs = true
        },
    )
    if (outputs && routes != null) {
        val mirror = routes.effective as? Route.Mirror
        fun choose(name: String?) {
            route(routes.revision, Route.Mirror(name))
            outputs = false
        }
        AudioChoiceSheet(stringResource(R.string.output_sheet_title), dismiss = { outputs = false }) {
            AudioChoiceRow(
                stringResource(R.string.output_default),
                selected = mirror != null && mirror.name == null,
                enabled = enabled,
                description = stringResource(R.string.output_default_description),
            ) {
                choose(null)
            }
            routes.endpoints.forEach { endpoint ->
                val (clean, id) = formatSinkName(endpoint.label)
                val chosen = mirror?.name == endpoint.name
                AudioChoiceRow(
                    clean,
                    selected = chosen,
                    enabled = enabled,
                    monoDescription = id,
                    description =
                        stringResource(R.string.output_waiting).takeIf {
                            chosen && routes.resolved != endpoint.name
                        },
                ) {
                    choose(endpoint.name)
                }
            }
        }
    }
}

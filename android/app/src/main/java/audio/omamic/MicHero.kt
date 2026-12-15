package audio.omamic

import android.os.SystemClock
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlin.math.max
import kotlinx.coroutines.delay

/**
 * The centerpiece: the hero orb is the only primary mic control. Its state is the interface — idle,
 * live (pulsing with the input level), muted, or waiting for a connection it cannot start.
 */
@Composable
internal fun MicHero(
    settings: Settings,
    status: Snapshot,
    busy: Boolean,
    host: String,
    available: Boolean,
    noWifi: Boolean,
    start: (Settings) -> Unit,
    level: () -> Float?,
) {
    val omamic = LocalOmamicColors.current
    val haptics = LocalHapticFeedback.current
    val running = status.running(0)
    // The mute is a request: it applies while the mic direction is on, even before
    // its stream runs (the computer may be offline).
    val muted = settings.mic && settings.muted
    val live = settings.mic && running && !settings.muted
    val inUse = status.inUse && !running
    // A refused mic is a question answered, not one still in flight: show
    // the orb at rest and let the banner explain, instead of "Connecting…".
    val refused =
        settings.mic &&
            !running &&
            !inUse &&
            (status.error(0)?.takeIf { it.kind != FailureKind.HIDDEN } != null)
    val pending = settings.mic && !running && !inUse && !refused
    val takeover = status.generation.takeIf { status.inUse }
    val waiting = !available
    var takeOver by remember { mutableStateOf(false) }
    Column(
        Modifier.fillMaxWidth().then(if (waiting) Modifier.alpha(0.38f) else Modifier),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        val state =
            when {
                muted -> OrbState.MUTED
                live -> OrbState.LIVE
                inUse -> OrbState.IN_USE
                pending -> OrbState.PENDING
                else -> OrbState.OFF
            }
        HeroOrb(
            state = state,
            busy = busy,
            waiting = waiting,
            level = if (live) rememberLiveLevel(level) else null,
            description =
                "Microphone: " +
                    when (state) {
                        OrbState.MUTED -> "muted, tap to unmute"
                        OrbState.LIVE -> "live, tap to mute"
                        OrbState.PENDING -> "connecting"
                        else -> "off, tap to start"
                    },
            onToggle = {
                if (!waiting) {
                    haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                    if (status.inUse && !running) takeOver = true
                    else if (state == OrbState.OFF)
                        start(
                            settings.copy(
                                mic = true,
                                muted = false,
                                input = 0,
                                output = 0,
                                takeover = takeover,
                            )
                        )
                    else if (state == OrbState.LIVE || state == OrbState.MUTED)
                        start(settings.copy(muted = !settings.muted))
                    else
                        start(
                            settings.copy(
                                mic = false,
                                muted = false,
                                input = 0,
                                output = 0,
                                takeover = null,
                            )
                        )
                }
            },
        )
        OrbStatusLine(state, waiting, noWifi, running, muted, live, host)
        // Stop mic: a quiet, out-of-the-way way to end the stream cleanly.
        if (settings.mic && takeover == null && available) {
            TextButton(
                onClick = {
                    start(
                        settings.copy(
                            mic = false,
                            muted = false,
                            input = 0,
                            output = 0,
                            takeover = null,
                        )
                    )
                },
                modifier = Modifier.semantics { contentDescription = "Stop microphone" },
            ) {
                Text(
                    stringResource(R.string.mic_stop),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
    if (takeOver)
        AlertDialog(
            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
            onDismissRequest = { takeOver = false },
            title = { Text(stringResource(R.string.take_over_title)) },
            text = {
                Text(
                    status.owner?.let { stringResource(R.string.failure_in_use_owner, it) }
                        ?: stringResource(R.string.failure_in_use_another_phone)
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        takeOver = false
                        start(
                            settings.copy(
                                mic = !settings.mic,
                                muted = false,
                                input = 0,
                                output = 0,
                                takeover = takeover,
                            )
                        )
                    }
                ) {
                    Text(stringResource(R.string.take_over_confirm))
                }
            },
            dismissButton = {
                TextButton(onClick = { takeOver = false }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
}

/** The word under the orb. Only this composable recomposes as the clock ticks. */
@Composable
private fun OrbStatusLine(
    state: OrbState,
    waiting: Boolean,
    noWifi: Boolean,
    running: Boolean,
    muted: Boolean,
    live: Boolean,
    host: String,
) {
    val colors = MaterialTheme.colorScheme
    val omamic = LocalOmamicColors.current
    val monoSize = MaterialTheme.typography.bodySmall.fontSize
    val mono =
        MaterialTheme.typography.bodyMedium.copy(
            fontSize = monoSize,
            fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace,
        )
    when {
        waiting ->
            Text(
                stringResource(
                    if (noWifi) R.string.mic_connect_wifi else R.string.mic_waiting,
                    host,
                ),
                style = MaterialTheme.typography.bodySmall,
                color = colors.onSurfaceVariant,
            )
        muted ->
            Text(
                stringResource(R.string.mic_muted_tap_unmute),
                style = mono,
                color = omamic.warning,
            )
        live ->
            Text(
                "● LIVE" + if (running) " · ${clock(rememberElapsed(running).value)}" else "",
                style = mono,
                color = colors.secondary,
            )
        state == OrbState.PENDING ->
            Text(
                stringResource(R.string.status_connecting),
                style = MaterialTheme.typography.bodySmall,
                color = colors.tertiary,
            )
        else ->
            Text(
                stringResource(R.string.mic_start),
                style = MaterialTheme.typography.bodySmall,
                color = colors.onSurfaceVariant,
            )
    }
}

/** Seconds since the microphone went live, ticking once a second; zero while it is not. */
@Composable
private fun rememberElapsed(active: Boolean): State<Long> {
    val seconds = remember { mutableLongStateOf(0L) }
    LaunchedEffect(active) {
        if (!active) {
            seconds.longValue = 0L
            return@LaunchedEffect
        }
        val start = SystemClock.elapsedRealtime()
        while (true) {
            seconds.longValue = (SystemClock.elapsedRealtime() - start) / 1000
            delay(1000 - (SystemClock.elapsedRealtime() - start) % 1000)
        }
    }
    return seconds
}

private fun clock(seconds: Long): String =
    String.format(java.util.Locale.ROOT, "%02d:%02d", seconds / 60, seconds % 60)

/** The raw input level, rising at once and falling over half a second, updated every frame. */
@Composable
internal fun rememberLiveLevel(read: () -> Float?): State<Float> {
    val shown = remember { mutableFloatStateOf(0f) }
    LaunchedEffect(read) {
        var last = 0L
        while (true) {
            withFrameNanos { now ->
                val raw = (read() ?: 0f).coerceIn(0f, 1f)
                val seconds = if (last == 0L) 0f else (now - last) / 1e9f
                last = now
                shown.floatValue = max(raw, shown.floatValue - seconds / 0.5f)
            }
        }
    }
    return shown
}

/** What the hero orb is telling the truth about right now. */
internal enum class OrbState {
    OFF,
    PENDING,
    LIVE,
    MUTED,
    IN_USE,
}

/** The 168 dp orb: the single mic control. All motion lives in the draw phase. */
@Composable
private fun HeroOrb(
    state: OrbState,
    busy: Boolean,
    waiting: Boolean,
    level: State<Float>?,
    description: String,
    onToggle: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val omamic = LocalOmamicColors.current
    val enabled = !waiting && !busy
    Surface(
        modifier =
            Modifier.size(168.dp)
                .clickable(enabled = enabled, role = Role.Button, onClick = onToggle)
                .semantics { contentDescription = description },
        shape = CircleShape,
        color = omamic.elevated,
    ) {
        Canvas(Modifier.size(168.dp)) {
            val r = size.minDimension / 2f
            val center = Offset(r, r)
            // The live pulse: a mauve ring that grows and fades with the input level,
            // so audio flowing is something the eye can confirm. Read in the draw
            // phase only — the composition never learns about the level.
            if (state == OrbState.LIVE && level != null) {
                val lv = level.value
                if (lv > 0.01f) {
                    drawCircle(
                        color = colors.secondary.copy(alpha = 0.55f * (1f - lv) + 0.1f),
                        radius = r * (1.02f + 0.16f * lv),
                        center = center,
                        style = Stroke(width = 2.dp.toPx(), cap = StrokeCap.Round),
                    )
                }
            }
            val ringColor =
                when (state) {
                    OrbState.OFF -> omamic.border
                    OrbState.PENDING -> colors.tertiary
                    OrbState.LIVE -> colors.secondary
                    OrbState.MUTED -> omamic.warning
                    OrbState.IN_USE -> colors.tertiary
                }
            val width = 2.dp.toPx()
            drawCircle(
                color = ringColor,
                radius = r - width / 2,
                center = center,
                style =
                    Stroke(
                        width = width,
                        cap = StrokeCap.Round,
                        pathEffect =
                            if (state == OrbState.MUTED)
                                PathEffect.dashPathEffect(floatArrayOf(8.dp.toPx(), 6.dp.toPx()))
                            else null,
                    ),
            )
            // The mic glyph, drawn on the icon's own 24 grid: capsule, cradle, stem, base.
            val g = r / 24f
            fun u(v: Float) = center.x + (v - 12f) * g
            fun v(y: Float) = center.y + (y - 12f) * g
            val glyphColor =
                when (state) {
                    OrbState.LIVE -> colors.secondary
                    OrbState.MUTED -> omamic.warning
                    else -> colors.onSurface
                }
            val glyphAlpha = if (busy || state == OrbState.PENDING) 0.38f else 1f
            val glyph = glyphColor.copy(alpha = glyphAlpha)
            val stroke = Stroke(1.5f * g, cap = StrokeCap.Round)
            drawRoundRect(
                color = glyph,
                topLeft = Offset(u(9f), v(2f)),
                size = Size(6f * g, 11f * g),
                cornerRadius = CornerRadius(3f * g),
                style = stroke,
            )
            drawArc(
                color = glyph,
                startAngle = 0f,
                sweepAngle = 180f,
                useCenter = false,
                topLeft = Offset(u(5f), v(4f)),
                size = Size(14f * g, 14f * g),
                style = stroke,
            )
            drawLine(
                glyph,
                Offset(u(12f), v(18f)),
                Offset(u(12f), v(22f)),
                stroke.width,
                StrokeCap.Round,
            )
            drawLine(
                glyph,
                Offset(u(9f), v(22f)),
                Offset(u(15f), v(22f)),
                stroke.width,
                StrokeCap.Round,
            )
            if (state == OrbState.MUTED)
                drawLine(
                    omamic.warning.copy(alpha = glyphAlpha),
                    Offset(u(7.5f), v(3.5f)),
                    Offset(u(16.5f), v(12.5f)),
                    stroke.width,
                    StrokeCap.Round,
                )
        }
    }
}

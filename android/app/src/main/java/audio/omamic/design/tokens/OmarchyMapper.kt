package audio.omamic.design.tokens

import androidx.compose.ui.graphics.Color
import audio.omamic.design.themes.omarchy.OmarchyPalette
import kotlin.math.pow

/** Deterministic colors.toml -> semantic ThemeColors mapper plus sRGB color helpers. */
object OmarchyMapper {
    fun map(palette: OmarchyPalette): ThemeColors {
        val mode =
            when (palette.mode.lowercase()) {
                "dark" -> ThemeMode.DARK
                "light" -> ThemeMode.LIGHT
                else -> error("Unknown Omarchy mode: ${palette.mode}")
            }

        val background = parseHex(palette.background)
        val darkBackground = parseHex(palette.darkBackground)
        val darkerBackground = parseHex(palette.darkerBackground)
        val lighterBackground = parseHex(palette.lighterBackground)
        val foreground = parseHex(palette.foreground)
        val darkForeground = parseHex(palette.darkForeground)
        val lightForeground = parseHex(palette.lightForeground)
        val brightForeground = parseHex(palette.brightForeground)
        val mutedRaw = parseHex(palette.muted)
        val accentRaw = parseHex(palette.accent)
        val green = parseHex(palette.green)
        val yellow = parseHex(palette.yellow)
        val orange = palette.orange?.let(::parseHex)
        val red = parseHex(palette.red)
        val brightRed = parseHex(palette.brightRed)
        val brightGreen = parseHex(palette.brightGreen)
        val brightYellow = parseHex(palette.brightYellow)

        val canvas = background
        val surfacePreferred =
            if (mode == ThemeMode.DARK) lighterBackground else mix(background, Color.White, 0.60f)
        val surfaceFallbackStep = if (mode == ThemeMode.DARK) 0.06f else 0.04f
        val surface =
            if (surfacePreferred == canvas) mix(background, foreground, surfaceFallbackStep)
            else surfacePreferred
        val surfaceElevated =
            if (mode == ThemeMode.DARK) mix(lighterBackground, foreground, 0.08f) else Color.White
        val surfaceSubtle =
            if (mode == ThemeMode.DARK) darkBackground else mix(background, foreground, 0.06f)

        val foregroundBackgrounds = listOf(canvas, surface)
        val primary =
            pickPreferred(
                listOf(foreground, lightForeground, brightForeground),
                foregroundBackgrounds,
                preferred = 7.0,
                minimum = 4.5,
            )
        val secondary = ensureContrast(darkForeground, foregroundBackgrounds, minimum = 4.5)
        val muted = ensureContrast(mutedRaw, foregroundBackgrounds, minimum = 3.0)

        val borderSubtle = mix(background, foreground, 0.12f)
        val borderDefault = mix(background, foreground, 0.22f)
        val borderStrong = mix(background, foreground, 0.38f)

        val monochrome = accentRaw.red == accentRaw.green && accentRaw.green == accentRaw.blue
        val accentPrimary = if (monochrome) foreground else accentRaw
        val onPrimary = bestContrast(accentPrimary, listOf(darkerBackground, brightForeground), 4.5)
        val accentSubtle = mix(surface, accentPrimary, 0.16f)
        val onSubtle =
            when {
                contrastRatio(primary, accentSubtle) >= 4.5 -> primary
                contrastRatio(accentPrimary, accentSubtle) >= 4.5 -> accentPrimary
                else -> ensureContrast(primary, listOf(accentSubtle), 4.5)
            }

        val (positive, positiveSubtle) = statusPair(listOf(green, brightGreen), surface)
        val (warning, warningSubtle) =
            statusPair(listOfNotNull(orange, yellow, brightYellow), surface)
        val (danger, dangerSubtle) = statusPair(listOf(red, brightRed), surface)
        val onDanger = bestContrast(danger, listOf(darkerBackground, brightForeground), 4.5)

        val focusRing =
            if (contrastRatio(accentPrimary, canvas) >= 3.0) accentPrimary else borderStrong

        return ThemeColors(
            mode = mode,
            bg =
                BackgroundTokens(
                    canvas = canvas,
                    surface = surface,
                    surfaceElevated = surfaceElevated,
                    surfaceSubtle = surfaceSubtle,
                ),
            fg = ForegroundTokens(primary = primary, secondary = secondary, muted = muted),
            border =
                BorderTokens(subtle = borderSubtle, default = borderDefault, strong = borderStrong),
            accent =
                AccentTokens(
                    primary = accentPrimary,
                    onPrimary = onPrimary,
                    subtle = accentSubtle,
                    onSubtle = onSubtle,
                ),
            status =
                StatusTokens(
                    positive = positive,
                    positiveSubtle = positiveSubtle,
                    warning = warning,
                    warningSubtle = warningSubtle,
                    danger = danger,
                    dangerSubtle = dangerSubtle,
                    onDanger = onDanger,
                ),
            state = StateTokens(pressed = primary.copy(alpha = 0.08f), focusRing = focusRing),
            audio =
                AudioTokens(
                    live = positive,
                    liveContainer = positiveSubtle,
                    monitor = onSubtle,
                    monitorContainer = accentSubtle,
                    recovering = warning,
                    warning = warning,
                    danger = danger,
                    dangerContainer = dangerSubtle,
                    accent = accentPrimary,
                    accentContainer = accentSubtle,
                    focusRing = focusRing,
                    bypassed = secondary,
                ),
            component =
                ComponentTokens(
                    controlTrack = borderDefault,
                    controlThumb = primary,
                    sliderActive = accentPrimary,
                    sliderTrack = if (mode == ThemeMode.DARK) surfaceSubtle else surfaceElevated,
                    selectedContainer = accentSubtle,
                    pendingContainer = warningSubtle,
                    disabledContainer = surfaceSubtle.copy(alpha = 0.40f),
                    disabledForeground = muted.copy(alpha = 0.40f),
                ),
            scrim = Color.Black.copy(alpha = if (mode == ThemeMode.DARK) 0.55f else 0.45f),
        )
    }

    fun parseHex(hex: String): Color {
        val raw = hex.removePrefix("#")
        require(raw.length == 6) { "Expected #RRGGBB color, got $hex" }
        val value = raw.toLong(16)
        return Color(
            red = ((value shr 16) and 255L).toInt() / 255f,
            green = ((value shr 8) and 255L).toInt() / 255f,
            blue = (value and 255L).toInt() / 255f,
            alpha = 1f,
        )
    }

    fun mix(from: Color, to: Color, fraction: Float): Color {
        require(fraction in 0f..1f) { "Mix fraction must be in 0..1, got $fraction" }
        val t = fraction.toDouble()
        return Color(
            red = (from.red * (1.0 - t) + to.red * t).toFloat(),
            green = (from.green * (1.0 - t) + to.green * t).toFloat(),
            blue = (from.blue * (1.0 - t) + to.blue * t).toFloat(),
            alpha = (from.alpha * (1.0 - t) + to.alpha * t).toFloat(),
        )
    }

    fun relativeLuminance(color: Color): Double {
        fun linear(channel: Float): Double {
            val value = channel.toDouble()
            return if (value <= 0.03928) value / 12.92 else ((value + 0.055) / 1.055).pow(2.4)
        }

        return 0.2126 * linear(color.red) +
            0.7152 * linear(color.green) +
            0.0722 * linear(color.blue)
    }

    fun contrastRatio(first: Color, second: Color): Double {
        val firstLuminance = relativeLuminance(first)
        val secondLuminance = relativeLuminance(second)
        val lighter = maxOf(firstLuminance, secondLuminance)
        val darker = minOf(firstLuminance, secondLuminance)
        return (lighter + 0.05) / (darker + 0.05)
    }

    private fun minimumContrast(color: Color, backgrounds: List<Color>): Double =
        backgrounds.minOf { contrastRatio(color, it) }

    private fun pickPreferred(
        candidates: List<Color>,
        backgrounds: List<Color>,
        preferred: Double,
        minimum: Double,
    ): Color {
        val chosen =
            candidates.firstOrNull { minimumContrast(it, backgrounds) >= preferred }
                ?: candidates.maxBy { minimumContrast(it, backgrounds) }
        return ensureContrast(chosen, backgrounds, minimum)
    }

    private fun bestContrast(color: Color, candidates: List<Color>, minimum: Double): Color {
        val chosen = candidates.maxBy { contrastRatio(it, color) }
        return ensureContrast(chosen, listOf(color), minimum)
    }

    private fun statusPair(candidates: List<Color>, surface: Color): Pair<Color, Color> {
        fun pairFor(color: Color): Pair<Color, Color> = color to mix(surface, color, 0.14f)

        val chosen =
            candidates.firstOrNull { candidate ->
                val (color, subtle) = pairFor(candidate)
                minimumContrast(color, listOf(surface, subtle)) >= 4.5
            }
                ?: candidates.maxBy { candidate ->
                    val (color, subtle) = pairFor(candidate)
                    minimumContrast(color, listOf(surface, subtle))
                }

        var (color, subtle) = pairFor(chosen)
        repeat(10) {
            if (minimumContrast(color, listOf(surface, subtle)) >= 4.5) return color to subtle
            color = ensureContrast(color, listOf(surface, subtle), 4.5)
            subtle = mix(surface, color, 0.14f)
        }
        return color to subtle
    }

    private fun ensureContrast(base: Color, backgrounds: List<Color>, minimum: Double): Color {
        if (minimumContrast(base, backgrounds) >= minimum) return base

        var best = base
        var bestRatio = minimumContrast(base, backgrounds)
        for (target in listOf(Color.White, Color.Black)) {
            var low = 0.0
            var high = 1.0
            repeat(32) {
                val middle = (low + high) / 2.0
                val candidate = mix(base, target, middle.toFloat())
                if (minimumContrast(candidate, backgrounds) >= minimum) high = middle
                else low = middle
            }
            val candidate = mix(base, target, high.toFloat())
            val ratio = minimumContrast(candidate, backgrounds)
            if (ratio > bestRatio) {
                best = candidate
                bestRatio = ratio
            }
        }
        return best
    }
}

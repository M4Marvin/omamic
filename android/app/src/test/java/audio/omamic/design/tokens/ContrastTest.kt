package audio.omamic.design.tokens

import androidx.compose.ui.graphics.Color
import org.junit.Assert.assertTrue
import org.junit.Test

class ContrastTest {
    @Test
    fun everyStarterThemeMeetsContrastFloors() {
        for (id in ColorTokens.themeIds) {
            val colors = ColorTokens.theme(id)
            val label = "theme=$id"

            check(label, "fg.primary/bg.canvas", colors.fg.primary, colors.bg.canvas, 4.5, 7.0)
            check(label, "fg.primary/bg.surface", colors.fg.primary, colors.bg.surface, 4.5, 7.0)
            check(label, "fg.secondary/bg.canvas", colors.fg.secondary, colors.bg.canvas, 4.5)
            check(label, "fg.secondary/bg.surface", colors.fg.secondary, colors.bg.surface, 4.5)
            check(label, "fg.muted/bg.canvas", colors.fg.muted, colors.bg.canvas, 3.0)
            check(label, "fg.muted/bg.surface", colors.fg.muted, colors.bg.surface, 3.0)
            check(
                label,
                "accent.onPrimary/accent.primary",
                colors.accent.onPrimary,
                colors.accent.primary,
                4.5,
            )
            check(
                label,
                "accent.onSubtle/accent.subtle",
                colors.accent.onSubtle,
                colors.accent.subtle,
                4.5,
            )
            check(
                label,
                "status.positive/status.positiveSubtle",
                colors.status.positive,
                colors.status.positiveSubtle,
                4.5,
            )
            check(
                label,
                "status.warning/status.warningSubtle",
                colors.status.warning,
                colors.status.warningSubtle,
                4.5,
            )
            check(
                label,
                "status.danger/status.dangerSubtle",
                colors.status.danger,
                colors.status.dangerSubtle,
                4.5,
            )
            check(
                label,
                "status.onDanger/status.danger",
                colors.status.onDanger,
                colors.status.danger,
                4.5,
            )
            check(
                label,
                "audio.live/audio.liveContainer",
                colors.audio.live,
                colors.audio.liveContainer,
                4.5,
            )
            check(
                label,
                "audio.monitor/audio.monitorContainer",
                colors.audio.monitor,
                colors.audio.monitorContainer,
                4.5,
            )
            check(
                label,
                "audio.recovering/status.warningSubtle",
                colors.audio.recovering,
                colors.status.warningSubtle,
                4.5,
            )
            check(label, "audio.bypassed/bg.surface", colors.audio.bypassed, colors.bg.surface, 4.5)
            check(
                label,
                "component.controlThumb/component.controlTrack",
                colors.component.controlThumb,
                colors.component.controlTrack,
                3.0,
            )
            check(
                label,
                "component.sliderActive/component.sliderTrack",
                colors.component.sliderActive,
                colors.component.sliderTrack,
                3.0,
            )
        }
    }

    @Test
    fun starterThemeRegistryCarriesSourceProvenance() {
        assertTrue(ColorTokens.starterThemes.isNotEmpty())
        assertTrue(ColorTokens.starterThemes.any { it.id == ColorTokens.DEFAULT_THEME_ID })
        for (theme in ColorTokens.starterThemes) {
            assertTrue("$theme sourceUrl", theme.sourceUrl.startsWith("https://github.com/omacom/"))
            assertTrue("$theme commitSha", theme.commitSha.length == 40)
        }
    }

    private fun check(
        themeLabel: String,
        tokenLabel: String,
        foreground: Color,
        background: Color,
        minimum: Double,
        warnBelow: Double? = null,
    ) {
        val ratio = OmarchyMapper.contrastRatio(foreground, background)
        if (warnBelow != null && ratio < warnBelow) {
            println(
                "WARN $themeLabel $tokenLabel contrast=${"%.3f".format(ratio)} below $warnBelow"
            )
        }
        assertTrue(
            "$themeLabel $tokenLabel contrast=${"%.3f".format(ratio)} below $minimum",
            ratio >= minimum,
        )
    }
}

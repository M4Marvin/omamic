package audio.omamic

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// Catppuccin Mocha — the palette. Dark-only in v1: the app lives in dark rooms,
// on streams, at arm's length. (Latte arrives with v2.)
private object Mocha {
    val crust = Color(0xFF11111B)
    val mantle = Color(0xFF181825)
    val elevated = Color(0xFF242436)
    val base = Color(0xFF1E1E2E)
    val surface0 = Color(0xFF313244)
    val surface1 = Color(0xFF45475A)
    val surface2 = Color(0xFF585B70)
    val overlay0 = Color(0xFF6C7086)
    val text = Color(0xFFCDD6F4)
    val subtext0 = Color(0xFFA6ADC8)
    val lavender = Color(0xFFB4BEFE)
    val mauve = Color(0xFFCBA6F7)
    val sky = Color(0xFF89DCEB)
    val green = Color(0xFFA6E3A1)
    val peach = Color(0xFFFAB387)
    val red = Color(0xFFF38BA8)
    val latteLavender = Color(0xFF7300D0)
}

private val darkColors =
    darkColorScheme(
        primary = Mocha.lavender,
        onPrimary = Mocha.crust,
        primaryContainer = Color(0xFF313450),
        onPrimaryContainer = Color(0xFFC4CEFF),
        inversePrimary = Mocha.latteLavender,
        secondary = Mocha.mauve,
        onSecondary = Mocha.crust,
        secondaryContainer = Color(0xFF3A2F52),
        onSecondaryContainer = Color(0xFFE4CCF9),
        tertiary = Mocha.sky,
        onTertiary = Mocha.crust,
        tertiaryContainer = Color(0xFF2E4A57),
        onTertiaryContainer = Color(0xFFC2EEF6),
        error = Mocha.red,
        onError = Mocha.crust,
        errorContainer = Color(0xFF4B2738),
        onErrorContainer = Color(0xFFF8C8D8),
        background = Mocha.base,
        onBackground = Mocha.text,
        surface = Mocha.base,
        onSurface = Mocha.text,
        surfaceVariant = Mocha.surface0,
        onSurfaceVariant = Mocha.subtext0,
        outline = Mocha.surface2,
        outlineVariant = Mocha.surface1,
        inverseSurface = Mocha.text,
        inverseOnSurface = Mocha.base,
        scrim = Color(0xFF000000),
        surfaceDim = Color(0xFF171722),
        surfaceBright = Color(0xFF363749),
        surfaceContainerLowest = Mocha.crust,
        surfaceContainerLow = Mocha.mantle,
        surfaceContainer = Color(0xFF242436),
        surfaceContainerHigh = Color(0xFF2C2C3F),
        surfaceContainerHighest = Mocha.surface0,
    )

/** The roles the screens need that Material's scheme has no slot for. */
@Immutable
internal data class OmamicColors(
    /** Connected and healthy. */
    val success: Color,
    /** Worth attention, not wrong: muted, degraded-but-working. */
    val warning: Color,
    /** The deepest layer, under everything. */
    val crust: Color,
    /** One step below the surface: recessed strips, the space between cards. */
    val mantle: Color,
    /** The raised card fill, a step above the base. */
    val elevated: Color,
    /** Subtle card borders. */
    val border: Color,
    /** Disabled, muted text. */
    val overlay: Color,
)

internal val LocalOmamicColors =
    staticCompositionLocalOf {
        OmamicColors(
            success = Mocha.green,
            warning = Mocha.peach,
            crust = Mocha.crust,
            mantle = Mocha.mantle,
            elevated = Mocha.elevated,
            border = Mocha.surface0,
            overlay = Mocha.overlay0,
        )
    }

/** Numerals, addresses, timers and readouts: monospace with tabular figures, no jitter. */
internal val OmamicMono: TextStyle
    @Composable get() =
        MaterialTheme.typography.bodyMedium.copy(
            fontFamily = FontFamily.Monospace,
            fontFeatureSettings = "tnum",
        )

internal val OmamicShapes =
    Shapes(
        extraSmall = RoundedCornerShape(8.dp),
        small = RoundedCornerShape(12.dp),
        medium = RoundedCornerShape(16.dp),
        large = RoundedCornerShape(22.dp),
        extraLarge = RoundedCornerShape(28.dp),
    )

/** The app is always dark in v1: one palette, learned once, lit for the dark. */
@Composable
internal fun OmamicTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColors,
        typography = OmamicTypography,
        shapes = OmamicShapes,
        content = content,
    )
}

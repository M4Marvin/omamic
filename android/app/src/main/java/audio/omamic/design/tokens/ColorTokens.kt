package audio.omamic.design.tokens

import androidx.compose.runtime.Immutable
import androidx.compose.ui.graphics.Color
import audio.omamic.design.themes.omarchy.OmarchyThemes

enum class ThemeMode {
    DARK,
    LIGHT,
}

@Immutable
data class BackgroundTokens(
    val canvas: Color,
    val surface: Color,
    val surfaceElevated: Color,
    val surfaceSubtle: Color,
)

@Immutable data class ForegroundTokens(val primary: Color, val secondary: Color, val muted: Color)

@Immutable data class BorderTokens(val subtle: Color, val default: Color, val strong: Color)

@Immutable
data class AccentTokens(
    val primary: Color,
    val onPrimary: Color,
    val subtle: Color,
    val onSubtle: Color,
)

@Immutable
data class StatusTokens(
    val positive: Color,
    val positiveSubtle: Color,
    val warning: Color,
    val warningSubtle: Color,
    val danger: Color,
    val dangerSubtle: Color,
    val onDanger: Color,
)

@Immutable data class StateTokens(val pressed: Color, val focusRing: Color)

@Immutable
data class AudioTokens(
    val live: Color,
    val liveContainer: Color,
    val monitor: Color,
    val monitorContainer: Color,
    val recovering: Color,
    val warning: Color,
    val danger: Color,
    val dangerContainer: Color,
    val accent: Color,
    val accentContainer: Color,
    val focusRing: Color,
    val bypassed: Color,
)

@Immutable
data class ComponentTokens(
    val controlTrack: Color,
    val controlThumb: Color,
    val sliderActive: Color,
    val sliderTrack: Color,
    val selectedContainer: Color,
    val pendingContainer: Color,
    val disabledContainer: Color,
    val disabledForeground: Color,
)

@Immutable
data class ThemeColors(
    val mode: ThemeMode,
    val bg: BackgroundTokens,
    val fg: ForegroundTokens,
    val border: BorderTokens,
    val accent: AccentTokens,
    val status: StatusTokens,
    val state: StateTokens,
    val audio: AudioTokens,
    val component: ComponentTokens,
    val scrim: Color,
)

data class ThemeDefinition(
    val id: String,
    val displayName: String,
    val sourceUrl: String,
    val commitSha: String,
)

object ColorTokens {
    const val DEFAULT_THEME_ID: String = "osaka-jade"

    val starterThemes: List<ThemeDefinition> =
        OmarchyThemes.all.map { ThemeDefinition(it.id, it.displayName, it.sourceUrl, it.commitSha) }

    val themeIds: List<String> = starterThemes.map { it.id }

    private val themeCache: Map<String, ThemeColors> by lazy {
        OmarchyThemes.all.associate { it.id to OmarchyMapper.map(it) }
    }

    val themes: Map<String, ThemeColors>
        get() = themeCache

    val defaultTheme: ThemeColors
        get() = theme(DEFAULT_THEME_ID)

    fun theme(id: String): ThemeColors = themeCache[id] ?: error("Unknown Omarchy theme: $id")

    fun themeOrNull(id: String): ThemeColors? = themeCache[id]
}

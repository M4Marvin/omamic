package audio.omamic.design.theme

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import audio.omamic.design.tokens.ColorTokens
import audio.omamic.design.tokens.ThemeColors

@Stable
class AppThemeController(initialThemeId: String = ColorTokens.DEFAULT_THEME_ID) {
    init {
        require(ColorTokens.themeOrNull(initialThemeId) != null) {
            "Unknown Omarchy theme: $initialThemeId"
        }
    }

    var themeId: String by mutableStateOf(initialThemeId)
        private set

    val colors: ThemeColors
        get() = ColorTokens.theme(themeId)

    fun switchTo(themeId: String) {
        require(ColorTokens.themeOrNull(themeId) != null) { "Unknown Omarchy theme: $themeId" }
        this.themeId = themeId
    }
}

val LocalThemeColors = staticCompositionLocalOf { ColorTokens.defaultTheme }

val LocalAppThemeController =
    staticCompositionLocalOf<AppThemeController> {
        error("AppThemeController is only available inside AppTheme")
    }

@Composable
fun rememberAppThemeController(
    initialThemeId: String = ColorTokens.DEFAULT_THEME_ID
): AppThemeController = remember(initialThemeId) { AppThemeController(initialThemeId) }

@Composable
fun AppTheme(controller: AppThemeController, content: @Composable () -> Unit) {
    CompositionLocalProvider(
        LocalThemeColors provides controller.colors,
        LocalAppThemeController provides controller,
        content = content,
    )
}

@Composable
fun AppTheme(content: @Composable () -> Unit) {
    AppTheme(rememberAppThemeController(), content)
}

@Composable
fun AppTheme(initialThemeId: String, content: @Composable () -> Unit) {
    AppTheme(rememberAppThemeController(initialThemeId), content)
}

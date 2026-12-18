package audio.omamic.design.preview

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.platform.LocalView
import androidx.core.view.WindowCompat
import audio.omamic.design.theme.AppTheme
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.ColorTokens
import audio.omamic.design.tokens.ThemeMode

class DesignSystemHarnessActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val initialThemeId =
            intent?.getStringExtra("theme")?.takeIf { ColorTokens.themeOrNull(it) != null }
                ?: ColorTokens.DEFAULT_THEME_ID
        val previewUnpaired = intent?.getBooleanExtra("preview_unpaired", false) == true
        setContent {
            AppTheme(initialThemeId = initialThemeId) {
                val colors = LocalThemeColors.current
                val view = LocalView.current
                if (!view.isInEditMode) {
                    SideEffect {
                        val activity = view.context as? ComponentActivity ?: return@SideEffect
                        val lightBars = colors.mode == ThemeMode.LIGHT
                        WindowCompat.getInsetsController(activity.window, view).apply {
                            isAppearanceLightStatusBars = lightBars
                            isAppearanceLightNavigationBars = lightBars
                        }
                    }
                }
                if (previewUnpaired) {
                    UnpairedSchematicPreviewScreen()
                } else {
                    DesignSystemHarness()
                }
            }
        }
    }
}

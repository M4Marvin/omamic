package audio.omamic

import android.content.Context
import audio.omamic.design.tokens.ColorTokens

internal class UiPreferences(context: Context) {
    private val prefs = context.getSharedPreferences("omamic_ui", Context.MODE_PRIVATE)

    fun themeId(): String {
        val stored = prefs.getString(KEY_THEME, null)
        return stored?.takeIf { ColorTokens.themeOrNull(it) != null }
            ?: ColorTokens.DEFAULT_THEME_ID
    }

    fun keepScreenAwake(): Boolean = prefs.getBoolean(KEY_KEEP_SCREEN_AWAKE, true)

    fun hapticsEnabled(): Boolean = prefs.getBoolean(KEY_HAPTICS, true)

    fun setThemeId(themeId: String) {
        if (ColorTokens.themeOrNull(themeId) != null) {
            prefs.edit().putString(KEY_THEME, themeId).apply()
        }
    }

    fun setKeepScreenAwake(value: Boolean) {
        prefs.edit().putBoolean(KEY_KEEP_SCREEN_AWAKE, value).apply()
    }

    fun setHapticsEnabled(value: Boolean) {
        prefs.edit().putBoolean(KEY_HAPTICS, value).apply()
    }

    private companion object {
        const val KEY_THEME = "theme_id"
        const val KEY_KEEP_SCREEN_AWAKE = "keep_screen_awake"
        const val KEY_HAPTICS = "haptics_enabled"
    }
}

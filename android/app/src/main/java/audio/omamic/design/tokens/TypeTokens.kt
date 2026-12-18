package audio.omamic.design.tokens

import androidx.compose.ui.text.PlatformTextStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontSynthesis
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import audio.omamic.R

object TypeTokens {
    private val centeredLineHeight =
        LineHeightStyle(
            alignment = LineHeightStyle.Alignment.Center,
            trim = LineHeightStyle.Trim.Both,
        )

    val satoshi: FontFamily =
        FontFamily(
            Font(R.font.satoshi_regular, FontWeight.Normal),
            Font(R.font.satoshi_medium, FontWeight.Medium),
            Font(R.font.satoshi_semi_bold, FontWeight.SemiBold),
            Font(R.font.satoshi_bold, FontWeight.Bold),
        )

    val openMono: FontFamily =
        FontFamily(
            Font(R.font.openmono_regular, FontWeight.Normal),
            Font(R.font.openmono_medium, FontWeight.Medium),
            Font(R.font.openmono_bold, FontWeight.Bold),
        )

    val display: TextStyle = style(satoshi, FontWeight.Bold, 28, 34, -0.02f)
    val title: TextStyle = style(satoshi, FontWeight.SemiBold, 20, 26, -0.015f)
    val heading: TextStyle = style(satoshi, FontWeight.Medium, 16, 22, -0.01f)
    val body: TextStyle = style(satoshi, FontWeight.Normal, 14, 20, 0f)
    val bodySmall: TextStyle = style(satoshi, FontWeight.Normal, 13, 18, 0f)
    val action: TextStyle = style(satoshi, FontWeight.Medium, 14, 18, 0f, centeredLineHeight = true)
    val monoMetric: TextStyle =
        style(openMono, FontWeight.Bold, 24, 28, -0.02f, tabular = true, centeredLineHeight = true)
    val monoHero: TextStyle =
        style(
            openMono,
            FontWeight.Bold,
            HERO_SIZE_SP,
            HERO_LINE_HEIGHT_SP,
            HERO_TRACKING_EM,
            tabular = true,
            centeredLineHeight = true,
        )
    val monoValue: TextStyle =
        style(openMono, FontWeight.Medium, 14, 18, 0f, tabular = true, centeredLineHeight = true)
    val monoLabel: TextStyle =
        style(openMono, FontWeight.Normal, 12, 16, 0.02f, tabular = true, centeredLineHeight = true)
    val monoMicro: TextStyle =
        style(openMono, FontWeight.Medium, 11, 14, 0.06f, tabular = true, centeredLineHeight = true)

    private const val HERO_SIZE_SP = 44
    private const val HERO_LINE_HEIGHT_SP = 48
    private const val HERO_TRACKING_EM = -0.03f

    private fun style(
        family: FontFamily,
        weight: FontWeight,
        sizeSp: Int,
        lineHeightSp: Int,
        trackingEm: Float,
        tabular: Boolean = false,
        centeredLineHeight: Boolean = false,
    ): TextStyle =
        TextStyle(
            fontFamily = family,
            fontWeight = weight,
            fontSize = sizeSp.sp,
            lineHeight = lineHeightSp.sp,
            letterSpacing = trackingEm.em,
            fontFeatureSettings = if (tabular) "tnum" else null,
            fontSynthesis = FontSynthesis.None,
            platformStyle = PlatformTextStyle(includeFontPadding = false),
            lineHeightStyle = if (centeredLineHeight) TypeTokens.centeredLineHeight else null,
        )
}

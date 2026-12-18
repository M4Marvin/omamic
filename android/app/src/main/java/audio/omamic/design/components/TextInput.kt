package audio.omamic.design.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.LocalTextSelectionColors
import androidx.compose.foundation.text.selection.TextSelectionColors
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.TypeTokens

@Composable
fun TextInput(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    placeholder: String? = null,
    helper: String? = null,
    error: String? = null,
    enabled: Boolean = true,
    mono: Boolean = false,
    singleLine: Boolean = true,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    keyboardActions: KeyboardActions = KeyboardActions.Default,
    interactionSource: MutableInteractionSource? = null,
) {
    val colors = LocalThemeColors.current
    val source = interactionSource ?: remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val focusRequester = remember { FocusRequester() }
    val shape = RoundedCornerShape(GeometryTokens.radius.sm)
    val textStyle = if (mono) TypeTokens.monoValue else TypeTokens.body
    val contentColor = disabledColor(colors.fg.primary, enabled)
    val labelColor = disabledColor(colors.fg.secondary, enabled)
    val borderColor =
        when {
            error != null -> colors.status.danger
            focused && enabled -> colors.accent.primary
            else -> colors.border.default
        }
    val borderWidth =
        if ((focused && enabled) || error != null) GeometryTokens.stroke.active
        else GeometryTokens.stroke.hairline
    val selectionColors =
        TextSelectionColors(
            handleColor = colors.accent.primary,
            backgroundColor = colors.accent.subtle,
        )
    Column(
        modifier = modifier,
        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
    ) {
        Text(text = label, style = TypeTokens.bodySmall, color = labelColor)
        Box(
            modifier =
                Modifier.fillMaxWidth()
                    .heightIn(min = GeometryTokens.size.hitMin)
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        enabled = enabled,
                        onClick = { focusRequester.requestFocus() },
                    )
                    .semantics { if (error != null) error(error) },
            contentAlignment = Alignment.Center,
        ) {
            Box(
                modifier =
                    Modifier.fillMaxWidth()
                        .height(GeometryTokens.size.controlMd)
                        .clip(shape)
                        .background(colors.bg.surfaceSubtle)
                        .border(borderWidth, borderColor, shape),
                contentAlignment = Alignment.CenterStart,
            ) {
                CompositionLocalProvider(LocalTextSelectionColors provides selectionColors) {
                    BasicTextField(
                        value = value,
                        onValueChange = onValueChange,
                        modifier =
                            Modifier.fillMaxWidth()
                                .height(GeometryTokens.size.controlMd)
                                .focusRequester(focusRequester)
                                .padding(horizontal = GeometryTokens.space.step3),
                        textStyle = textStyle.copy(color = contentColor),
                        enabled = enabled,
                        singleLine = singleLine,
                        interactionSource = source,
                        cursorBrush = SolidColor(disabledColor(colors.accent.primary, enabled)),
                        keyboardOptions = keyboardOptions,
                        keyboardActions = keyboardActions,
                        decorationBox = { innerTextField ->
                            Box(
                                modifier = Modifier.fillMaxSize(),
                                contentAlignment = Alignment.CenterStart,
                            ) {
                                if (value.isEmpty() && !placeholder.isNullOrBlank()) {
                                    Text(
                                        text = placeholder,
                                        style = textStyle,
                                        color = disabledColor(colors.fg.muted, enabled),
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                innerTextField()
                            }
                        },
                    )
                }
            }
        }
        if (!error.isNullOrBlank()) {
            Text(
                text = error,
                style = TypeTokens.bodySmall,
                color = disabledColor(colors.status.danger, enabled),
            )
        } else if (!helper.isNullOrBlank()) {
            Text(
                text = helper,
                style = TypeTokens.bodySmall,
                color = disabledColor(colors.fg.muted, enabled),
            )
        }
    }
}

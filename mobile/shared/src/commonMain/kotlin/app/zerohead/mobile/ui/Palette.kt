package app.zerohead.mobile.ui

import androidx.compose.runtime.Immutable
import androidx.compose.ui.graphics.Color

/**
 * The Classic colours of `design/tokens.css`. `TokensTest` fails when one differs, so change them
 * there first. Amber ([light]) is only for what needs the owner and [water] only for running work.
 */
@Immutable
class Palette(
    val page: Color,
    val side: Color,
    val raised: Color,
    val line: Color,
    val text: Color,
    val textSecondary: Color,
    val textMuted: Color,
    val water: Color,
    val light: Color,
    val done: Color,
    val action: Color,
    val actionText: Color,
    val fieldLine: Color,
)

val DarkPalette = Palette(
    page = Color(0xFF191917),
    side = Color(0xFF141412),
    raised = Color(0xFF272623),
    line = Color(0x1FECE7DC),
    text = Color(0xFFECE7DC),
    textSecondary = Color(0xFFC2BCAF),
    textMuted = Color(0xFFA8A295),
    water = Color(0xFF9FCDC4),
    light = Color(0xFFE9A43E),
    done = Color(0xFF8FCE5C),
    action = Color(0xFFECE7DC),
    actionText = Color(0xFF191917),
    fieldLine = Color(0xFF7A756C),
)

val LightPalette = Palette(
    page = Color(0xFFF3F1EC),
    side = Color(0xFFE9E6DF),
    raised = Color(0xFFFCFBF8),
    line = Color(0x1F1D1C19),
    text = Color(0xFF1D1C19),
    textSecondary = Color(0xFF4A463F),
    textMuted = Color(0xFF5F5A50),
    water = Color(0xFF3C7F74),
    light = Color(0xFF824D06),
    done = Color(0xFF2F6115),
    action = Color(0xFF1D1C19),
    actionText = Color(0xFFF3F1EC),
    fieldLine = Color(0xFF7F7A70),
)

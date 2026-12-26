package app.zerohead.mobile.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import app.zerohead.mobile.resources.Res
import app.zerohead.mobile.resources.figtree
import app.zerohead.mobile.resources.newsreader
import app.zerohead.mobile.resources.plex_mono
import org.jetbrains.compose.resources.Font

@Immutable
class Type(val title: TextStyle, val heading: TextStyle, val body: TextStyle, val strong: TextStyle, val small: TextStyle, val code: TextStyle)

private val LocalPalette = staticCompositionLocalOf<Palette> { error("no theme") }
private val LocalType = staticCompositionLocalOf<Type> { error("no theme") }

object Zh {
    val colors: Palette @Composable get() = LocalPalette.current
    val type: Type @Composable get() = LocalType.current
}

@Composable
fun ZeroheadTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val palette = if (dark) DarkPalette else LightPalette
    val figtree = FontFamily(
        listOf(400, 500, 650, 700).map {
            Font(Res.font.figtree, FontWeight(it), variationSettings = FontVariation.Settings(FontVariation.weight(it)))
        },
    )
    val newsreader = FontFamily(
        Font(Res.font.newsreader, FontWeight(500), variationSettings = FontVariation.Settings(FontVariation.weight(500))),
    )
    // Phone sizes: one step up from the web app's, whose 15 px is small in the hand.
    val body = TextStyle(fontFamily = figtree, fontSize = 16.sp, lineHeight = 1.5.em, color = palette.text)
    val type = Type(
        title = TextStyle(
            fontFamily = newsreader, fontWeight = FontWeight(500), fontSize = 34.sp, lineHeight = 1.12.em,
            letterSpacing = (-0.03).em, color = palette.text,
        ),
        heading = body.copy(fontSize = 14.sp, fontWeight = FontWeight(650), color = palette.textMuted),
        body = body,
        strong = body.copy(fontWeight = FontWeight(650), lineHeight = 1.35.em),
        small = body.copy(fontSize = 14.sp, lineHeight = 1.4.em, color = palette.textSecondary),
        code = body.copy(fontFamily = FontFamily(Font(Res.font.plex_mono)), fontSize = 13.sp),
    )
    // Material draws the text fields, dialogs and menus, so its roles point at the same colours.
    val scheme = (if (dark) darkColorScheme() else lightColorScheme()).copy(
        primary = palette.action,
        onPrimary = palette.actionText,
        background = palette.page,
        onBackground = palette.text,
        surface = palette.page,
        onSurface = palette.text,
        onSurfaceVariant = palette.textSecondary,
        surfaceVariant = palette.raised,
        surfaceContainer = palette.raised,
        surfaceContainerLow = palette.raised,
        surfaceContainerHigh = palette.raised,
        surfaceContainerHighest = palette.raised,
        outline = palette.fieldLine,
        outlineVariant = palette.line,
        error = palette.text,
    )
    MaterialTheme(colorScheme = scheme) {
        CompositionLocalProvider(LocalPalette provides palette, LocalType provides type, content = content)
    }
}

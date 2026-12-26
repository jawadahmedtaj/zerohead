package app.zerohead.mobile.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedSecureTextField
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.RadioButtonDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.zerohead.mobile.data.Live
import app.zerohead.mobile.data.words
import com.mikepenz.markdown.m3.Markdown
import com.mikepenz.markdown.m3.markdownColor
import com.mikepenz.markdown.m3.markdownTypography
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

private val Control = RoundedCornerShape(7.dp)
private val Card = RoundedCornerShape(8.dp)
internal val Field = RoundedCornerShape(10.dp)
internal val Sides = 20.dp

/** One thing at a time: while a press is under way, another one does nothing. */
@Stable
class Work(private val scope: CoroutineScope, private val say: (Throwable) -> String) {
    var busy by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)

    fun run(work: suspend () -> Unit) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            try {
                work()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (problem: Exception) {
                error = say(problem)
            } finally {
                busy = false
            }
        }
    }
}

@Composable
fun rememberWork(say: (Throwable) -> String = { it.words() }): Work {
    val scope = rememberCoroutineScope()
    return remember(scope) { Work(scope, say) }
}

@Composable
fun MainButton(text: String, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) {
    val colors = Zh.colors
    Button(
        onClick = onClick,
        modifier = modifier.heightIn(min = 48.dp),
        enabled = enabled,
        shape = Control,
        elevation = null,
        colors = ButtonDefaults.buttonColors(
            containerColor = colors.action,
            contentColor = colors.actionText,
            disabledContainerColor = colors.line,
            disabledContentColor = colors.textMuted,
        ),
    ) { Text(text, style = Zh.type.strong.copy(color = Color.Unspecified)) }
}

@Composable
fun OutlineButton(text: String, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) {
    val colors = Zh.colors
    OutlinedButton(
        onClick = onClick,
        modifier = modifier.heightIn(min = 48.dp),
        enabled = enabled,
        shape = Control,
        border = BorderStroke(1.dp, colors.fieldLine),
        colors = ButtonDefaults.outlinedButtonColors(contentColor = colors.text, disabledContentColor = colors.textMuted),
    ) { Text(text, style = Zh.type.strong.copy(color = Color.Unspecified)) }
}

@Composable
fun PlainButton(text: String, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) {
    TextButton(
        onClick = onClick,
        modifier = modifier.heightIn(min = 48.dp),
        enabled = enabled,
        shape = Control,
        contentPadding = PaddingValues(horizontal = 12.dp),
        colors = ButtonDefaults.textButtonColors(contentColor = Zh.colors.textSecondary, disabledContentColor = Zh.colors.textMuted),
    ) { Text(text, style = Zh.type.strong.copy(color = Color.Unspecified)) }
}

@Composable
fun Glyph(icon: ImageVector, label: String?, modifier: Modifier = Modifier, tint: Color = Zh.colors.text) {
    Icon(icon, label, modifier.size(22.dp), tint)
}

@Composable
fun GlyphButton(icon: ImageVector, label: String, enabled: Boolean = true, onClick: () -> Unit) {
    IconButton(onClick, Modifier.size(48.dp), enabled) {
        Glyph(icon, label, tint = if (enabled) Zh.colors.text else Zh.colors.textMuted)
    }
}

@Composable
fun TextBox(
    value: String,
    onValue: (String) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    lines: Int = 1,
    /** Starts with [lines] and grows with what is written. */
    grows: Boolean = lines > 1,
    options: KeyboardOptions = KeyboardOptions.Default,
    actions: KeyboardActions = KeyboardActions.Default,
) {
    OutlinedTextField(
        value = value,
        onValueChange = onValue,
        modifier = modifier.fillMaxWidth(),
        enabled = enabled,
        textStyle = Zh.type.body,
        label = { Text(label, style = Zh.type.small.copy(color = Color.Unspecified)) },
        singleLine = !grows,
        minLines = lines,
        maxLines = if (grows) 8 else 1,
        keyboardOptions = options,
        keyboardActions = actions,
        shape = Field,
    )
}

@Composable
fun PasswordBox(state: TextFieldState, label: String, modifier: Modifier = Modifier, enabled: Boolean = true, onGo: () -> Unit) {
    OutlinedSecureTextField(
        state = state,
        modifier = modifier.fillMaxWidth(),
        enabled = enabled,
        textStyle = Zh.type.body,
        label = { Text(label, style = Zh.type.small.copy(color = Color.Unspecified)) },
        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Password, imeAction = ImeAction.Go),
        onKeyboardAction = { onGo() },
        shape = Field,
    )
}

/** A screen of its own, opened from another: a way back, a title and what it is about. */
@Composable
fun Page(title: String, onBack: () -> Unit, action: (@Composable () -> Unit)? = null, content: LazyListScope.() -> Unit) {
    Column {
        Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            GlyphButton(Icons.Back, "Back", onClick = onBack)
            Spacer(Modifier.weight(1f))
            action?.invoke()
        }
        LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(Sides, 0.dp, Sides, 32.dp)) {
            item { Text(title, Modifier.padding(bottom = 16.dp).semantics { heading() }, style = Zh.type.title.copy(fontSize = Zh.type.title.fontSize * 0.82f)) }
            content()
        }
    }
}

@Composable
fun Heading(text: String, modifier: Modifier = Modifier) {
    Text(text, modifier.padding(top = 24.dp, bottom = 6.dp).semantics { heading() }, style = Zh.type.heading)
}

@Composable
fun Hairline() = HorizontalDivider(color = Zh.colors.line)

/** A line of a list. [note] is what stands under it. */
@Composable
fun ListRow(
    title: String,
    note: String?,
    onClick: (() -> Unit)?,
    dot: Color? = null,
    noteColor: Color = Zh.colors.textSecondary,
    noteLines: Int = 1,
    trailing: (@Composable RowScope.() -> Unit)? = null,
) {
    Column {
        Row(
            Modifier.fillMaxWidth()
                .then(if (onClick != null) Modifier.clickable(role = Role.Button, onClick = onClick) else Modifier)
                .heightIn(min = 60.dp)
                .padding(vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (dot != null) {
                Dot(dot)
                Spacer(Modifier.width(12.dp))
            }
            Column(Modifier.weight(1f)) {
                Text(title, style = Zh.type.strong, maxLines = 2, overflow = TextOverflow.Ellipsis)
                if (!note.isNullOrBlank()) {
                    Text(note, style = Zh.type.small.copy(color = noteColor), maxLines = noteLines, overflow = TextOverflow.Ellipsis)
                }
            }
            if (trailing != null) {
                Spacer(Modifier.width(12.dp))
                trailing()
            }
        }
        Hairline()
    }
}

/** The words beside it always say the same, so it has none of its own. */
@Composable
fun Dot(color: Color) = Box(Modifier.size(8.dp).background(color, CircleShape))

@Composable
fun Raised(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    Column(
        modifier.fillMaxWidth().clip(Card).background(Zh.colors.raised).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) { content() }
}

/** A name and what it is, one under the other. */
@Composable
fun Fact(name: String, value: String) {
    Column {
        Text(name, style = Zh.type.small.copy(color = Zh.colors.textMuted))
        SelectionContainer { Text(value, style = Zh.type.body) }
    }
}

/** Words that are shown exactly as they are sent. */
@Composable
fun Exact(text: String) {
    Box(Modifier.fillMaxWidth().border(1.dp, Zh.colors.line, Card).padding(12.dp)) {
        SelectionContainer { Text(text, style = Zh.type.code) }
    }
}

@Composable
fun Note(text: String, modifier: Modifier = Modifier) = Text(text, modifier, style = Zh.type.small)

/** Something went wrong. Read out as soon as it appears. */
@Composable
fun Trouble(text: String?, modifier: Modifier = Modifier) {
    if (text == null) return
    Text(text, modifier.semantics { liveRegion = LiveRegionMode.Polite }, style = Zh.type.small.copy(color = Zh.colors.text))
}

@Composable
fun MarkdownText(text: String) {
    val type = Zh.type
    val heading = type.strong.copy(fontSize = type.body.fontSize * 1.1f)
    SelectionContainer {
        Markdown(
            text,
            colors = markdownColor(text = Zh.colors.text, codeBackground = Zh.colors.line, inlineCodeBackground = Zh.colors.line, dividerColor = Zh.colors.line),
            typography = markdownTypography(
                h1 = heading, h2 = heading, h3 = heading, h4 = type.strong, h5 = type.strong, h6 = type.strong,
                text = type.body, paragraph = type.body, ordered = type.body, bullet = type.body, list = type.body,
                quote = type.body.copy(color = Zh.colors.textSecondary), code = type.code, inlineCode = type.code,
            ),
        )
    }
}

/** What stands in a list before there is something: that it loads, or why it does not. */
fun <T : Any> LazyListScope.live(live: Live<T>, content: LazyListScope.(T) -> Unit) {
    val value = live.value
    val error = live.error
    if (error != null) {
        item {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Trouble(error, Modifier.weight(1f))
                PlainButton("Try again") { live.refresh() }
            }
        }
    }
    if (value != null) {
        content(value)
    } else if (error == null) {
        item { Loading() }
    }
}

@Composable
fun Loading() {
    Box(Modifier.fillMaxWidth().padding(32.dp), contentAlignment = Alignment.Center) {
        CircularProgressIndicator(Modifier.size(24.dp), color = Zh.colors.textMuted, strokeWidth = 2.dp)
    }
}

/** A question with the way out first. [work] keeps it open until the answer is through. */
@Composable
fun Ask(title: String, text: String, yes: String, work: Work, no: String = "Go back", onNo: () -> Unit, onYes: () -> Unit) {
    AlertDialog(
        onDismissRequest = { if (!work.busy) onNo() },
        title = { Text(title, style = Zh.type.title.copy(fontSize = Zh.type.title.fontSize * 0.7f)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(text, style = Zh.type.body)
                Trouble(work.error)
            }
        },
        dismissButton = { PlainButton(no, enabled = !work.busy, onClick = onNo) },
        confirmButton = { OutlineButton(yes, enabled = !work.busy, onClick = onYes) },
        shape = Field,
        containerColor = Zh.colors.raised,
    )
}

/** One of several, of which exactly one is picked. */
@Composable
fun Choice(title: String, note: String?, picked: Boolean, onPick: () -> Unit) {
    Column {
        Row(
            Modifier.fillMaxWidth().selectable(picked, role = Role.RadioButton, onClick = onPick).heightIn(min = 52.dp).padding(vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            RadioButton(picked, null, colors = RadioButtonDefaults.colors(Zh.colors.text, Zh.colors.fieldLine))
            Spacer(Modifier.width(12.dp))
            Column {
                Text(title, style = Zh.type.strong)
                if (!note.isNullOrBlank()) Note(note)
            }
        }
        Hairline()
    }
}

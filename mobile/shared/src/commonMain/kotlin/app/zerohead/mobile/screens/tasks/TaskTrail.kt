package app.zerohead.mobile.screens.tasks

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.zerohead.mobile.character.AgentFace
import app.zerohead.mobile.data.rememberLive
import app.zerohead.mobile.data.tasks
import app.zerohead.mobile.icons.Icon
import app.zerohead.mobile.icons.Lucide
import app.zerohead.mobile.lib.Ring
import app.zerohead.mobile.lib.TaskState
import app.zerohead.mobile.lib.TaskStates
import app.zerohead.mobile.lib.partsNow
import app.zerohead.mobile.lib.taskDescendants
import app.zerohead.mobile.lib.taskStatus
import app.zerohead.mobile.lib.trailEnds
import app.zerohead.mobile.model.Task
import app.zerohead.mobile.model.TaskBegan
import app.zerohead.mobile.parts.Finger
import app.zerohead.mobile.parts.Text
import app.zerohead.mobile.parts.TextLink
import app.zerohead.mobile.parts.Tone
import app.zerohead.mobile.parts.colored
import app.zerohead.mobile.parts.press
import app.zerohead.mobile.parts.rich
import app.zerohead.mobile.parts.wider
import app.zerohead.mobile.screens.work.RoutineRoute
import app.zerohead.mobile.shell.Here
import app.zerohead.mobile.theme.Zh

/** So many parts stand under the title. The conversation has all of them. */
private const val PARTS_NOW = 3
private val FACE = 30.dp

/** How a task came to be: where it began, and the tasks above it, the highest first. */
internal class Trail(val began: TaskBegan?, val above: List<Task>) {
    val empty get() = began == null && above.isEmpty()
}

@Composable
internal fun rememberTrail(here: Here, task: Task, above: List<Task>): Trail {
    val began = rememberLive(here.computer, here.key("task-began/${task.id}/${task.parentTaskId}"), { false }) { listOf(here.api.tasks.began(task.id)) }
    return Trail(began.value?.firstOrNull(), above.asReversed())
}

/** "Part of Launch page, for Kit", or where it began when it is no part. */
internal fun trailWords(here: Here, trail: Trail): String {
    val top = trail.above.firstOrNull()
    val began = trail.began
    return when {
        top != null -> "Part of ${top.title}" + top.assigneeAgentId?.let { ", for ${here.all.nameOf(it)}" }.orEmpty()
        began?.kind == "chat" -> if (began.title.isEmpty()) "From your chat with ${here.all.nameOf(began.agentId)}" else "From “${began.title}”"
        began == null -> "Parts that need you or work now"
        else -> "From ${began.title}"
    }
}

/** Every step before the task, on a dotted line that goes on to what stands under it. */
@Composable
internal fun TrailSteps(here: Here, task: Task, trail: Trail, states: TaskStates) {
    var whole by rememberSaveable(task.id) { mutableStateOf(false) }
    val steps = buildList<Any> { trail.began?.let { add(it) }; addAll(trail.above) }
    val ends = steps.trailEnds().takeUnless { whole }
    val shown = if (ends == null) steps else listOf(ends.first) + ends.second
    shown.forEachIndexed { index, step ->
        when (step) {
            is TaskBegan -> BeganStep(here, step)
            is Task -> TaskStep(here, step, states, waits = (trail.above.getOrNull(trail.above.indexOf(step) + 1) ?: task).open)
        }
        if (ends != null && index == 0) Box(Modifier.trailLine(0f).padding(start = FACE + 12.dp)) { TextLink("${steps.size - 3} more steps") { whole = true } }
    }
}

@Composable
private fun BeganStep(here: Here, began: TaskBegan) {
    val chat = began.kind == "chat"
    val name = began.agentId?.let(here.all::nameOf)
    val open: (() -> Unit)? = when (began.kind) {
        "chat" -> ({ here.openChat(began.id, name.orEmpty()) })
        "routine" -> ({ here.go(RoutineRoute(began.id)) })
        else -> null
    }
    val title = when {
        !chat -> began.title
        began.title.isEmpty() -> "Your chat with $name"
        else -> began.title
    }
    val line = when {
        began.words != null -> "You wrote: “${began.words}”"
        chat -> if (began.title.isEmpty()) "It began here" else "A thread with $name"
        began.kind == "routine" -> "A routine"
        else -> "A trigger"
    }
    Step(title, AnnotatedString(line), open) {
        if (chat) AgentFace(began.agentId, name ?: "An agent", size = FACE)
        else Icon(if (began.kind == "routine") Lucide.Repeat else Lucide.Plug, size = 18.dp, color = Zh.colors.textSecondary)
    }
}

/** [waits]: what comes after it on the way is not over. */
@Composable
private fun TaskStep(here: Here, task: Task, states: TaskStates, waits: Boolean = false, current: Boolean = false) {
    val state = states(task)
    val all = here.all.tasks.value.orEmpty()
    // What asks is further down, and it says so itself.
    val below = if (state.tone == Tone.YOU && !state.failed) taskDescendants(all, task.id) else emptySet()
    val who = task.assigneeAgentId?.let(here.all::nameOf) ?: here.all.teams.value.orEmpty().firstOrNull { it.id == task.assigneeTeamId }?.name
    val words = if (below.isNotEmpty() && all.any { it.id in below && states(it).tone == Tone.YOU }) "A part needs you" else if (waits && task.open && (state.text == "Next up" || state.text == taskStatus(task.status))) "Waits for the next step" else state.text
    val light = Zh.colors.light
    Step(task.title, rich {
        if (who != null) append("$who · ")
        if (state.tone == Tone.YOU) colored(words, light) else append(words)
    }, if (current) null else ({ here.go(TaskRoute(task.id)) }), last = current, large = current) { StepFace(here, task, state) }
}

@Composable
private fun StepFace(here: Here, task: Task, state: TaskState) = AgentFace(
    task.assigneeAgentId, task.assigneeAgentId?.let(here.all::nameOf) ?: "Nobody",
    ring = when (state.tone) { Tone.YOU -> Ring.YOU; Tone.ALIVE -> Ring.WORKING; else -> null }, size = FACE,
)

@Composable
private fun Step(title: String, line: AnnotatedString, open: (() -> Unit)?, last: Boolean = false, large: Boolean = false, face: @Composable () -> Unit) = Row(
    (if (last) Modifier else Modifier.trailLine(40f)).fillMaxWidth().wider(10.dp).then(if (open != null) Modifier.press(onClick = open) else Modifier).heightIn(min = Finger).padding(start = 10.dp, end = 10.dp, top = 6.dp, bottom = 8.dp),
    Arrangement.spacedBy(12.dp),
) {
    Box(Modifier.size(FACE), Alignment.Center) { face() }
    Column(Modifier.weight(1f)) {
        Text(title, style = if (large) Zh.type.label else Zh.type.body.copy(lineHeight = 19.sp, fontWeight = FontWeight(600)), maxLines = 2)
        Text(line, style = Zh.type.small, color = Zh.colors.textSecondary, maxLines = 2)
    }
}

/** The dots under a face, from [from] on down to the next one. */
@Composable
internal fun Modifier.trailLine(from: Float): Modifier {
    val color = Zh.colors.textMuted
    return drawBehind {
        val step = 5.dp.toPx()
        var y = from.dp.toPx()
        while (y <= size.height + 2.dp.toPx()) { drawCircle(color, 1.dp.toPx(), Offset(FACE.toPx() / 2, y)); y += step }
    }
}

/** Under the title: the parts that work or wait for the owner, and how many there are. */
@Composable
internal fun TrailParts(here: Here, task: Task, all: List<Task>, states: TaskStates) {
    val now = partsNow(task, all, states)
    val shown = now.take(PARTS_NOW)
    if (shown.isNotEmpty()) Column(Modifier.fillMaxWidth().padding(top = 8.dp)) {
        Text("Parts that need you or work now", style = Zh.type.small, color = Zh.colors.textMuted)
        shown.forEachIndexed { index, part -> key(part.id) {
            val state = states(part)
            val who = part.assigneeAgentId?.let(here.all::nameOf)
            val light = Zh.colors.light
            Step(part.title, rich {
                if (who != null) append("$who · ")
                if (state.tone == Tone.YOU) colored(state.text, light) else append(state.text)
            }, { here.go(TaskRoute(part.id)) }, last = index == shown.lastIndex) { StepFace(here, part, state) }
        } }
        if (now.size > shown.size) Text("And ${now.size - shown.size} more.", Modifier.padding(start = FACE + 12.dp), Zh.type.small, Zh.colors.textMuted)
    }
}

/** On a phone the way is one line with its faces until it is pressed. */
@Composable
internal fun TrailFold(here: Here, task: Task, trail: Trail, all: List<Task>, states: TaskStates, share: Float, sides: Dp) {
    if (trail.empty && partsNow(task, all, states).isEmpty()) return
    var open by rememberSaveable(task.id) { mutableStateOf(false) }
    val high = with(LocalDensity.current) { LocalWindowInfo.current.containerSize.height.toDp() }
    // The characters go over the edge of their place, so the room beside them scrolls too.
    val more = if (sides < 10.dp) 10.dp else 0.dp
    Column(Modifier.fillMaxWidth().wider(more).heightIn(max = high * share).verticalScroll(rememberScrollState()).padding(horizontal = sides + more)) {
        Row(
            Modifier.fillMaxWidth().press { open = !open }.semantics { stateDescription = if (open) "Open" else "Folded" }.heightIn(min = Finger),
            Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
        ) {
            if (!open) Row(horizontalArrangement = Arrangement.spacedBy((-7).dp)) {
                for (who in (listOfNotNull(trail.began?.agentId) + trail.above.mapNotNull { it.assigneeAgentId }).distinct().takeLast(3)) AgentFace(who, here.all.nameOf(who), size = 22.dp)
            }
            Text(trailWords(here, trail), Modifier.weight(1f), Zh.type.small, Zh.colors.textSecondary, maxLines = 2)
            Icon(if (open) Lucide.ChevronDown else Lucide.ChevronRight, size = 16.dp, color = Zh.colors.textMuted)
        }
        if (open) {
            if (!trail.empty) {
                TrailSteps(here, task, trail, states)
                TaskStep(here, task, states, current = true)
            }
            TrailParts(here, task, all, states)
        }
    }
}

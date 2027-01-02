package app.zerohead.mobile.screens.tasks

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.toggleable
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.zerohead.mobile.character.AgentFace
import app.zerohead.mobile.character.Mood
import app.zerohead.mobile.icons.Icon
import app.zerohead.mobile.icons.Lucide
import app.zerohead.mobile.lib.Job
import app.zerohead.mobile.lib.Ring
import app.zerohead.mobile.lib.TaskFilters
import app.zerohead.mobile.lib.TaskNeed
import app.zerohead.mobile.lib.TaskState
import app.zerohead.mobile.lib.TaskStates
import app.zerohead.mobile.lib.capitalize
import app.zerohead.mobile.lib.errorFirst
import app.zerohead.mobile.lib.groupByState
import app.zerohead.mobile.lib.jobState
import app.zerohead.mobile.lib.jobsOf
import app.zerohead.mobile.lib.money
import app.zerohead.mobile.lib.plainLine
import app.zerohead.mobile.lib.taskDescendants
import app.zerohead.mobile.lib.taskStatus
import app.zerohead.mobile.model.Run
import app.zerohead.mobile.model.Task
import app.zerohead.mobile.model.TaskCost
import app.zerohead.mobile.model.needsYou
import app.zerohead.mobile.parts.ControlShape
import app.zerohead.mobile.parts.Finger
import app.zerohead.mobile.parts.FoldLine
import app.zerohead.mobile.parts.Menu
import app.zerohead.mobile.parts.Option
import app.zerohead.mobile.parts.Text
import app.zerohead.mobile.parts.Tone
import app.zerohead.mobile.parts.colored
import app.zerohead.mobile.parts.corner
import app.zerohead.mobile.parts.press
import app.zerohead.mobile.parts.quiet
import app.zerohead.mobile.parts.rich
import app.zerohead.mobile.shell.Here
import app.zerohead.mobile.theme.Zh

/* What the list of tasks is made of, on a phone (`PhoneTasks`) and in a window (`DeskTasks`). */

/** Finished cards in a column of the board. The list has them all. */
internal const val CARDS_OVER = 20

/** So many later tasks are not worth folding. */
private const val FEW = 2

internal const val WAITING = "waiting"
internal val OVER = TaskNeed.OVER.name

internal val hierarchies = listOf(Option("", "All tasks"), Option("top", "Top-level only"), Option("subtasks", "Subtasks only"))

/** One part of the list. [folds]: one line with its number until it is opened. */
internal class TaskGroup(val name: String, val label: String, val tasks: List<Task>, val folds: Boolean = false)

/** What waits for the owner first, then what goes on, and each with the newest first. */
internal fun List<Task>.matching(filters: TaskFilters, states: TaskStates): List<Task> = filter(filters::matches)
    .sortedWith(compareBy<Task> { when (states(it).tone) { Tone.YOU -> 0; Tone.ALIVE -> 1; else -> 2 } }.thenByDescending { it.updatedAt }.thenByDescending { it.number })

/** [shown] in the groups that the owner chose, the finished ones last and folded. With [folds] later ones may be too. */
internal fun taskGroups(here: Here, shown: List<Task>, states: (Task) -> TaskState, grouping: String, owner: String, folds: Boolean): List<TaskGroup> {
    val all = here.all
    val byNeed = groupByState(shown, states).toMap()
    val over = byNeed[TaskNeed.OVER].orEmpty()
    val open = when (grouping) {
        "flat" -> listOf(TaskGroup("flat", "", shown - over.toSet()))
        "agent" -> {
            val waiting = byNeed[TaskNeed.WAITING].orEmpty().takeIf { owner.isEmpty() }.orEmpty()
            val rest = (shown - over.toSet() - waiting.toSet()).groupBy { if (it.kind == "personal") "personal" else it.assigneeAgentId ?: it.askedAgentId ?: "unassigned" }
            val order = all.inOrder.map { it.id } + rest.keys.filter { it != "unassigned" && it != "personal" } + listOf("personal", "unassigned")
            listOf(TaskGroup(WAITING, "", waiting)) + order.distinct().mapNotNull { who ->
                rest[who]?.let { TaskGroup(who, when (who) { "personal" -> "My todos"; "unassigned" -> "Unassigned"; else -> all.nameOf(who) }, it) }
            }
        }
        else -> {
            // Folded only under something that matters more, and when that saves room.
            var calm = !folds
            (byNeed - TaskNeed.OVER).map { (need, members) ->
                val later = need == TaskNeed.PERSONAL || need == TaskNeed.NEXT
                TaskGroup(if (need == TaskNeed.WAITING) WAITING else need.name, if (need == TaskNeed.WORKING) "Working" else need.label, members, folds = later && !calm && members.size > FEW)
                    .also { if (!later && folds) calm = false }
            }
        }
    }
    return (open + TaskGroup(OVER, TaskNeed.OVER.label, over, folds = true)).filter { it.tasks.isNotEmpty() }
}

/** The list by the whole each task belongs to. Null where tasks stand one by one: in a search, for one agent, and by agent. */
internal class Jobs(here: Here, tasks: List<Task>, private val states: TaskStates) {
    private val byId = jobsOf(tasks).associateBy { it.whole.id }
    private val now = byId.mapValues { (_, job) -> jobState(job, states, here.all::nameOf) }
    val wholes = byId.values.sortedWith(
        compareBy<Job> { when (now.getValue(it.whole.id).tone) { Tone.YOU -> 0; Tone.ALIVE -> 1; else -> 2 } }
            .thenByDescending { job -> maxOf(job.whole.updatedAt, job.parts.maxOfOrNull { it.first.updatedAt } ?: 0) }.thenByDescending { it.whole.number },
    ).map { it.whole }

    fun state(task: Task): TaskState = now[task.id] ?: states(task)
    /** It has a row of its own, so that row says what it is a part of. */
    fun alone(task: Task) = task.id in byId
    fun parts(task: Task): List<Pair<Task, Int>> = byId[task.id]?.parts.orEmpty()
}

@Composable
internal fun rememberJobs(here: Here, tasks: List<Task>, states: TaskStates, apart: Boolean): Jobs? = remember(tasks, states, apart) { if (apart) null else Jobs(here, tasks, states) }

/** A whole, one line with how many of its parts are done, and the parts when that line is open. */
internal fun LazyListScope.jobRows(
    wholes: List<Task>, jobs: Jobs?, states: TaskStates, opened: String, turn: (String) -> Unit,
    row: @Composable LazyItemScope.(task: Task, state: TaskState, modifier: Modifier) -> Unit,
) {
    for (task in wholes) {
        item(task.id) { row(task, jobs?.state(task) ?: states(task), Modifier) }
        val parts = jobs?.parts(task).orEmpty()
        if (parts.isEmpty()) continue
        val name = "parts/${task.id}"
        val open = name in opened.split(',')
        val done = parts.count { it.first.status == "done" }
        item(name) { FoldLine("$done of ${parts.size} ${if (parts.size == 1) "part" else "parts"} done", open, Modifier.padding(start = 52.dp)) { turn(name) } }
        if (open) items(parts, { it.first.id }) { (part, depth) -> row(part, states(part), Modifier.padding(start = (26 + 22 * minOf(depth, 3)).dp)) }
    }
}

/** The names in these words, with [name] added or taken out. */
internal fun String.turned(name: String): String = split(',').let { if (name in it) it - name else it + name }.filter { it.isNotEmpty() }.joinToString(",")

/** "Only “labels”, High priority": what the list is narrowed to, beside whose tasks it has. */
internal fun filterWords(here: Here, filters: TaskFilters): String = "Only " + listOfNotNull(
    filters.title.trim().takeIf { it.isNotEmpty() }?.let { "“$it”" }, filters.status.takeIf { it.isNotEmpty() }?.let(::taskStatus),
    filters.priority.takeIf { it.isNotEmpty() }?.let { "${capitalize(it)} priority" },
    filters.project.takeIf { it.isNotEmpty() }?.let { id -> if (id == "none") "No project" else here.all.projects.value.orEmpty().firstOrNull { it.id == id }?.name },
    hierarchies.firstOrNull { it.value == filters.hierarchy && filters.hierarchy.isNotEmpty() }?.label,
).joinToString(", ")

@Composable
internal fun LazyItemScope.moving(): Modifier = if (Zh.still) Modifier else Modifier.animateItem()

/** Whose tasks are listed: one quiet word beside the title, with everybody behind it. */
@Composable
internal fun Whose(here: Here, owner: String, choose: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    val word = when (owner) {
        "" -> "Everyone"
        "personal" -> "My todos"
        "unassigned" -> "Nobody yet"
        else -> here.all.nameOf(owner)
    }
    Box {
        Row(
            Modifier.press { open = true }.semantics { contentDescription = "Whose tasks: $word" }.heightIn(min = Finger).padding(horizontal = 8.dp),
            Arrangement.spacedBy(6.dp), Alignment.CenterVertically,
        ) {
            Text(word, Modifier.weight(1f, fill = false), Zh.type.quiet, if (Zh.desk) Zh.colors.text else Zh.colors.textSecondary, maxLines = 1)
            Icon(Lucide.ChevronDown, size = 16.dp, color = Zh.colors.textMuted)
        }
        if (open) Menu("Whose tasks", { open = false }) {
            @Composable
            fun Who(id: String, name: String, face: @Composable () -> Unit) = Row(
                Modifier.fillMaxWidth().press { open = false; choose(id) }.semantics { if (owner == id) selected = true }.heightIn(min = if (Zh.desk) 38.dp else 48.dp).padding(horizontal = 8.dp),
                Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
            ) {
                Box(Modifier.size(28.dp), Alignment.Center) { face() }
                Text(name, Modifier.weight(1f), Zh.type.body.copy(lineHeight = 20.sp, fontWeight = FontWeight(if (owner == id) 600 else 400)))
                Box(Modifier.width(15.dp)) { if (owner == id) Icon(Lucide.Check, size = 15.dp) }
            }
            Who("", "Everyone") { Icon(Lucide.Users, size = 19.dp, color = Zh.colors.textSecondary) }
            Who("personal", "My todos") { Icon(Lucide.User, size = 19.dp, color = Zh.colors.textSecondary) }
            for (agent in here.all.inOrder) Who(agent.id, agent.name) { AgentFace(agent.id, agent.name, mood = Mood.IDLE, size = 26.dp) }
            Who("unassigned", "Nobody yet") { Icon(Lucide.CircleDashed, size = 19.dp, color = Zh.colors.textSecondary) }
        }
    }
}

/** "4 min", "3 h", "2 days": short enough for the end of a row. */
private fun shortSince(ms: Long, now: Long): String? {
    val min = maxOf(0, (now - ms) / 60_000)
    val days = min / (24 * 60)
    return when {
        ms == 0L -> null
        min < 1 -> "Now"
        min < 60 -> "$min min"
        days < 1 -> "${min / 60} h"
        else -> "$days ${if (days == 1L) "day" else "days"}"
    }
}

/** What a row says of its task. */
internal class TaskWords(
    /** An agent, a team, or nobody. */
    val who: String?,
    /** The state, and what happens now. */
    val line: AnnotatedString,
    /** For how long it has been so. */
    val since: String?,
    val price: String?,
    /** An agent works on it now. */
    val alive: Boolean,
    /** All of it for a screen reader, with whose it is. */
    val said: String,
    /** "Part of Launch page". */
    val whole: String?,
)

@Composable
internal fun taskWords(here: Here, task: Task, state: TaskState, runs: List<Run>, cost: TaskCost?): TaskWords {
    val all = here.all
    val person = task.kind == "personal"
    val who = task.assigneeAgentId?.let(all::nameOf)
    val team = all.teams.value.orEmpty().firstOrNull { it.id == task.assigneeTeamId }?.name
    val asked = all.approvals.value.orEmpty().firstOrNull { it.taskId == task.id && it.status == "pending" }
    val question = all.inbox.value?.items.orEmpty().firstOrNull { it.needsYou && it.taskId == task.id }
    val going = runs.firstOrNull { it.status == "running" }.takeIf { state.tone == Tone.ALIVE }
    val colors = Zh.colors
    val desk = Zh.desk
    // An unknown price is said, and never as nothing.
    val price = cost?.costE7?.let { money(it) + if (cost.unpriced) "+" else "" } ?: "No price".takeIf { cost?.unpriced == true }

    val whole = all.tasks.value.orEmpty().firstOrNull { it.id == task.parentTaskId && it.kind != "chat" }?.let { "Part of ${it.title}" }
    // Which part of it asks, by name.
    val below = if (state.tone == Tone.YOU && asked == null && question == null) taskDescendants(all.tasks.value.orEmpty(), task.id) else emptySet()
    val asks = if (below.isEmpty()) null else (all.approvals.value.orEmpty().filter { it.status == "pending" }.map { it.taskId } + all.inbox.value?.items.orEmpty().filter { it.needsYou }.map { it.taskId })
        .firstOrNull { it in below }?.let { id -> all.tasks.value.orEmpty().firstOrNull { it.id == id } }

    val detail = when {
        state.failed -> errorFirst(runs.firstOrNull { it.status == "failed" }?.error)
        state.tone != Tone.YOU -> null
        asked != null -> asked.title
        question != null -> question.title
        task.status == "in_review" -> task.reviewAsk ?: plainLine(runs.firstOrNull { it.status == "succeeded" }?.resultText.orEmpty())
        asks != null -> "${asks.assigneeAgentId?.let(all::nameOf) ?: "somebody"} asks, for “${asks.title}”"
        else -> null
    }?.trim()?.ifEmpty { null }
    val line: AnnotatedString = when {
        going != null -> AnnotatedString(RunLiveWords(here, going).removeSuffix("."))
        detail != null || state.tone == Tone.YOU -> rich {
            if (state.tone == Tone.YOU) colored(state.text, colors.light) else append(state.text)
            if (detail != null) append(": $detail")
        }
        else -> AnnotatedString(
            listOfNotNull(
                // The name of its group says "Next" already.
                if (!task.open) taskStatus(task.status) else state.text.takeUnless { desk && who != null && it == "Next up" },
                if (person) null else who ?: team?.let { "Given to $it" },
                all.projects.value.orEmpty().firstOrNull { it.id == task.projectId }?.name,
                "${capitalize(task.priority)} priority".takeIf { task.priority == "high" || task.priority == "urgent" },
                // A window has the price at the end of the row, and room for the number.
                if (desk) "Task ${task.number}" else price,
            ).joinToString(" · "),
        )
    }
    val since = shortSince(if (going != null) going.startedAt ?: going.createdAt else if (state.tone == Tone.YOU) asked?.createdAt ?: question?.createdAt ?: task.updatedAt else task.updatedAt, all.now)
        // What comes later has not begun.
        .takeUnless { desk && task.open && state.tone == Tone.NONE && !state.failed }
    val name = who ?: team
    return TaskWords(name, line, since, price, state.tone == Tone.ALIVE, listOfNotNull(task.title, name ?: "You".takeIf { person }, line.text, whole, since, price.takeIf { desk }).joinToString(", "), whole)
}

/** Whoever has the task, acting out how it goes. */
@Composable
internal fun TaskFace(task: Task, state: TaskState, who: String?, size: Dp = 37.dp) = AgentFace(
    task.assigneeAgentId, who ?: "?",
    ring = when (state.tone) { Tone.YOU -> Ring.YOU; Tone.ALIVE -> Ring.WORKING; else -> null },
    mood = if (state.failed) Mood.FAILED else if (!task.open && state.tone != Tone.YOU) Mood.IDLE else null, size = size,
)

/** The tick of a todo of his own. */
@Composable
internal fun TodoTick(task: Task, enabled: Boolean, modifier: Modifier = Modifier, move: (String) -> Unit) {
    val colors = Zh.colors
    val done = task.status == "done"
    Box(
        modifier.size(if (Zh.desk) 40.dp else 44.dp).clip(ControlShape).toggleable(done, enabled = enabled, role = Role.Checkbox) { move(if (it) "done" else "todo") }
            .semantics { contentDescription = if (done) "Reopen ${task.title}" else "Mark ${task.title} as done" },
        Alignment.Center,
    ) {
        val shape = corner(7.dp)
        Box(Modifier.size(22.dp).background(if (done) colors.text else Color.Transparent, shape).border(2.dp, if (done) colors.text else colors.fieldLine, shape), Alignment.Center) {
            if (done) Icon(Lucide.Check, size = 16.dp, color = colors.page)
        }
    }
}

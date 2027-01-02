package app.zerohead.mobile.screens.tasks

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.zerohead.mobile.desktop.Near
import app.zerohead.mobile.desktop.OpenRow
import app.zerohead.mobile.desktop.idOf
import app.zerohead.mobile.desktop.standsBeside
import app.zerohead.mobile.icons.Lucide
import app.zerohead.mobile.lib.TaskFilters
import app.zerohead.mobile.lib.TaskState
import app.zerohead.mobile.lib.capitalize
import app.zerohead.mobile.lib.taskStatuses
import app.zerohead.mobile.lib.trackerProvider
import app.zerohead.mobile.model.Run
import app.zerohead.mobile.model.Task
import app.zerohead.mobile.model.TaskCost
import app.zerohead.mobile.model.TaskTrackerLink
import app.zerohead.mobile.parts.Actions
import app.zerohead.mobile.parts.Badge
import app.zerohead.mobile.parts.CardShape
import app.zerohead.mobile.parts.Chip
import app.zerohead.mobile.parts.ControlShape
import app.zerohead.mobile.parts.Empty
import app.zerohead.mobile.parts.FoldLine
import app.zerohead.mobile.parts.IconButton
import app.zerohead.mobile.parts.Input
import app.zerohead.mobile.parts.Inset
import app.zerohead.mobile.parts.Loaded
import app.zerohead.mobile.parts.LocalSides
import app.zerohead.mobile.parts.NeedsHead
import app.zerohead.mobile.parts.Note
import app.zerohead.mobile.parts.Option
import app.zerohead.mobile.parts.OutlineButton
import app.zerohead.mobile.parts.PlainButton
import app.zerohead.mobile.parts.QuietHead
import app.zerohead.mobile.parts.Screen
import app.zerohead.mobile.parts.Select
import app.zerohead.mobile.parts.StateWords
import app.zerohead.mobile.parts.Text
import app.zerohead.mobile.parts.TitleLine
import app.zerohead.mobile.parts.Tone
import app.zerohead.mobile.parts.Trouble
import app.zerohead.mobile.parts.Wide
import app.zerohead.mobile.parts.live
import app.zerohead.mobile.parts.press
import app.zerohead.mobile.screens.work.rememberRoutines
import app.zerohead.mobile.shell.Here
import app.zerohead.mobile.theme.Zh

private const val WEEK = "week"

private val KeptFilters = listSaver<TaskFilters, String>(
    { listOf(it.status, it.owner, it.project, it.title, it.priority, it.hierarchy) }, { TaskFilters(it[0], it[1], it[2], it[3], it[4], it[5]) },
)

@Composable
internal fun DeskTasks(here: Here) = BoxWithConstraints { TasksPage(here, maxWidth) }

/**
 * Tasks in a window: what needs the owner, what goes on, and what comes next, open on the page. What is
 * over and what comes every week are one line each. The board shows the same tasks by their status.
 */
@Composable
private fun TasksPage(here: Here, room: Dp) {
    val all = here.all
    var board by rememberSaveable { mutableStateOf(false) }
    var filters by rememberSaveable(stateSaver = KeptFilters) { mutableStateOf(TaskFilters()) }
    /** Only what waits for the owner. */
    var waiting by rememberSaveable { mutableStateOf(false) }
    var more by rememberSaveable { mutableStateOf(false) }
    /** The names of the groups that were opened. */
    var opened by rememberSaveable { mutableStateOf("") }
    var addTodo by remember { mutableStateOf<String?>(null) }
    val list = rememberLazyListState()
    /** What was unfolded just now. It moves up, because what it holds stands under it. */
    var unfolding by remember { mutableStateOf<String?>(null) }
    val still = Zh.still
    LaunchedEffect(unfolding) {
        val at = list.layoutInfo.visibleItemsInfo.firstOrNull { it.key == unfolding }?.index
        if (at != null) if (still) list.scrollToItem(at) else list.animateScrollToItem(at)
        unfolding = null
    }
    fun turn(name: String, item: String) {
        opened = opened.turned(name)
        if (name in opened.split(',')) unfolding = item
    }
    val grouping = here.phone.appearance.tasksGrouping
    val moves = rememberTaskMoves(here)
    val free = !moves.work.busy
    val tasks = all.tasks.value.orEmpty()
    val links = rememberTrackerLinks(here, tasks)
    val costs = rememberTaskCosts(here, tasks)
    val routines = rememberRoutines(here)
    val states = rememberTaskStates(here)
    val runs = all.runs.value.orEmpty().groupBy { it.taskId }
    val beside = here.standsBeside()
    val open = beside.idOf<TaskRoute> { it.id }

    val searched = waiting || filters.copy(owner = "") != TaskFilters()
    val matching = tasks.matching(filters, states)
    val waits = matching.filter { states(it).tone == Tone.YOU }
    val shown = if (waiting) waits else matching
    val jobs = rememberJobs(here, tasks, states, apart = searched || filters.owner.isNotEmpty() || grouping == "agent")
    val clear = { filters = TaskFilters(owner = filters.owner); waiting = false }
    val wide = room >= 680.dp
    val words = room >= 440.dp

    @Composable
    fun Top() {
        TitleLine("Tasks") {
            Box(Modifier.weight(1f, fill = false)) { Whose(here, filters.owner) { filters = filters.copy(owner = it) } }
            Inset(
                listOf(Option("list", if (words) "List" else "", "List", icon = Lucide.List.takeIf { !words }), Option("board", if (words) "Board" else "", "Board", icon = Lucide.Columns3.takeIf { !words })),
                if (board) "board" else "list", { board = it == "board" }, quiet = true,
            )
            IconButton(
                Lucide.SlidersHorizontal, if (searched) "More filters (on)" else "More filters",
                Modifier.background(if (more || searched) Zh.colors.current else Color.Transparent, ControlShape), color = Zh.colors.textSecondary,
            ) { more = !more }
        }
        if (searched && !more) Row(verticalAlignment = Alignment.CenterVertically) {
            Note(if (waiting && filters.copy(owner = "") == TaskFilters()) "Only what needs you" else filterWords(here, filters) + if (waiting) ", what needs you" else "", Modifier.weight(1f, fill = false))
            PlainButton("Clear filters", onClick = clear)
        }
    }

    @Composable
    fun MoreFilters() {
        if (!more) return
        val fields: List<@Composable (Modifier) -> Unit> = listOf(
            { Box(it) { Input(filters.title, { filters = filters.copy(title = it) }, "Filter by title or number", placeholder = "Title or #42") } },
            { Select("Status", listOf(Option("", "Any status")) + statusOptions, filters.status, { filters = filters.copy(status = it) }, it) },
            { Select("Priority", listOf(Option("", "Any priority")) + priorityOptions, filters.priority, { filters = filters.copy(priority = it) }, it) },
            { Select("Project", listOf(Option("", "Any project"), Option("none", "No project")) + all.projects.value.orEmpty().map { Option(it.id, it.name) },
                filters.project, { filters = filters.copy(project = it) }, it) },
            { Select("Subtasks", hierarchies, filters.hierarchy, { filters = filters.copy(hierarchy = it) }, it) },
        )
        Column(Modifier.padding(top = 8.dp, bottom = 10.dp), Arrangement.spacedBy(8.dp)) {
            val lines = if (wide) listOf(fields) else if (words) listOf(fields.take(1)) + fields.drop(1).chunked(2) else fields.map { listOf(it) }
            for (line in lines) Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) { for (field in line) field(Modifier.weight(1f)) }
            Actions {
                Chip("Only what needs you", waiting, role = Role.Checkbox) { waiting = !waiting }
                if (!board) for ((by, label) in listOf("state" to "By what it needs", "agent" to "By agent", "flat" to "All together")) {
                    Chip(label, grouping == by, role = Role.RadioButton) { here.phone.appearance.groupTasks(by) }
                }
                if (searched) PlainButton("Clear filters", onClick = clear)
            }
        }
    }

    if (board) {
        val columns = when {
            // One that is over can still be reached from there.
            filters.status.isNotEmpty() -> listOf(filters.status) + if (filters.status in listOf("done", "cancelled")) emptyList() else listOf("done")
            shown.any { it.status == "cancelled" } -> taskStatuses
            else -> taskStatuses - "cancelled"
        }
        Column(Modifier.fillMaxSize().padding(top = 26.dp)) {
            CompositionLocalProvider(LocalSides provides if (room < 640.dp) 20.dp else 44.dp) {
                Column(Modifier.weight(1f).padding(horizontal = LocalSides.current)) {
                    Top()
                    Column(Modifier.heightIn(max = 320.dp).verticalScroll(rememberScrollState())) {
                        MoreFilters()
                        Trouble(moves.work.error)
                    }
                    Loaded(all.tasks, "Loading your tasks.") {
                        DeskBoard(
                            columns, shown, free, empty = { if (it == "done") "Drop here to finish a task." else null }, canAdd = { it != "done" && it != "cancelled" && !waiting },
                            modifier = Modifier.weight(1f).padding(top = 12.dp), onAdd = { addTodo = it }, move = { task, to -> moves.move(task, to) },
                        ) { task -> BoardTask(here, task, states(task), links[task.id].orEmpty(), free, on = task.id == open) { moves.move(task, it) } }
                    }
                }
                TodoDock(here)
            }
        }
    } else Screen(here.onBack, state = list, dock = { TodoDock(here) }, wide = Wide.LIST) {
        item("head") {
            Top()
            MoreFilters()
            Trouble(moves.work.error)
        }
        live(all.tasks, "Loading your tasks.") {
            val groups = taskGroups(here, jobs?.wholes ?: shown, jobs?.let { it::state } ?: states, grouping, filters.owner, folds = false)
            if (tasks.isEmpty()) item("none") {
                Empty("No tasks yet", "A task is started in the chat with an agent: write what you want, or press the plus beside the box there. It is listed here while it goes on.", Lucide.ListChecks) {
                    OutlineButton("Open the chat") { here.openLead() }
                }
            } else if (shown.isEmpty()) item("none") { Note(if (filters.copy(owner = "") != TaskFilters()) "No task matches these filters." else if (waiting) "Nothing waits on you." else "No tasks here.", Modifier.padding(top = 18.dp)) }
            else if (groups.none { it.name != OVER }) item("none") { Note("Nothing is open.", Modifier.padding(top = 18.dp, bottom = 6.dp)) }

            for (group in groups) {
                // What was searched for is never hidden under a line.
                val unfolded = !group.folds || searched || group.name in opened.split(',')
                when {
                    group.name == WAITING -> item("group/$WAITING") { NeedsHead(group.tasks.size, Modifier.padding(top = 24.dp, bottom = 6.dp)) }
                    group.folds -> item("group/${group.name}") {
                        FoldLine("${group.label}, ${group.tasks.size}", unfolded, Modifier.padding(top = 16.dp)) { turn(group.name, "group/${group.name}") }
                    }
                    else -> item("group/${group.name}") {
                        if (group.label.isEmpty()) Box(Modifier.padding(top = 10.dp)) else QuietHead("${group.label}, ${group.tasks.size}", Modifier.padding(top = 24.dp, bottom = 6.dp))
                    }
                }
                if (unfolded) jobRows(group.tasks, jobs, states, opened, { turn(it, it) }) { task, state, modifier ->
                    DeskTaskRow(here, task, state, runs[task.id].orEmpty(), links[task.id].orEmpty(), costs[task.id], free, jobs?.alone(task) != false, moving().then(modifier), on = task.id == open, alone = beside == null) { moves.move(task, it) }
                }
            }
            // It has nothing to do with what was searched for.
            if (!searched) {
                val regular = WEEK in opened.split(',')
                val many = routines.value?.size ?: 0
                item(WEEK) { FoldLine(if (many > 0) "Every week, $many" else "Every week", regular, Modifier.padding(top = 6.dp)) { turn(WEEK, WEEK) } }
                if (regular) item("$WEEK/days") { DeskWeek(here) }
            }
        }
    }
    addTodo?.let { AddTodoSheet(here, it, filters.project) { addTodo = null } }
    moves.Asks()
}

@Composable
private fun DeskTaskRow(
    here: Here, task: Task, state: TaskState, runs: List<Run>, links: List<TaskTrackerLink>, cost: TaskCost?, enabled: Boolean, part: Boolean, modifier: Modifier, on: Boolean, alone: Boolean, move: (String) -> Unit,
) {
    val person = task.kind == "personal"
    val words = taskWords(here, task, state, runs, cost)
    OpenRow(
        task.title, words.line, { here.go(TaskRoute(task.id)) }, modifier, said = words.said, end = words.since, endNote = words.price, alive = words.alive, on = on, alone = alone,
        before = if (!person) null else ({ TodoTick(task, enabled, Modifier.padding(start = 10.dp, end = 2.dp), move) }),
        face = if (person) null else ({ TaskFace(task, state, words.who) }),
        under = if (links.isEmpty() && (!part || words.whole == null)) null else ({
            if (part && words.whole != null) Note(words.whole)
            if (links.isNotEmpty()) Actions(Modifier.padding(top = 4.dp)) { for (link in links) Badge("${trackerProvider(link.kind)} ${link.externalKey}") }
        }),
    )
}

/** A card of the board: what it is, what it waits for, and whose it is. Its button to move it is there for the mouse and the keyboard. */
@Composable
private fun BoardTask(here: Here, task: Task, state: TaskState, links: List<TaskTrackerLink>, enabled: Boolean, on: Boolean, move: (String) -> Unit) = Near {
    val person = task.kind == "personal"
    val project = here.all.projects.value.orEmpty().firstOrNull { it.id == task.projectId }?.name
    val who = task.assigneeAgentId?.let(here.all::nameOf) ?: here.all.teams.value.orEmpty().firstOrNull { it.id == task.assigneeTeamId }?.name
    Column(Modifier.fillMaxWidth().background(if (on) Zh.colors.current else Color.Transparent, CardShape)) {
        Column(
            Modifier.fillMaxWidth().press(shape = CardShape) { here.go(TaskRoute(task.id)) }.semantics(mergeDescendants = true) {}.padding(start = 14.dp, end = 12.dp, top = 12.dp, bottom = 4.dp),
            Arrangement.spacedBy(3.dp),
        ) {
            Text(task.title, style = Zh.type.body.copy(lineHeight = 20.sp, fontWeight = FontWeight(650)))
            if (state.tone != Tone.NONE) StateWords(state.tone, state.text)
            Note(listOfNotNull("Task ${task.number}", "${capitalize(task.priority)} priority".takeIf { task.priority != "medium" }, project).joinToString(" · "))
            here.all.tasks.value.orEmpty().firstOrNull { it.id == task.parentTaskId && it.kind != "chat" }?.let { Note("Part of ${it.title}") }
        }
        if (links.isNotEmpty()) Actions(Modifier.padding(horizontal = 14.dp, vertical = 4.dp)) { for (link in links) Badge("${trackerProvider(link.kind)} ${link.externalKey}") }
        Row(Modifier.fillMaxWidth().padding(start = 14.dp, end = 4.dp, bottom = 6.dp), Arrangement.spacedBy(9.dp), Alignment.CenterVertically) {
            if (who != null) TaskFace(task, state, who, 26.dp)
            Text(if (person) "Your own todo" else who ?: "Nobody yet", Modifier.weight(1f), Zh.type.small, Zh.colors.textSecondary, maxLines = 1)
            MoveTask(task, enabled, shy = true, move)
        }
    }
}

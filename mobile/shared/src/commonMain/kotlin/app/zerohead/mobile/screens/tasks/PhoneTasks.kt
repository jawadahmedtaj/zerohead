package app.zerohead.mobile.screens.tasks

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.zerohead.mobile.icons.Lucide
import app.zerohead.mobile.lib.TaskFilters
import app.zerohead.mobile.lib.TaskState
import app.zerohead.mobile.lib.taskStatus
import app.zerohead.mobile.lib.taskStatuses
import app.zerohead.mobile.lib.trackerProvider
import app.zerohead.mobile.model.Run
import app.zerohead.mobile.model.Task
import app.zerohead.mobile.model.TaskCost
import app.zerohead.mobile.model.TaskTrackerLink
import app.zerohead.mobile.parts.Actions
import app.zerohead.mobile.parts.Badge
import app.zerohead.mobile.parts.ControlShape
import app.zerohead.mobile.parts.Dot
import app.zerohead.mobile.parts.Empty
import app.zerohead.mobile.parts.Field
import app.zerohead.mobile.parts.FoldLine
import app.zerohead.mobile.parts.IconButton
import app.zerohead.mobile.parts.Input
import app.zerohead.mobile.parts.InputShape
import app.zerohead.mobile.parts.MainButton
import app.zerohead.mobile.parts.Menu
import app.zerohead.mobile.parts.MenuItem
import app.zerohead.mobile.parts.MenuLabel
import app.zerohead.mobile.parts.MenuLine
import app.zerohead.mobile.parts.NeedsHead
import app.zerohead.mobile.parts.Note
import app.zerohead.mobile.parts.Option
import app.zerohead.mobile.parts.OutlineButton
import app.zerohead.mobile.parts.PickRow
import app.zerohead.mobile.parts.PlainButton
import app.zerohead.mobile.parts.QuietHead
import app.zerohead.mobile.parts.Raised
import app.zerohead.mobile.parts.Screen
import app.zerohead.mobile.parts.Sheet
import app.zerohead.mobile.parts.Sides
import app.zerohead.mobile.parts.Text
import app.zerohead.mobile.parts.TextLink
import app.zerohead.mobile.parts.Tone
import app.zerohead.mobile.parts.Trouble
import app.zerohead.mobile.parts.live
import app.zerohead.mobile.parts.press
import app.zerohead.mobile.parts.quiet
import app.zerohead.mobile.parts.wider
import app.zerohead.mobile.screens.home.largeLetters
import app.zerohead.mobile.screens.work.rememberRoutines
import app.zerohead.mobile.shell.Here
import app.zerohead.mobile.theme.Zh

/**
 * Tasks on a phone: what needs the owner, then what goes on, and the rest as one line each with its
 * number. Whose tasks, and how they stand, are two quiet controls beside the title.
 */
@Composable
internal fun PhoneTasks(here: Here) {
    val all = here.all
    var board by rememberSaveable { mutableStateOf(false) }
    var title by rememberSaveable { mutableStateOf("") }
    var status by rememberSaveable { mutableStateOf("") }
    var priority by rememberSaveable { mutableStateOf("") }
    var owner by rememberSaveable { mutableStateOf("") }
    var project by rememberSaveable { mutableStateOf("") }
    var hierarchy by rememberSaveable { mutableStateOf("") }
    /** The names of the groups that were opened. */
    var opened by rememberSaveable { mutableStateOf("") }
    var searching by rememberSaveable { mutableStateOf(false) }
    var addTodo by remember { mutableStateOf<String?>(null) }
    val grouping = here.phone.appearance.tasksGrouping
    val moves = rememberTaskMoves(here)
    val tasks = all.tasks.value.orEmpty()
    val links = rememberTrackerLinks(here, tasks)
    val costs = rememberTaskCosts(here, tasks)
    val routines = rememberRoutines(here)
    val states = rememberTaskStates(here)
    val runs = all.runs.value.orEmpty().groupBy { it.taskId }

    val filters = TaskFilters(status, owner, project, title, priority, hierarchy)
    val searched = filters.copy(owner = "") != TaskFilters()
    val shown = tasks.matching(filters, states)
    val jobs = rememberJobs(here, tasks, states, apart = searched || owner.isNotEmpty() || grouping == "agent")
    val groups = taskGroups(here, jobs?.wholes ?: shown, jobs?.let { it::state } ?: states, grouping, owner, folds = true)
    val nothingOpen = groups.none { it.name != OVER }

    @Composable
    fun Line(task: Task, modifier: Modifier = Modifier, state: TaskState = states(task), part: Boolean = true) =
        PhoneTaskRow(here, task, state, runs[task.id].orEmpty(), links[task.id].orEmpty(), costs[task.id], !moves.work.busy, part, modifier) { moves.move(task, it) }

    Screen(here.onBack, dock = { TodoDock(here) }, top = 4.dp) {
        item("head") {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text("Tasks", Modifier.semantics { heading() }, Zh.type.say.copy(fontSize = 32.sp), maxLines = 1)
                Box(Modifier.weight(1f), Alignment.CenterEnd) { Whose(here, owner) { owner = it } }
                HowShown(here, board, { board = it }, searched) { searching = true }
            }
            if (searched) Row(verticalAlignment = Alignment.CenterVertically) {
                Note(filterWords(here, filters), Modifier.weight(1f))
                TextLink("Clear filters") { title = ""; status = ""; priority = ""; project = ""; hierarchy = "" }
            }
            Trouble(moves.work.error)
        }
        live(all.tasks, "Loading your tasks.") {
            if (tasks.isEmpty()) item("none") {
                Empty("No tasks yet", "A task is started in the chat with an agent: write what you want, or press the plus beside the box there. It is listed here while it goes on.", Lucide.ListChecks) {
                    OutlineButton("Open the chat") { here.openLead() }
                }
            } else if (shown.isEmpty()) item("none") { Note(if (searched) "No task matches these filters." else "No tasks here.", Modifier.padding(top = 14.dp)) }
            else if (nothingOpen && !board) item("none") { Note("Nothing is open.", Modifier.padding(top = 14.dp, bottom = 6.dp)) }

            if (board && tasks.isNotEmpty()) item("board") {
                val columns = if (status.isNotEmpty()) listOf(status) else if (shown.any { it.status == "cancelled" }) taskStatuses else taskStatuses - "cancelled"
                // It begins where there is something to see.
                val at = rememberLazyListState(columns.indexOfFirst { column -> shown.any { it.status == column } }.coerceAtLeast(0))
                LazyRow(Modifier.padding(top = 10.dp).wider(Sides), at, PaddingValues(horizontal = Sides), horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                    items(columns, key = { it }) { column ->
                        val cards = shown.filter { it.status == column }
                        val ended = column == "done" || column == "cancelled"
                        Column(Modifier.width(302.dp), Arrangement.spacedBy(8.dp)) {
                            Text("${taskStatus(column)}, ${cards.size}", Modifier.semantics { heading() }, Zh.type.label)
                            if (!ended) OutlineButton("Add todo", Modifier.fillMaxWidth(), icon = Lucide.Plus) { addTodo = column }
                            if (cards.isEmpty()) Note("No tasks here.")
                            for (task in if (ended) cards.take(CARDS_OVER) else cards) key(task.id) {
                                Raised {
                                    Line(task)
                                    MoveTask(task, !moves.work.busy) { moves.move(task, it) }
                                }
                            }
                            if (ended && cards.size > CARDS_OVER) Note("The list has ${cards.size - CARDS_OVER} more.")
                        }
                    }
                }
            } else for (group in groups) {
                // What was searched for is never hidden under a line.
                val unfolded = !group.folds || searched || group.name in opened.split(',')
                when {
                    group.name == WAITING -> item("group/$WAITING") { NeedsHead(group.tasks.size, Modifier.padding(top = 14.dp, bottom = 4.dp)) }
                    group.folds -> item("group/${group.name}") {
                        FoldLine("${group.label}, ${group.tasks.size}", unfolded, Modifier.padding(top = 10.dp)) {
                            opened = opened.turned(group.name)
                        }
                    }
                    group.label.isNotEmpty() -> item("group/${group.name}") { QuietHead("${group.label}, ${group.tasks.size}", Modifier.padding(top = 20.dp, bottom = 4.dp)) }
                }
                if (unfolded) jobRows(group.tasks, jobs, states, opened, { opened = opened.turned(it) }) { task, state, modifier -> Line(task, moving().then(modifier), state, part = jobs?.alone(task) != false) }
            }
            item("week") {
                val many = routines.value?.size ?: 0
                FoldLine(if (many > 0) "Every week, $many" else "Every week", null, Modifier.padding(top = 10.dp)) { here.go(WeekRoute) }
            }
        }
    }

    if (searching) Sheet(
        "Search and filter", { searching = false },
        out = { PlainButton("Close") { searching = false } },
        more = if (!searched) null else ({ PlainButton("Clear filters") { title = ""; status = ""; priority = ""; project = ""; hierarchy = "" } }),
        main = { MainButton(if (shown.size == 1) "Show 1 task" else "Show ${shown.size} tasks") { searching = false } },
    ) {
        Field("Title or #number") { Input(title, { title = it }, "Filter by title or number", placeholder = "Title or #42") }
        PickRow("Status", listOf(Option("", "Any status")) + statusOptions, status, { status = it })
        PickRow("Priority", listOf(Option("", "Any priority")) + priorityOptions, priority, { priority = it })
        PickRow("Project", listOf(Option("", "Any project"), Option("none", "No project")) + all.projects.value.orEmpty().map { Option(it.id, it.name) }, project, { project = it })
        PickRow("Subtasks", hierarchies, hierarchy, { hierarchy = it })
    }
    addTodo?.let { AddTodoSheet(here, it, project) { addTodo = null } }
    moves.Asks()
}

/** How the tasks stand, and the way to the search and to the week. */
@Composable
private fun HowShown(here: Here, board: Boolean, onBoard: (Boolean) -> Unit, searched: Boolean, search: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    val appearance = here.phone.appearance
    Box {
        IconButton(
            Lucide.SlidersHorizontal, if (searched) "View and filters (on)" else "View and filters",
            Modifier.background(if (searched) Zh.colors.current else Color.Transparent, ControlShape), color = Zh.colors.textSecondary, size = 20.dp,
        ) { open = true }
        if (open) Menu("View and filters", { open = false }) {
            MenuItem("Search and filter", { open = false; search() }, Lucide.Search)
            MenuItem("Every week", { open = false; here.go(WeekRoute) }, Lucide.Repeat)
            MenuLine()
            MenuLabel("Show as")
            MenuItem("List", { open = false; onBoard(false) }, Lucide.List, current = !board, check = true)
            MenuItem("Board", { open = false; onBoard(true) }, Lucide.Columns3, current = board, check = true)
            if (!board) {
                MenuLine()
                MenuLabel("Group the list")
                for ((by, label) in listOf("state" to "By what it needs", "agent" to "By agent", "flat" to "All together")) {
                    MenuItem(label, { open = false; appearance.groupTasks(by) }, current = appearance.tasksGrouping == by, check = true)
                }
            }
        }
    }
}

/** A task: its character acting out how it goes, the title, one line with what happens now, and for how long. */
@Composable
private fun PhoneTaskRow(
    here: Here, task: Task, state: TaskState, runs: List<Run>, links: List<TaskTrackerLink>, cost: TaskCost?, enabled: Boolean, part: Boolean, modifier: Modifier, move: (String) -> Unit,
) {
    val person = task.kind == "personal"
    val colors = Zh.colors
    val words = taskWords(here, task, state, runs, cost)
    val large = largeLetters

    Row(modifier.fillMaxWidth().wider(10.dp)) {
        if (person) TodoTick(task, enabled, Modifier.padding(start = 6.dp, top = 3.dp), move)
        Row(
            Modifier.weight(1f).press(shape = InputShape) { here.go(TaskRoute(task.id)) }
                .semantics { contentDescription = words.said }
                .heightIn(min = 56.dp).padding(start = if (person) 12.dp else 6.dp, end = 10.dp, top = 9.dp, bottom = 9.dp),
            Arrangement.spacedBy(12.dp),
        ) {
            if (!person) Box(Modifier.width(44.dp).heightIn(min = 40.dp), Alignment.Center) { TaskFace(task, state, words.who) }
            Column(Modifier.weight(1f)) {
                Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp)) {
                    Text(task.title, Modifier.weight(1f), Zh.type.body.copy(fontSize = 15.5.sp, lineHeight = 20.sp, fontWeight = FontWeight(650)))
                    if (!large && words.since != null) Text(words.since, style = Zh.type.small.copy(lineHeight = 20.sp), color = colors.textMuted, maxLines = 1)
                }
                Row(Modifier.padding(top = 2.dp), Arrangement.spacedBy(8.dp)) {
                    if (words.alive) Box(Modifier.heightIn(min = 20.dp), Alignment.Center) { Dot(Tone.ALIVE, size = 8.dp) }
                    Text(words.line, style = Zh.type.body.copy(fontSize = 14.sp, lineHeight = 20.sp), color = colors.textSecondary, maxLines = if (large) 4 else 2)
                }
                if (part && words.whole != null) Text(words.whole, style = Zh.type.small, color = colors.textMuted, maxLines = 1)
                if (large && words.since != null) Text(words.since, style = Zh.type.small, color = colors.textMuted)
                if (links.isNotEmpty()) Actions(Modifier.padding(top = 5.dp)) { for (link in links) Badge("${trackerProvider(link.kind)} ${link.externalKey}") }
            }
        }
    }
}

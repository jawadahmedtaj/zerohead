package app.zerohead.mobile.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.zerohead.mobile.data.Changes
import app.zerohead.mobile.data.Live
import app.zerohead.mobile.data.rememberLive
import app.zerohead.mobile.model.Task
import app.zerohead.mobile.model.needsYou

@Composable
fun rememberTasks(here: Place): Live<List<Task>> =
    rememberLive(here.computer, here.key("tasks"), Changes::tasks) { here.api.tasks() }

@Composable
fun TasksScreen(here: Place) {
    val tasks = rememberTasks(here)
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(Sides, 0.dp, Sides, 32.dp)) {
        item {
            TabTitle("Tasks", null)
            OutlineButton("New task") { here.nav.navigate(NewTaskRoute) }
        }
        live(tasks) { all ->
            // The owner's own todos are nobody's work, and are marked as his.
            val open = all.filter { it.open }.sortedByDescending { it.updatedAt }
            val done = all.filter { !it.open }.sortedByDescending { it.updatedAt }.take(30)
            if (all.isEmpty()) item { Note("No tasks yet.", Modifier.padding(top = 16.dp)) }
            for ((name, some) in listOf("Open" to open, "Finished" to done)) {
                if (some.isEmpty()) continue
                item(key = name) { Heading(name) }
                items(some, { it.id }) { task ->
                    val agent = here.agentList.firstOrNull { it.id == task.assigneeAgentId }?.name
                    ListRow(
                        title = task.title,
                        note = listOf(
                            taskStatus(task.status),
                            if (task.kind == "personal") "Yours" else agent ?: "Nobody has it",
                            whenWords(task.updatedAt),
                        ).joinToString(" · "),
                        onClick = { here.nav.navigate(TaskRoute(task.id)) },
                    )
                }
            }
        }
    }
}

/** One task: where it stands, what was said, and a box to answer. */
@Composable
fun TaskScreen(here: Place, id: String) {
    val api = here.api
    val task = rememberLive(here.computer, here.key("task/$id"), Changes::tasks) { api.task(id) }
    val comments = rememberLive(here.computer, here.key("comments/$id"), Changes::comments) { api.comments(id) }
    val runs = rememberLive(here.computer, here.key("runs/$id"), Changes::runs) { api.runs(id) }
    val work = rememberWork()
    var text by rememberSaveable { mutableStateOf("") }
    var stopping by remember { mutableStateOf(false) }

    // A chat is a task too, and has a screen of its own.
    val chat = task.value?.takeIf { it.kind == "chat" }
    LaunchedEffect(chat?.id) {
        if (chat != null) {
            val bot = here.agentList.firstOrNull { it.id == chat.assigneeAgentId }?.name ?: "Chat"
            here.nav.navigate(ChatRoute(id, bot)) { popUpTo<TaskRoute> { inclusive = true } }
        }
    }

    Page(task.value?.title ?: "Task", { here.nav.popBackStack() }) {
        live(task) { now ->
            val agent = here.agentList.firstOrNull { it.id == now.assigneeAgentId }?.name
            val going = runs.value?.firstOrNull { it.status == "running" }
            val last = runs.value?.maxByOrNull { it.createdAt }
            item {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Note(listOfNotNull("Task ${now.number}", taskStatus(now.status), agent).joinToString(" · "))
                    if (going != null) {
                        Raised {
                            ListRow("${agent ?: "An agent"} is working", going.startedAt?.let { "Started ${whenWords(it).replaceFirstChar(Char::lowercase)}" }, null, Zh.colors.water)
                            OutlineButton("Stop", enabled = !work.busy) { stopping = true }
                        }
                    } else if (last?.status == "failed" || last?.status == "timed_out") {
                        Raised { Fact("The last run failed", last.error ?: "It gave no reason.") }
                    }
                    for (ask in here.inbox.value?.items.orEmpty().filter { it.taskId == id && it.needsYou }) InboxRow(here, ask)
                    if (now.description.isNotBlank()) MarkdownText(now.description)
                }
            }
            comments.value?.let { all ->
                if (all.isNotEmpty()) item { Heading("What was said") }
                items(all, { it.id }) { comment ->
                    Column(Modifier.padding(vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Note("${authorName(comment.author, here.agentList)} · ${whenWords(comment.createdAt)}")
                        MarkdownText(comment.body)
                    }
                    Hairline()
                }
            }
            comments.error?.let { item { Trouble(it) } }
            // A run's own last words, when it said them there and not as a comment.
            last?.resultText?.takeIf { going == null && last.status == "succeeded" && it.isNotBlank() }?.let { result ->
                item {
                    Heading("The latest answer")
                    MarkdownText(result)
                }
            }
            item {
                Column(Modifier.padding(top = 20.dp).imePadding(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    TextBox(text, { text = it }, "Write to this task", enabled = !work.busy, lines = 2)
                    if (agent != null && now.open && now.kind != "personal") Note("Sending wakes $agent, which starts a run.")
                    MainButton("Send", Modifier.fillMaxWidth(), text.isNotBlank() && !work.busy) {
                        work.run {
                            api.comment(id, text.trim())
                            text = ""
                            comments.refresh()
                        }
                    }
                    if (!stopping) Trouble(work.error)
                    if (now.open) {
                        OutlineButton("Mark as done", Modifier.fillMaxWidth(), !work.busy) {
                            work.run {
                                api.setTaskStatus(id, "done")
                                task.refresh()
                            }
                        }
                    }
                }
            }
            if (stopping && going != null) {
                item {
                    Ask("Stop this run?", "What it did so far stays.", "Stop", work, onNo = { stopping = false }) {
                        work.run {
                            api.cancelRun(going.id)
                            stopping = false
                            runs.refresh()
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun NewTaskScreen(here: Place) {
    val work = rememberWork()
    var title by rememberSaveable { mutableStateOf("") }
    var description by rememberSaveable { mutableStateOf("") }
    var agent by rememberSaveable { mutableStateOf<String?>(null) }
    Page("New task", { here.nav.popBackStack() }) {
        item {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                TextBox(title, { title = it }, "What should be done?", enabled = !work.busy)
                TextBox(description, { description = it }, "Details", enabled = !work.busy, lines = 4)
            }
            Heading("Who does it?")
        }
        items(listOf(null) + here.agentList) { one ->
            Choice(one?.name ?: "Nobody yet", one?.title, agent == one?.id) { agent = one?.id }
        }
        item {
            Column(Modifier.padding(top = 20.dp).imePadding(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                here.agentList.firstOrNull { it.id == agent }?.let {
                    Note(if (it.status == "paused") "${it.name} is paused and starts once you resume it." else "${it.name} starts right away.")
                }
                Trouble(work.error)
                MainButton("Create task", Modifier.fillMaxWidth(), title.isNotBlank() && !work.busy) {
                    work.run {
                        val made = here.api.createTask(title.trim(), description.trim(), agent)
                        here.nav.popBackStack()
                        here.nav.navigate(TaskRoute(made.id))
                    }
                }
            }
        }
    }
}

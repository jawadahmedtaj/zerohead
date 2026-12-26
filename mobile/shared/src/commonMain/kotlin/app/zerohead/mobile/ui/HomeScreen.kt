package app.zerohead.mobile.ui

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.zerohead.mobile.data.Changes
import app.zerohead.mobile.data.rememberLive
import app.zerohead.mobile.model.Task
import app.zerohead.mobile.model.needsYou

/** What needs the owner first, then who is working. */
@Composable
fun HomeScreen(here: Place) {
    val runs = rememberLive(here.computer, here.key("runs"), Changes::runs) { here.api.runs() }
    val tasks = rememberTasks(here)
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(Sides, 0.dp, Sides, 32.dp)) {
        live(here.inbox) { inbox ->
            val needs = inbox.items.filter { it.needsYou }
            // Until both are there, "All quiet" could be wrong.
            val known = runs.value ?: return@live item { Loading() }
            val running = known.filter { it.status == "running" }
            val words = homeWords(needs.size, running, here.agentList)
            item { TabTitle(words.title, words.note) }
            if (needs.isNotEmpty()) {
                item { Heading("Needs you") }
                items(needs, { it.id }) { InboxRow(here, it) }
            }
            if (running.isNotEmpty()) {
                item { Heading("Working now") }
                items(running, { it.id }) { run ->
                    val task: Task? = tasks.value?.firstOrNull { it.id == run.taskId }
                    ListRow(
                        title = here.agentList.firstOrNull { it.id == run.agentId }?.name ?: "An agent",
                        note = task?.title ?: "Answering in its chat, or checking in",
                        onClick = task?.let { { here.nav.navigate(TaskRoute(it.id)) } },
                        dot = Zh.colors.water,
                    )
                }
            }
        }
        // The Inbox loads or says why not. Without this the runs' own trouble would go unsaid.
        runs.error?.let { item { Trouble(it) } }
    }
}

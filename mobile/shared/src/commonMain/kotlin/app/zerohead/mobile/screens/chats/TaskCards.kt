package app.zerohead.mobile.screens.chats

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.zerohead.mobile.character.AgentFace
import app.zerohead.mobile.data.chats
import app.zerohead.mobile.data.rememberUiBlocks
import app.zerohead.mobile.data.tasks
import app.zerohead.mobile.icons.Lucide
import app.zerohead.mobile.icons.Icon
import app.zerohead.mobile.lib.Ring
import app.zerohead.mobile.lib.STEP_WORDS
import app.zerohead.mobile.lib.TaskState
import app.zerohead.mobile.lib.TaskStates
import app.zerohead.mobile.lib.chatDay
import app.zerohead.mobile.lib.clockTime
import app.zerohead.mobile.lib.failureWords
import app.zerohead.mobile.lib.holdOf
import app.zerohead.mobile.lib.money
import app.zerohead.mobile.lib.spanWords
import app.zerohead.mobile.lib.taskDescendants
import app.zerohead.mobile.lib.taskStatus
import app.zerohead.mobile.model.BotConversation
import app.zerohead.mobile.model.BotEntry
import app.zerohead.mobile.model.BotTask
import app.zerohead.mobile.model.BotTaskCard
import app.zerohead.mobile.model.BotTaskPart
import app.zerohead.mobile.model.InboxItem
import app.zerohead.mobile.model.UiBlock
import app.zerohead.mobile.model.needsYou
import app.zerohead.mobile.parts.Actions
import app.zerohead.mobile.parts.Finger
import app.zerohead.mobile.parts.MarkdownText
import app.zerohead.mobile.parts.Note
import app.zerohead.mobile.parts.PlainButton
import app.zerohead.mobile.parts.StateWords
import app.zerohead.mobile.parts.Text
import app.zerohead.mobile.parts.TextLink
import app.zerohead.mobile.parts.Tone
import app.zerohead.mobile.parts.Trouble
import app.zerohead.mobile.parts.press
import app.zerohead.mobile.parts.rememberWork
import app.zerohead.mobile.screens.inbox.InboxAnswer
import app.zerohead.mobile.screens.tasks.OUT_OF_TIME
import app.zerohead.mobile.screens.tasks.StopTask
import app.zerohead.mobile.screens.tasks.Stopping
import app.zerohead.mobile.screens.tasks.TaskRoute
import app.zerohead.mobile.screens.tasks.rememberTaskStates
import app.zerohead.mobile.screens.work.RoutineRoute
import app.zerohead.mobile.shared.Gallery
import app.zerohead.mobile.shared.UiBlocks
import app.zerohead.mobile.shell.Here
import app.zerohead.mobile.theme.Zh

/** One list for the conversation, never a request for every result. Only show a block with the
 * exact answer or question the computer gave this chat, never just because its task matches. */
internal class TaskCards(val states: TaskStates, blocks: List<UiBlock>) {
    val byTask = blocks.groupBy { it.taskId }
    val byQuestion = blocks.filter { it.inboxItemId != null }.groupBy { it.inboxItemId }
}

@Composable
internal fun rememberTaskCards(here: Here, entries: List<BotEntry>): TaskCards? {
    if (!here.levels.hasTasksInChat || entries.none { it.taskCard != null }) return null
    val states = rememberTaskStates(here)
    val blocks = rememberUiBlocks(here, ask = entries.any { it.taskCard != null && (it.kind == "result" || it.taskCard.asks.isNotEmpty() || it.taskCard.partsNeed > 0) })
    return remember(states, blocks.value) { TaskCards(states, blocks.value.orEmpty()) }
}

private fun endWords(end: String) = when (end) {
    "review" -> "In review"
    else -> taskStatus(end)
}

@Composable
internal fun ChatTask(
    here: Here, cards: TaskCards, chat: BotConversation, entry: BotEntry, task: BotTask, card: BotTaskCard,
    writable: Boolean, refresh: () -> Unit, reply: () -> Unit,
) {
    val open = { here.go(TaskRoute(task.id)) }
    val agent = chat.agentId
    val result = entry.kind == "result"
    val state = cards.states.card(task, agent, card.state, card.ended)
    if (card.givenAway || !card.newest) {
        val to = card.givenTo
        val other = to?.let { id -> here.all.bots.value?.bots?.find { it.agentId == id } }
        val words = when {
            card.givenAway -> to?.let { "Given to ${here.all.nameOf(it)}" } ?: "Reassigned"
            result && card.ended != null -> endWords(card.ended)
            else -> state.text
        }
        TextLink("${task.title} · $words") {
            if (other?.taskId != null) here.openChat(other.taskId, other.name) else open()
        }
        return
    }
    val work = rememberWork()
    var stopping by remember(task.id, card.runId) { mutableStateOf(false) }
    var tried by rememberSaveable(entry.seq, card.failed?.id) { mutableStateOf(false) }
    val parts = remember(card.parts) { card.parts.flat() }
    val openParts = parts.any { it.task.status !in setOf("done", "cancelled") } || card.partsCount > card.parts.size && card.partsDone < card.partsCount
    val failed = card.ended == "failed"
    val name = here.all.nameOf(agent)
    val title = if (result && card.ended != null) "The result of ${task.title}" else task.title
    val about: @Composable () -> Unit = {
        val from = card.fromAgentId?.let { "From ${here.all.nameOf(it)}" }
        val parent = card.partOf
        if (parent != null) TextLink(if (from == null) "Part of ${parent.title}" else "$from, for ${parent.title}") { here.go(TaskRoute(parent.id)) }
        else if (from != null) Note(from)
    }
    val waits: @Composable () -> Unit = {
        if (card.wait != null) HoldLine(here, holdOf(card.wait, name, here.all.now), agent, card.wait.root, refresh)
        else if (card.waitsForOthers && card.runId == null && card.ended == null) Note(if (openParts) "Waiting for the parts" else "Waiting for other work")
    }
    Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp)) {
        Hang(if (card.ended == "done" && state.tone == Tone.NONE) Tone.DONE else state.tone, last = true) {
            Column(Modifier.fillMaxWidth().press(onClick = open).heightIn(min = Finger).padding(top = HangTop, bottom = 2.dp)) {
                Text(title, style = Zh.type.strong)
                LiveState(state, card.step)
            }
            card.routine?.let { routine -> TextLink(routine.title) { here.go(RoutineRoute(routine.id)) } }
            about()
            waits()
        }
        if (result && card.ended != null) Answer(here, cards, chat, entry, task, card)
        if (task.status == "in_review" && card.asks.isEmpty()) here.all.tasks.value.orEmpty().firstOrNull { it.id == task.id }?.reviewAsk?.let { ask ->
            Text("For you: $ask", Modifier.padding(start = 32.dp), Zh.type.strong)
        }
        for (ask in card.asks) key(ask.id) { TaskQuestion(here, cards, ask, name, refresh) }
        if (card.partsCount > 0) {
            var show by rememberSaveable(entry.seq) { mutableStateOf(!result || card.ended == null) }
            val label = "${card.partsDone} of ${card.partsCount} done" + if (card.partsNeed > 0) " · ${card.partsNeed} need${if (card.partsNeed == 1) "s" else ""} you" else ""
            CardFold(label, show, Modifier.padding(start = 32.dp)) { show = !show }
            if (show) TaskParts(here, cards, card.parts, card.partsCount)
            // A question stays within reach even when its part is folded.
            for (part in parts) if (part.ask != null) key(part.ask.id) {
                val who = part.agentId?.let(here.all::nameOf) ?: "The agent"
                TextLink("$who, for “${part.task.title}”") { here.go(TaskRoute(part.task.id)) }
                TaskQuestion(here, cards, part.ask, who, refresh)
            }
        }
        if (card.earlierCount > 0) Column(Modifier.padding(start = 32.dp), Arrangement.spacedBy(5.dp)) { Earlier(here, card) }
        if (tried && failed) Note("Asked $name to try again.")
        Actions(Modifier.padding(start = 23.dp)) {
            PlainButton("Open", onClick = open)
            if (writable && result && card.ended != null) {
                if (!failed && (entry.generation == null || entry.generation == chat.generation)) PlainButton("Reply", onClick = reply)
                if (failed && !tried && card.asks.isEmpty() && task.status !in setOf("done", "cancelled")) PlainButton("Try again", enabled = !work.busy) {
                    work.run {
                        here.api.tasks.runNow(task.id, agent)
                        tried = true
                        refresh()
                    }
                }
            }
            if (writable && (card.runId != null || openParts && task.status !in setOf("done", "cancelled"))) PlainButton("Stop") { stopping = true }
        }
        Trouble(work.error)
    }
    if (stopping) {
        val all = here.all.tasks.value.orEmpty()
        val below = taskDescendants(all, task.id)
        val running = parts.mapNotNull { if (it.runId != null && it.agentId != null) Stopping(it.runId, it.agentId) else null } +
            here.all.runs.value.orEmpty().filter { it.taskId in below && it.status == "running" }.map { Stopping(it.id, it.agentId) }
        val whole = openParts || all.any { it.id in below && it.open && it.kind != "personal" }
        StopTask(here, task.id.takeIf { whole }, card.runId?.let { Stopping(it, agent) }, running.distinctBy { it.id }, whole, { stopping = false }) {
            here.all.tasks.refresh()
            here.all.runs.refresh()
            refresh()
        }
    }
}

@Composable
private fun LiveState(state: TaskState, step: String?) {
    StateWords(state.tone, listOfNotNull(state.text, STEP_WORDS[step].takeIf { state.tone == Tone.ALIVE }).joinToString(" · "))
}

private val Hanging = Modifier.offset(x = (-9).dp)

@Composable
private fun CardFold(words: String, open: Boolean, modifier: Modifier = Modifier, toggle: () -> Unit) = Row(
    Hanging.press(onClick = toggle).then(modifier).heightIn(min = Finger).padding(horizontal = 9.dp, vertical = 6.dp),
    Arrangement.spacedBy(7.dp), Alignment.CenterVertically,
) {
    Text(words, Modifier.weight(1f, fill = false), Zh.type.button, Zh.colors.textSecondary)
    Icon(if (open) Lucide.ChevronDown else Lucide.ChevronRight, size = 16.dp, color = Zh.colors.textSecondary)
}

private fun List<BotTaskPart>.flat(): List<BotTaskPart> = flatMap { listOf(it) + it.parts.flat() }

/** Each part hangs on the line of the whole, and its own parts on a line of theirs. */
@Composable
private fun TaskParts(here: Here, cards: TaskCards, parts: List<BotTaskPart>, count: Int, depth: Int = 0) {
    Column(Modifier.fillMaxWidth()) {
        for (part in parts) key(part.task.id) {
            val name = part.agentId?.let(here.all::nameOf) ?: "Unassigned"
            val state = cards.states.card(part.task, part.agentId, part.state, part.ended)
            val ring = when (state.tone) { Tone.YOU -> Ring.YOU; Tone.ALIVE -> Ring.WORKING; else -> null }
            val content: @Composable () -> Unit = {
                Row(Modifier.fillMaxWidth().press { here.go(TaskRoute(part.task.id)) }.heightIn(min = Finger).padding(vertical = 7.dp), Arrangement.spacedBy(10.dp)) {
                    AgentFace(part.agentId, name, ring = ring, size = 30.dp)
                    Column(Modifier.weight(1f).padding(top = 4.dp)) {
                        Text(part.task.title, style = Zh.type.body.copy(fontWeight = FontWeight(500), lineHeight = 21.sp))
                        Note(name)
                        LiveState(state, part.step)
                    }
                }
                if (part.partsCount > 0) {
                    var open by rememberSaveable(part.task.id) { mutableStateOf(false) }
                    CardFold("${part.partsDone} of ${part.partsCount} done", open, Modifier.semantics { contentDescription = "Parts of ${part.task.title}" }) { open = !open }
                    if (open) TaskParts(here, cards, part.parts, part.partsCount, depth + 1)
                }
            }
            // Further in there is no width left for another line.
            if (depth < 3) Hang(if (part.ended == "done" && state.tone == Tone.NONE) Tone.DONE else state.tone, last = part === parts.last()) { content() } else content()
        }
        if (count > parts.size) Note("Open the task for the other ${count - parts.size}.", Modifier.padding(start = 32.dp))
    }
}

@Composable
private fun TaskQuestion(here: Here, cards: TaskCards, ask: InboxItem, name: String, refresh: () -> Unit) {
    val item = here.all.inbox.value?.items?.find { it.id == ask.id } ?: ask
    if (!item.needsYou) return
    val shown = cards.byQuestion[item.id].orEmpty().filter { it.kind == "decision_card" && it.status == "active" }
    when {
        item.approvalId != null -> ChatApproval(here, item.approvalId, item.title, refresh)
        shown.isNotEmpty() -> UiBlocks(here, shown)
        item.kind == "time_limit" -> { Note(OUT_OF_TIME); InboxAnswer(here, item, refresh) }
        else -> ChatQuestion(here, item, name) { here.all.inbox.refresh(); refresh() }
    }
}

@Composable
private fun Answer(here: Here, cards: TaskCards, chat: BotConversation, entry: BotEntry, task: BotTask, card: BotTaskCard) {
    val work = rememberWork()
    val run = entry.run ?: card.failed
    val words = entry.text.orEmpty()
    var whole by remember(entry.seq, words) { mutableStateOf<String?>(null) }
    val start = remember(words) { words.take(360).trimEnd { it.isWhitespace() || it.isHighSurrogate() } }
    when {
        card.failed != null -> Note("The task failed: ${failureWords(card.failed)}", color = Zh.colors.textSecondary)
        words.isNotBlank() || entry.more -> {
            MarkdownText(whole ?: if (start.length < words.trimEnd().length || entry.more) start.trimEnd('.', '…') + "…" else words)
            if (whole == null && (words.length > 360 || entry.more)) PlainButton("Show all", Hanging, enabled = !work.busy) {
                work.run { whole = if (entry.more) here.api.chats.entryText(chat.taskId, entry.seq) else words }
            } else if (whole != null) PlainButton("Show less", Hanging) { whole = null }
            Trouble(work.error)
        }
        card.ended == "failed" -> Note("It failed, and there is no result.")
        card.ended == "stopped" -> Note("It was stopped, and there is no result.")
    }
    if (entry.attachments.isNotEmpty()) Gallery(here, entry.attachments)
    val blocks = cards.byTask[task.id].orEmpty().filter { block ->
        (run != null && block.runId == run.id || entry.commentId != null && block.commentId == entry.commentId) &&
            card.asks.none { it.id == block.inboxItemId && block.status == "active" && block.kind == "decision_card" }
    }
    if (blocks.isNotEmpty()) UiBlocks(here, blocks)
    val time = if (run?.startedAt != null && run.finishedAt != null) spanWords(run.startedAt, run.finishedAt) else null
    val cost = if (card.unpriced && card.cost == 0L) "Cost unknown" else money(card.cost) + if (card.unpriced) "+" else ""
    Note(listOfNotNull(clockTime(entry.at, here.all.now), time, cost).joinToString(" · "))
}

@Composable
private fun Earlier(here: Here, card: BotTaskCard) {
    var show by rememberSaveable { mutableStateOf(false) }
    CardFold("${card.earlierCount} earlier", show) { show = !show }
    if (show) {
        for (one in card.earlier) TextLink("${chatDay(one.at, here.all.now)} · ${clockTime(one.at, one.at)} · ${endWords(one.ended)}") {
            here.go(TaskRoute(one.task.id))
        }
        if (card.earlier.size < card.earlierCount) Note("Showing the latest ${card.earlier.size}.")
    }
}

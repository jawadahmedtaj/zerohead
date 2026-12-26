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
import app.zerohead.mobile.data.rememberLive
import app.zerohead.mobile.model.Approval
import app.zerohead.mobile.model.ApprovalPayload
import app.zerohead.mobile.model.InboxItem
import app.zerohead.mobile.model.needsYou
import app.zerohead.mobile.model.toRead
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

@Composable
fun InboxScreen(here: Place) {
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(Sides, 0.dp, Sides, 32.dp)) {
        live(here.inbox) { inbox ->
            val needs = inbox.items.filter { it.needsYou }
            val toRead = inbox.items.filter { it.toRead }
            val earlier = inbox.items.filter { !it.needsYou && !it.toRead }
            item {
                TabTitle(
                    "Inbox",
                    listOfNotNull(
                        "${needs.size} ${if (needs.size == 1) "needs" else "need"} you".takeIf { needs.isNotEmpty() },
                        "${toRead.size} to read".takeIf { toRead.isNotEmpty() },
                    ).joinToString(", ").ifEmpty { "You are all caught up" } + ".",
                )
            }
            for ((name, items) in listOf("Needs you" to needs, "To read" to toRead, "Earlier" to earlier)) {
                if (items.isEmpty()) continue
                item(key = name) { Heading(name) }
                items(items, { it.id }) { InboxRow(here, it) }
            }
        }
    }
}

@Composable
fun InboxRow(here: Place, item: InboxItem) {
    ListRow(
        title = item.title,
        note = inboxNote(item, here.agentList),
        onClick = {
            val approval = item.approvalId
            here.nav.navigate(if (approval != null && item.needsYou) ApprovalRoute(approval) else ItemRoute(item.id))
        },
        dot = if (item.needsYou) Zh.colors.light else null,
    )
}

/** One Inbox item, with the answer it takes. */
@Composable
fun ItemScreen(here: Place, id: String) {
    val inbox = here.inbox
    val item = inbox.value?.items?.firstOrNull { it.id == id }
    val work = rememberWork()
    var answer by rememberSaveable { mutableStateOf("") }
    var choice by rememberSaveable { mutableStateOf<String?>(null) }

    // Opening something that is only to read is reading it.
    LaunchedEffect(item?.id, item?.toRead) {
        if (item?.toRead == true) {
            try {
                here.api.markRead(item.id)
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                // It stays unread, which is true as far as the computer knows.
            }
        }
    }

    Page(item?.title ?: "Inbox", { here.nav.popBackStack() }) {
        if (item == null) {
            live(inbox) { item { Note("This is not in the Inbox any more.") } }
            return@Page
        }
        item {
            Column(Modifier.imePadding(), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                Note(inboxNote(item, here.agentList))
                if (item.body.isNotBlank() && item.body != item.title) MarkdownText(item.body)
                val busy = work.busy
                when {
                    !item.needsYou -> if (item.doneAt != null && item.kind in ANSWERED) Note("This is settled.")
                    item.kind == "decision" -> {
                        for (option in item.options) {
                            OutlineButton(option, Modifier.fillMaxWidth(), !busy) { choice = option }
                        }
                    }
                    item.kind == "question" || item.kind == "action_needed" -> {
                        TextBox(answer, { answer = it }, "Your answer", enabled = !busy, lines = 3)
                        MainButton("Send", Modifier.fillMaxWidth(), answer.isNotBlank() && !busy) {
                            work.run {
                                here.api.answer(item.id, null, answer.trim())
                                answer = ""
                                inbox.refresh()
                                here.nav.popBackStack()
                            }
                        }
                    }
                    item.kind == "run_limit" && item.rootId != null && item.rootRevision != null -> {
                        Note("Continue lets it go on for a few more runs. Each run uses your subscription or budget.")
                        MainButton("Continue", Modifier.fillMaxWidth(), !busy) {
                            work.run {
                                here.api.continueRuns(item.rootId, item.rootRevision)
                                inbox.refresh()
                                here.nav.popBackStack()
                            }
                        }
                    }
                    else -> Note("Answer this one in zerohead on your computer. This app cannot show all of it yet.")
                }
                Trouble(work.error)
                item.taskId?.let { task ->
                    OutlineButton("Look at the work", Modifier.fillMaxWidth()) { here.nav.navigate(TaskRoute(task)) }
                }
            }
        }
    }

    val picked = choice
    if (item != null && picked != null) {
        Ask("Answer “$picked”?", item.title, "Answer", work, onNo = { choice = null }) {
            work.run {
                here.api.answer(item.id, picked, null)
                choice = null
                inbox.refresh()
                here.nav.popBackStack()
            }
        }
    }
}

private val ANSWERED = setOf("question", "action_needed", "decision", "approval", "run_limit", "team_task", "skill_proposal", "bot_file")

/**
 * One request of an agent. Approve is offered only when everything it would allow is on the
 * screen. What this app cannot show completely is answered on the computer.
 */
@Composable
fun ApprovalScreen(here: Place, id: String) {
    val approval = rememberLive(here.computer, here.key("approval/$id"), Changes::approvals) { here.api.approval(id) }
    val value = approval.value
    // In work one bot asked another for, the owner sees every word that goes out, not the summary.
    val exact = if (value?.handoff != null && value.external != null) {
        rememberLive(here.computer, here.key("payload/$id"), { false }) { here.api.approvalPayload(id) }
    } else {
        null
    }
    val work = rememberWork()
    var asked by remember { mutableStateOf<String?>(null) }

    Page(value?.title ?: "Approval", { here.nav.popBackStack() }) {
        live(approval) { request ->
            val agent = here.agentList.firstOrNull { it.id == request.agentId }?.name ?: "An agent"
            item {
                Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    Note("${approvalKind(request, agent)} · ${whenWords(request.createdAt)}")
                    ApprovalBody(request, agent, exact?.value, exact?.error)
                    exact?.error?.let { PlainButton("Load it again") { exact.refresh() } }
                    val settled = request.status != "pending"
                    val ask = request.ask
                    when {
                        settled -> Note(if (request.status == "approved") "You approved this." else "This was not approved.")
                        request.kind in ON_THE_COMPUTER ->
                            Note("Answer this one in zerohead on your computer. This app cannot show all of it yet.")
                        ask != null -> {
                            MainButton("Allow once", Modifier.fillMaxWidth(), !work.busy) { asked = "once" }
                            if (ask.canAlways) OutlineButton("Always allow", Modifier.fillMaxWidth(), !work.busy) { asked = "always" }
                            PlainButton("No", Modifier.fillMaxWidth(), !work.busy) { asked = "no" }
                        }
                        else -> {
                            val shown = exact == null || exact.value != null
                            MainButton("Approve", Modifier.fillMaxWidth(), shown && !work.busy) { asked = "yes" }
                            OutlineButton("Reject", Modifier.fillMaxWidth(), !work.busy) { asked = "reject" }
                        }
                    }
                    if (asked == null) Trouble(work.error)
                }
            }
        }
    }

    val answer = asked
    if (answer != null && value != null) {
        val (title, yes) = when (answer) {
            "once" -> "Allow this once?" to "Allow once"
            "always" -> "Always allow it?" to "Always allow"
            "no" -> "Say no?" to "Say no"
            "yes" -> "Approve this?" to "Approve"
            else -> "Reject this?" to "Reject"
        }
        Ask(title, value.title, yes, work, onNo = { asked = null; work.error = null }) {
            work.run {
                try {
                    if (value.ask != null) here.api.decideAsk(id, answer) else here.api.decide(id, approve = answer == "yes")
                } finally {
                    // Also after an error: it may have been decided on another device.
                    approval.refresh()
                    here.inbox.refresh()
                }
                asked = null
                here.nav.popBackStack()
            }
        }
    }
}

/** Not an app: the words of a thread, on their way to another conversation. */
private const val THREAD_WORDS = "__thread__"

/** Requests with more in them than this app can show. */
private val ON_THE_COMPUTER = setOf("tracker_write", "automation_change")

private fun approvalKind(approval: Approval, agent: String): String = when {
    approval.ask != null -> "$agent wants to ask ${approval.ask.botName}"
    approval.hire != null -> "$agent asks to hire an agent"
    approval.delete != null -> "$agent asks to delete an agent"
    approval.external?.connectorId == THREAD_WORDS -> "$agent wants to send text out of a thread"
    approval.external != null -> "$agent wants to use an outside app"
    else -> "$agent asks for your approval"
}

@Composable
private fun ApprovalBody(approval: Approval, agent: String, exact: ApprovalPayload?, exactError: String?) {
    approval.handoff?.let { handoff ->
        if (handoff.askedBy.isNotEmpty()) Fact("Asked by", "$agent, for ${handoff.askedBy.joinToString(", for ") { it.name }}")
        Fact("For", "Task ${handoff.taskNumber}, ${handoff.taskTitle}")
        handoff.destination?.let { Fact("Goes to", it) }
    }
    approval.external?.let { external ->
        if (external.connectorId == THREAD_WORDS) {
            Fact("Goes to", external.connectorName)
        } else {
            if (approval.handoff?.destination != external.connectorName) Fact("App", external.connectorName)
            Fact("What it does there", external.tool)
        }
        if (approval.handoff == null) {
            Exact(external.argumentsSummary)
        } else if (exact != null) {
            for (part in exact.parts) {
                part.label?.let { Note(it) }
                Exact(part.text)
            }
            if (exact.hidden) Note("A stored sign-in was in it and is not shown.")
        } else if (exactError != null) {
            Trouble("The exact words could not be loaded, so this cannot be approved yet. $exactError")
        } else {
            Loading()
        }
        Note("Approving allows exactly this, once.")
    }
    approval.hire?.let { Hire(it) }
    approval.delete?.let {
        Fact("Agent", listOf(it.name, it.title).filter(String::isNotBlank).joinToString(", "))
        Note("Approving deletes it for good, with its own memory.")
    }
    approval.ask?.let { ask ->
        Fact("Asks", ask.botName)
        Note("Every word it gets")
        Exact(ask.brief)
        ask.doneWhen?.let { Fact("Done when", it) }
        for (file in ask.files) Fact("A file goes with it", facts(file))
        Note(
            when (ask.because) {
                "other_team" -> "You are asked because it is in another team."
                "on_its_own" -> "You are asked because it works on its own."
                "program" -> "You are asked because it is a program or a web service."
                "low_trust" -> "You are asked because you trust it less."
                else -> "You are asked because your settings say so."
            },
        )
    }
    if (approval.details.isNotBlank() && approval.kind !in ON_THE_COMPUTER) MarkdownText(approval.details)
}

/** The new agent. Every setting is shown, also one this app has no words for. */
@Composable
private fun Hire(hire: JsonObject) {
    val named = listOf(
        "name" to "Name", "title" to "What it does", "reason" to "Why", "adapter" to "Runs on", "model" to "Model",
        "trust" to "Trust", "team_name" to "Team", "instructions" to "First instructions",
    )
    for ((field, label) in named) {
        val value = (hire[field] as? JsonPrimitive)?.contentOrNull ?: continue
        Fact(label, if (field == "adapter" || field == "trust") value.replace('_', ' ') else value)
    }
    val seconds = (hire["heartbeat_interval_s"] as? JsonPrimitive)?.contentOrNull?.toLongOrNull()
    if (seconds != null) Fact("Checks in by itself", "Every ${if (seconds % 3600 == 0L) "${seconds / 3600} h" else "${maxOf(1, seconds / 60)} min"}. Each time is a run.")
    val rest = JsonObject(hire - named.map { it.first }.toSet() - "heartbeat_interval_s" - "agent_id")
    if (rest.isNotEmpty()) Fact("Other settings", facts(rest))
    Note("Approving makes it paused. It starts when you resume it.")
}

private fun facts(fields: JsonObject): String =
    fields.entries.joinToString("\n") { (name, value) -> "${name.replace('_', ' ')}: ${(value as? JsonPrimitive)?.contentOrNull ?: value}" }

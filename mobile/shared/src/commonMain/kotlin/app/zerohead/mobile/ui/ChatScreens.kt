package app.zerohead.mobile.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.zerohead.mobile.data.Changes
import app.zerohead.mobile.data.newKey
import app.zerohead.mobile.data.rememberLive
import app.zerohead.mobile.model.BotEntry
import app.zerohead.mobile.model.BotPage
import app.zerohead.mobile.model.needsYou
import kotlinx.coroutines.CancellationException

/** Every bot with its threads. */
@Composable
fun ChatsScreen(here: Place) {
    val bots = rememberLive(here.computer, here.key("bots"), Changes::bots) { here.api.bots() }
    val work = rememberWork()
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(Sides, 0.dp, Sides, 32.dp)) {
        item {
            TabTitle("Chats", null)
            Trouble(work.error)
        }
        live(bots) { list ->
            if (!list.ready) item { Note("Chats are not ready on the computer. Restart zerohead there.") }
            else if (list.bots.isEmpty()) item { Note("No bots yet. Make one in zerohead on your computer.") }
            for (bot in list.bots) {
                item(key = bot.agentId) {
                    ListRow(
                        title = bot.name,
                        note = listOfNotNull(botState(bot.state), bot.preview?.text?.takeIf { it.isNotBlank() } ?: bot.title.takeIf { it.isNotBlank() })
                            .joinToString(" · "),
                        dot = stateColor(bot.state),
                        onClick = {
                            work.run {
                                val chat = bot.taskId ?: here.api.openBot(bot.agentId).taskId
                                here.nav.navigate(ChatRoute(chat, bot.name))
                            }
                        },
                        trailing = unread(bot.unread, bot.lastAt),
                    )
                }
                items(bot.threads, { it.taskId }) { thread ->
                    Column(Modifier.padding(start = 24.dp)) {
                        ListRow(
                            title = thread.title,
                            note = threadState(thread.state),
                            dot = stateColor(thread.state),
                            onClick = { here.nav.navigate(ChatRoute(thread.taskId, bot.name)) },
                            trailing = unread(thread.unread, thread.lastAt),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun stateColor(state: String) = when (state) {
    "needs", "failed" -> Zh.colors.light
    "working" -> Zh.colors.water
    "done" -> Zh.colors.done
    else -> Zh.colors.line
}

private fun unread(count: Long, at: Long?): @Composable RowScope.() -> Unit = {
    Column(horizontalAlignment = Alignment.End) {
        at?.takeIf { it > 0 }?.let { Note(whenWords(it)) }
        if (count > 0) Text("$count new", style = Zh.type.small.copy(color = Zh.colors.text, fontWeight = Zh.type.strong.fontWeight))
    }
}

/** One conversation. The newest is at the bottom, and stays in view while the reader is there. */
@Composable
fun ChatScreen(here: Place, task: String, bot: String) {
    val api = here.api
    val page = rememberLive(here.computer, here.key("chat/$task"), { Changes.chat(it, task) }) { api.entries(task) }
    // Pages the reader went back to. The newest page keeps changing, these do not.
    var older by remember(task) { mutableStateOf<List<BotEntry>>(emptyList()) }
    var hasOlder by remember(task) { mutableStateOf<Boolean?>(null) }
    var text by rememberSaveable(task) { mutableStateOf("") }
    // Of the message in the box. It changes only when that one is through, so trying again after a
    // lost answer never sends it twice.
    var key by rememberSaveable(task) { mutableStateOf(newKey()) }
    var stopping by remember { mutableStateOf(false) }
    val sending = rememberWork()
    val loading = rememberWork()
    val list = rememberLazyListState()
    val now = page.value

    // The first entry of the list is the newest, so a place of 0 is the bottom.
    val newest = now?.entries?.lastOrNull()?.seq
    LaunchedEffect(newest) {
        if (newest == null) return@LaunchedEffect
        if (list.firstVisibleItemIndex <= 2) list.scrollToItem(0)
        val chat = page.value?.chat ?: return@LaunchedEffect
        if (chat.lastSeq > chat.lastReadSeq) {
            try {
                api.readChat(task, newest)
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                // It stays unread.
            }
        }
    }

    Column(Modifier.fillMaxSize().imePadding()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            GlyphButton(Icons.Back, "Back") { here.nav.popBackStack() }
            Column(Modifier.weight(1f)) {
                Text(bot, Modifier.semantics { heading() }, style = Zh.type.strong, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (now?.chat?.isMain == false) Text(now.chat.title, style = Zh.type.small, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (now?.chat?.reply != null) GlyphButton(Icons.Stop, "Stop $bot") { stopping = true }
        }
        Hairline()
        LazyColumn(
            Modifier.weight(1f).fillMaxWidth(),
            list,
            PaddingValues(Sides, 16.dp),
            reverseLayout = true,
            verticalArrangement = Arrangement.spacedBy(18.dp, Alignment.Bottom),
        ) {
            if (now == null) {
                live(page) {}
                return@LazyColumn
            }
            item(key = "now") { ChatNow(here, now, bot, page.error, sending) { seq -> sending.run { api.retryChat(task, seq); page.refresh() } } }
            val known = now.entries.map { it.seq }.toSet()
            val all = (older.filter { it.seq !in known } + now.entries).filter { it.drawn }.asReversed()
            items(all, { it.seq }) { Entry(here, task, it, bot) }
            val first = (older.firstOrNull() ?: now.entries.firstOrNull())?.seq
            if ((hasOlder ?: now.hasBefore) && first != null) {
                item(key = "older") {
                    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
                        PlainButton("Show older messages", enabled = !loading.busy) {
                            loading.run {
                                val before: BotPage = api.entries(task, first)
                                // The newest page moves on, so what it held is kept here too.
                                val together = (before.entries + older + now.entries).associateBy { it.seq }
                                older = together.values.sortedBy { it.seq }
                                hasOlder = before.hasBefore
                            }
                        }
                        Trouble(loading.error)
                    }
                }
            }
        }
        Hairline()
        val closed = now?.chat?.closed
        if (closed != null) {
            Note(
                when (closed) {
                    "archived" -> "$bot is archived. You can read this chat, but not write in it."
                    else -> "You can read this chat, but not write in it."
                },
                Modifier.padding(Sides),
            )
        } else {
            Row(Modifier.fillMaxWidth().padding(12.dp, 8.dp, 6.dp, 8.dp), verticalAlignment = Alignment.Bottom) {
                TextBox(text, { text = it }, "Message $bot", Modifier.weight(1f), !sending.busy, grows = true)
                GlyphButton(Icons.Send, "Send", text.isNotBlank() && now != null && !sending.busy) {
                    val generation = now?.chat?.generation ?: return@GlyphButton
                    sending.run {
                        try {
                            api.send(task, generation, key, text.trim())
                            text = ""
                            key = newKey()
                            list.scrollToItem(0)
                        } finally {
                            page.refresh()
                        }
                    }
                }
            }
        }
    }
    if (stopping) {
        Ask("Stop $bot?", "What it wrote and did so far stays.", "Stop", sending, onNo = { stopping = false }) {
            sending.run {
                api.stopChat(task)
                stopping = false
                page.refresh()
            }
        }
    }
}

/** What stands under the newest message: what the bot does now, or what it waits for. */
@Composable
private fun ChatNow(here: Place, page: BotPage, bot: String, error: String?, sending: Work, onRetry: (Long) -> Unit) {
    val chat = page.chat
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        val wait = chat.wait
        when {
            chat.reply != null -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Dot(Zh.colors.water)
                Note("$bot is working on an answer.")
            }
            wait != null -> Note(waitWords(wait.why, bot))
        }
        for (ask in chat.asks.filter { it.needsYou }) InboxRow(here, ask)
        chat.retrySeq?.let { seq -> OutlineButton("Try again", enabled = !sending.busy) { onRetry(seq) } }
        Trouble(sending.error)
        Trouble(error)
    }
}

private val BotEntry.drawn: Boolean get() = kind != "taken_back"

@Composable
private fun Entry(here: Place, task: String, entry: BotEntry, bot: String) {
    var whole by remember(entry.seq) { mutableStateOf<String?>(null) }
    val work = rememberWork()
    val text = whole ?: entry.text
    val body: @Composable () -> Unit = {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            if (!text.isNullOrBlank()) MarkdownText(text)
            if (entry.more && whole == null) {
                PlainButton("Show all of it", enabled = !work.busy) { work.run { whole = here.api.entryText(task, entry.seq) } }
                Trouble(work.error)
            }
            for (file in entry.attachments) Note("File: ${file.title}. Open it on the computer.")
        }
    }
    when (entry.kind) {
        "owner" -> Raised {
            Note("You · ${whenWords(entry.at)}" + if (entry.waiting) " · not read yet" else "")
            body()
        }
        "reply", "message", "brought", "result" -> Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Note("${if (entry.kind == "reply") bot else entryWords(entry.kind, bot)} · ${whenWords(entry.at)}")
            body()
            if (text.isNullOrBlank() && entry.attachments.isEmpty()) Note("Finished without a message.")
        }
        "failure" -> Column {
            Note(if (entry.run?.status == "cancelled") "You stopped it · ${whenWords(entry.at)}" else "It failed · ${whenWords(entry.at)}")
            entry.run?.error?.takeIf { entry.run.status != "cancelled" }?.let { Note(it) }
        }
        "request" -> {
            val approval = entry.approvalId
            ListRow("A request for you", whenWords(entry.at), approval?.let { { here.nav.navigate(ApprovalRoute(it)) } })
        }
        else -> Column {
            Note("${entryWords(entry.kind, bot)} · ${whenWords(entry.at)}")
            body()
        }
    }
}

/** An entry this app has no drawing for still says what it is. */
private fun entryWords(kind: String, bot: String): String = when (kind) {
    "message" -> "Sent here by an agent"
    "brought" -> "Brought over from a thread"
    "result" -> "A result"
    "card" -> "$bot showed a card. Open it on the computer"
    "work" -> "$bot started work"
    "handoff" -> "$bot asked another bot"
    "summary" -> "Older messages were summarised up to here"
    "reset" -> "$bot started fresh here"
    else -> "zerohead"
}

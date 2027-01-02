package app.zerohead.mobile.screens.tasks

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import app.zerohead.mobile.character.AgentFace
import app.zerohead.mobile.data.ApprovalChanges
import app.zerohead.mobile.data.RunChanges
import app.zerohead.mobile.data.TaskChanges
import app.zerohead.mobile.data.approvals
import app.zerohead.mobile.data.newKey
import app.zerohead.mobile.data.rememberLive
import app.zerohead.mobile.data.rememberRunLog
import app.zerohead.mobile.data.rememberUiBlocks
import app.zerohead.mobile.data.runs
import app.zerohead.mobile.data.skills
import app.zerohead.mobile.data.tasks
import app.zerohead.mobile.desktop.Bar
import app.zerohead.mobile.desktop.LocalDesk
import app.zerohead.mobile.desktop.LocalPane
import app.zerohead.mobile.desktop.Near
import app.zerohead.mobile.desktop.OnKey
import app.zerohead.mobile.desktop.OutState
import app.zerohead.mobile.desktop.Outgoing
import app.zerohead.mobile.desktop.Shortcut
import app.zerohead.mobile.desktop.dropFiles
import app.zerohead.mobile.desktop.shyly
import app.zerohead.mobile.icons.Lucide
import app.zerohead.mobile.lib.AnswerAsks
import app.zerohead.mobile.lib.Did
import app.zerohead.mobile.lib.Ended
import app.zerohead.mobile.lib.Handed
import app.zerohead.mobile.lib.Need
import app.zerohead.mobile.lib.Noted
import app.zerohead.mobile.lib.Ring
import app.zerohead.mobile.lib.RunStory
import app.zerohead.mobile.lib.Said
import app.zerohead.mobile.lib.Shown
import app.zerohead.mobile.lib.TalkPart
import app.zerohead.mobile.lib.TaskPress
import app.zerohead.mobile.lib.TaskStates
import app.zerohead.mobile.lib.TaskWait
import app.zerohead.mobile.lib.actorWords
import app.zerohead.mobile.lib.adapterLabel
import app.zerohead.mobile.lib.askedForBy
import app.zerohead.mobile.lib.chatDay
import app.zerohead.mobile.lib.clockTime
import app.zerohead.mobile.lib.commentHint
import app.zerohead.mobile.lib.describeRun
import app.zerohead.mobile.lib.errorFirst
import app.zerohead.mobile.lib.handedWords
import app.zerohead.mobile.lib.isOver
import app.zerohead.mobile.lib.lastSpoken
import app.zerohead.mobile.lib.nameList
import app.zerohead.mobile.lib.needsFromYou
import app.zerohead.mobile.lib.partOf
import app.zerohead.mobile.lib.partsWords
import app.zerohead.mobile.lib.roundCost
import app.zerohead.mobile.lib.roundTime
import app.zerohead.mobile.lib.saysSignedOut
import app.zerohead.mobile.lib.spanWords
import app.zerohead.mobile.lib.taskCompletionBlocker
import app.zerohead.mobile.lib.taskDescendants
import app.zerohead.mobile.lib.taskTalk
import app.zerohead.mobile.lib.taskWait
import app.zerohead.mobile.lib.text
import app.zerohead.mobile.lib.waitingFor
import app.zerohead.mobile.model.Run
import app.zerohead.mobile.model.Task
import app.zerohead.mobile.model.fell
import app.zerohead.mobile.model.needsYou
import app.zerohead.mobile.parts.Actions
import app.zerohead.mobile.parts.ConfirmSheet
import app.zerohead.mobile.parts.Dot
import app.zerohead.mobile.parts.Exact
import app.zerohead.mobile.parts.IconButton
import app.zerohead.mobile.parts.Loaded
import app.zerohead.mobile.parts.MarkdownText
import app.zerohead.mobile.parts.Menu
import app.zerohead.mobile.parts.MenuItem
import app.zerohead.mobile.parts.NeedsCard
import app.zerohead.mobile.parts.Note
import app.zerohead.mobile.parts.OutlineButton
import app.zerohead.mobile.parts.PaneButtons
import app.zerohead.mobile.parts.PlainButton
import app.zerohead.mobile.parts.Screen
import app.zerohead.mobile.parts.Selectable
import app.zerohead.mobile.parts.Sheet
import app.zerohead.mobile.parts.SheetTone
import app.zerohead.mobile.parts.StateWords
import app.zerohead.mobile.parts.Text
import app.zerohead.mobile.parts.TextLink
import app.zerohead.mobile.parts.Tone
import app.zerohead.mobile.parts.Trouble
import app.zerohead.mobile.parts.Work
import app.zerohead.mobile.parts.colored
import app.zerohead.mobile.parts.live
import app.zerohead.mobile.parts.press
import app.zerohead.mobile.parts.rememberWork
import app.zerohead.mobile.parts.rich
import app.zerohead.mobile.rpc.ApiError
import app.zerohead.mobile.screens.browser.BrowserNow
import app.zerohead.mobile.screens.browser.rememberBrowser
import app.zerohead.mobile.screens.chats.ChatApproval
import app.zerohead.mobile.screens.chats.ChatBubble
import app.zerohead.mobile.screens.chats.ChatQuestion
import app.zerohead.mobile.screens.chats.DayLine
import app.zerohead.mobile.screens.chats.Hang
import app.zerohead.mobile.screens.chats.HeadRoom
import app.zerohead.mobile.screens.chats.HoldLine
import app.zerohead.mobile.screens.chats.NewLine
import app.zerohead.mobile.screens.chats.RefusedComesBack
import app.zerohead.mobile.screens.chats.RequestCard
import app.zerohead.mobile.screens.chats.SentMessage
import app.zerohead.mobile.screens.chats.TalkBox
import app.zerohead.mobile.screens.chats.TalkFrame
import app.zerohead.mobile.screens.chats.TalkGap
import app.zerohead.mobile.screens.chats.TalkHead
import app.zerohead.mobile.screens.chats.TalkList
import app.zerohead.mobile.screens.chats.WorkingLine
import app.zerohead.mobile.screens.chats.atNewest
import app.zerohead.mobile.screens.chats.closer
import app.zerohead.mobile.screens.chats.overTalk
import app.zerohead.mobile.screens.chats.rememberDeskChat
import app.zerohead.mobile.screens.chats.rememberTaskOutbox
import app.zerohead.mobile.screens.chats.requestTitle
import app.zerohead.mobile.screens.chats.typingOnPhone
import app.zerohead.mobile.screens.inbox.InboxAnswer
import app.zerohead.mobile.screens.settings.AgentToolsRoute
import app.zerohead.mobile.screens.team.route
import app.zerohead.mobile.shared.Gallery
import app.zerohead.mobile.shared.UiBlocks
import app.zerohead.mobile.shared.rememberFiles
import app.zerohead.mobile.shell.Here
import app.zerohead.mobile.theme.Zh
import kotlinx.coroutines.flow.first

private val SLASH_COMMAND = Regex("^/[^/\\s]+(?:\\s|$)")

/** Marks a task as done, and asks first when it has subtasks that are open. */
@Composable
internal fun rememberCompletion(here: Here, task: Task, all: List<Task>, work: Work, changed: () -> Unit): () -> Unit {
    var asking by rememberSaveable(task.id) { mutableStateOf(false) }
    fun complete(include: Boolean?) {
        if (work.busy || !task.open) return
        val below = taskDescendants(all, task.id)
        if (include == null && all.any { it.id in below && it.open }) {
            asking = true
            return
        }
        val problem = taskCompletionBlocker(all, task, include == true)
        if (problem != null) {
            val (target, blocker) = problem
            work.error = "Task #${target.number} is blocked by #${blocker.number} “${blocker.title}”. Finish it first."
            return
        }
        work.run {
            val _ = here.api.tasks.setStatus(task.id, "done", include)
            asking = false
            changed()
        }
    }
    if (asking) CompleteTaskSheet(task, all, work.busy, work.error, { asking = false }, { complete(it) })
    return { complete(null) }
}

/**
 * A task as a conversation (`plan/63` §2): what was asked and answered in the order of time, the
 * newest at the bottom, with what goes on now and what needs the owner under it, and the box below.
 */
@Composable
internal fun TaskTalk(here: Here, task: Task, changed: () -> Unit) {
    val api = here.api
    val id = task.id
    val scope = here.key("task/$id")
    val comments = rememberLive(here.computer, here.key("comments/$id"), TaskChanges::comments) { api.tasks.comments(id) }
    val runs = rememberLive(here.computer, here.key("runs/$id"), RunChanges::list) { api.runs.list(id) }
    val attachments = rememberLive(here.computer, here.key("task-files/$id"), { it.name.startsWith("attachment.") }) { api.tasks.attachments(id) }
    val blocks = rememberUiBlocks(here, id)
    val approvals = rememberLive(here.computer, here.key("approvals/all"), ApprovalChanges::list) { api.approvals.all() }

    val outbox = rememberTaskOutbox(here)
    val sent = outbox.of(scope)
    val runList = runs.value.orEmpty().sortedByDescending { it.createdAt }
    val going = runList.firstOrNull { it.status == "running" }
    val last = runList.firstOrNull { it.isOver }
    val pending = here.all.approvals.value.orEmpty().filter { it.taskId == id && it.status == "pending" }
    val decisions = approvals.value.orEmpty().filter { it.taskId == id && it.status != "pending" }
    val said = comments.value.orEmpty()
    // Of the newest run that is over: its answer may stand in its log alone.
    val story: RunStory? = if (last == null) null else key(last.id) {
        val log = rememberRunLog(here, last.id).value
        val context = storyContext(here, last)
        remember(log, context) { if (log.isNullOrEmpty()) null else describeRun(log, context, leaveApprovalOut = true) }
    }
    val all = here.all.tasks.value.orEmpty().filterNot { it.id == id } + task
    val handed = all.filter { it.parentTaskId == id && it.kind != "chat" && it.id != id }
    val below = taskDescendants(all, id)
    val parts = remember(task, comments.value, decisions, runList, attachments.value, blocks.value, story, handed) {
        taskTalk(task, said, decisions, runList, attachments.value.orEmpty(), blocks.value.orEmpty(), if (last != null && story != null) mapOf(last.id to story) else emptyMap(), handed).asReversed()
    }

    val assignee = here.all.agentList.firstOrNull { it.id == task.assigneeAgentId }
    val known = here.all.known(task.assigneeAgentId)
    val who = task.assigneeAgentId?.let(here.all::nameOf)
    val asks = here.all.inbox.value?.items.orEmpty().filter { it.taskId == id && it.needsYou && it.approvalId == null }
    // What a part of it needs, or a part of a part, also stands here.
    val partRequests = here.all.approvals.value.orEmpty().filter { it.taskId in below && it.status == "pending" }
    val partAsks = here.all.inbox.value?.items.orEmpty().filter { it.taskId in below && it.needsYou && it.approvalId == null }
    val outOfTime = asks.firstOrNull { it.kind == "time_limit" }
    val questions = asks.filter { it.kind != "time_limit" }
    val states = rememberTaskStates(here)
    val stuck = states.stuck(task) && runList.none { !it.isOver }
    // Only while nothing was said after it.
    val answer = parts.filterIsInstance<Said>().firstOrNull()?.takeIf { it.by.startsWith("agent:") && it.key != "asked" }
    val reviewAsk = task.reviewAsk?.takeIf { task.status == "in_review" && going == null }
    val wants: AnswerAsks? = when {
        sent.isNotEmpty() -> null
        reviewAsk != null -> AnswerAsks(emptyList(), answer?.text.orEmpty(), reviewAsk)
        else -> answer?.takeIf { task.status == "in_review" || stuck }?.let { needsFromYou(it.text) }
    }
    val browser = rememberBrowser(here).value?.firstOrNull()?.takeIf { it.asked && it.taskId == id }
    val needsHim = browser != null || pending.isNotEmpty() || asks.isNotEmpty() || partRequests.isNotEmpty() || partAsks.isNotEmpty() || wants != null
    val spoken = lastSpoken(task, said, decisions)
    val wait = if (needsHim || !comments.settled || !runs.settled || sent.any { it.state != OutState.FAILED }) null else taskWait(
        task, spoken, runList, known, here.all.teams.value.orEmpty().firstOrNull { it.id == task.assigneeTeamId }?.name,
        here.all.projects.value.orEmpty().firstOrNull { it.id == task.projectId },
        unconnected = assignee?.let { waitingFor(it, here.all.tools.value) } != null,
        keyMissing = here.all.result?.needs.orEmpty().any { need -> need is Need.OpenRouterKey && need.agents.any { it.id == assignee?.id } },
        elsewhere = here.all.runs.value.orEmpty().any { it.agentId == assignee?.id && it.status == "running" && it.taskId != id && it.purpose != "chat" && here.all.chatOf(it.taskId) == null },
        now = here.all.now,
    )

    val list = rememberLazyListState()
    val work = rememberWork()
    val focus = remember { FocusRequester() }
    val desk = rememberDeskChat("zerohead.task_panel")
    val drafts = LocalDesk.current?.drafts
    val name = "task/$id"
    val draft = rememberTextFieldState(drafts?.get(name).orEmpty())
    if (drafts != null) LaunchedEffect(draft, name) { snapshotFlow { draft.text.toString() }.collect { drafts.set(name, it) } }
    val files = rememberFiles(here, "task-comment/$id", draft = name)
    val edit = rememberTaskEdit(id)
    var notice by rememberSaveable(id) { mutableStateOf<String?>(null) }
    var confirming by remember(id) { mutableStateOf<Pair<String, String>?>(null) }
    var stopping by remember(id) { mutableStateOf(false) }
    // The whole can be stopped at once, also a part that has not started yet.
    val openParts = here.levels.hasTasksInChat && all.any { it.id in below && it.open && it.kind != "personal" }
    val partRuns = here.all.runs.value.orEmpty().filter { it.taskId in below && it.status == "running" }
    var details by rememberSaveable(id) { mutableStateOf(false) }
    var editing by rememberSaveable(id) { mutableStateOf(false) }
    val written = draft.text.toString()
    val slash = rememberTaskSkills(here, written, assignee?.id, true)
    val caret = draft.selection.end.takeIf { draft.selection.collapsed }
    SideEffect { slash.pick.caret = caret }

    // Where he was when he left it.
    val seen = remember { TaskSeen(here.phone.platform.settings) }
    val from = rememberSaveable(id) { mutableStateOf(seen.of(id)) }.value
    var read by remember(id) { mutableStateOf(from) }
    var placed by rememberSaveable(id) { mutableStateOf(false) }
    val newest = parts.maxOf { it.at }
    val atBottom by remember(list) { derivedStateOf { list.atNewest } }
    val ready = comments.settled && runs.settled
    LaunchedEffect(ready) {
        if (!ready || placed) return@LaunchedEffect
        // What needs him stands at the bottom, so that is where it opens then.
        val first = if (from == null || needsHim) -1 else parts.indexOfLast { it.at > from && (it as? Said)?.owner != true }
        if (first >= 0) {
            list.scrollToItem(first + 1)
            val shown = snapshotFlow { list.layoutInfo }.first { layout -> layout.visibleItemsInfo.any { it.index == first + 1 } }
            val size = shown.visibleItemsInfo.first { it.index == first + 1 }.size
            // Its beginning at the top, as far as there is something under it.
            list.scrollToItem(first + 1, size - shown.viewportSize.height + shown.beforeContentPadding + shown.afterContentPadding)
        }
        placed = true
    }
    LaunchedEffect(newest, atBottom, placed, ready) {
        if (!placed || !atBottom) return@LaunchedEffect
        read = newest
        seen.set(id, newest)
    }
    MarkFailedSeen(here, runList) { runs.refresh() }

    fun latest() = list.requestScrollToItem(0)
    fun refresh() {
        comments.refresh()
        runs.refresh()
        changed()
    }
    val complete = rememberCompletion(here, task, all, work, changed)

    fun put(message: String) {
        val uploads = files.ids
        val same = said.count { it.author == "user" && it.body.trim() == message } + sent.count { it.state != OutState.FAILED && it.body == message }
        outbox.add(Outgoing(newKey(), scope, here.company.id, id, 0, message, here.all.now, 0, files = files.give(), uploads = uploads.ifEmpty { null },
            comment = true, same = same, reopen = task.status == "done" && assignee != null))
        draft.setTextAndPlaceCursorAtEnd("")
        drafts?.set(name, "")
        notice = null
        latest()
    }

    /** A command that changes something is done here, and any other goes on as a message. */
    fun command(input: String, confirmed: Boolean) = work.run {
        val answered = api.skills().execute(input, id, assignee?.id, confirm = confirmed)
        when (answered.text("kind")) {
            "dispatch_ready" -> if (!confirmed) return@run put(input)
            "confirm_required" -> return@run run { confirming = input to answered.text("summary").orEmpty() }
        }
        confirming = null
        draft.setTextAndPlaceCursorAtEnd("")
        notice = answered.text("notice")
        refresh()
    }

    fun send(words: String) {
        val message = words.trim()
        if (message.isEmpty() || work.busy || files.busy || files.failed || slash.blocked) return
        if (SLASH_COMMAND.containsMatchIn(message)) command(message, confirmed = false) else put(message)
    }

    fun toBox(message: Outgoing) {
        draft.setTextAndPlaceCursorAtEnd(listOf(message.body, draft.text.toString()).filter { it.isNotBlank() }.joinToString("\n\n"))
        files.takeBack(message.files)
        // A phone gave its files away already.
        if (message.files.isEmpty() && message.uploads != null) notice = "Add its files again."
        val _ = runCatching { focus.requestFocus() }
    }

    LaunchedEffect(comments.value, sent) { outbox.settle(scope, said) }
    val gone = sent.count { it.state == OutState.SENT }
    LaunchedEffect(gone) { if (gone > 0) { attachments.refresh(); refresh() } }
    RefusedComesBack(sent, scope, { draft.text.isBlank() && files.empty }) { refused ->
        val it = outbox.take(refused.key) ?: return@RefusedComesBack
        toBox(it)
        notice = listOfNotNull(refused.error, notice).joinToString(" ")
    }

    val facts = TaskFacts(all, runList, said, attachments.value.orEmpty(), pending)
    fun showDetails() { if (desk?.fits == true) { if (!desk.panel) desk.turnPanel() } else details = true }
    val about: @Composable () -> Unit = {
        TaskAbout(here, task, facts, edit, editing, { editing = it }, { attachments.refresh() }) { refresh() }
    }
    if (desk != null) {
        OnKey(Shortcut.PANEL) { true.also { if (desk.fits) desk.turnPanel() else details = !details } }
        OnKey(Shortcut.LATEST) { true.also { latest() } }
    }

    var over by remember { mutableStateOf(false) }
    val reading = !atBottom
    val typing = desk == null && typingOnPhone
    val room = remember { HeadRoom() }
    val canStop = going != null || partRuns.isNotEmpty() || task.open && openParts
    var menu by remember(id) { mutableStateOf(false) }
    val moved by remember(list) { derivedStateOf { list.firstVisibleItemIndex > 0 || list.firstVisibleItemScrollOffset > 0 } }
    val light = Zh.colors.light
    val more: @Composable () -> Unit = {
        if (canStop || task.open) Box {
            IconButton(Lucide.Ellipsis, "More for this task") { menu = true }
            if (menu) Menu("More for this task", { menu = false }) {
                if (task.open) MenuItem("Mark as done", { menu = false; complete() }, Lucide.Check, enabled = !work.busy)
                if (canStop) MenuItem("Stop the work", { menu = false; stopping = true }, Lucide.Square)
            }
        }
    }
    val trail = rememberTrail(here, task, partOf(task, all))
    val head: (@Composable () -> Unit)? = if (desk != null) null else ({
        val state = states(task)
        TalkHead(
            task.title,
            rich {
                val words = listOfNotNull(state.text, partsWords(handed)).joinToString(" · ")
                if (state.tone == Tone.YOU) colored(words, light) else append(words)
                if (who != null) append(" · $who")
            },
            typing || moved, room, here.onBack,
            { size -> AgentFace(task.assigneeAgentId, who ?: "Nobody", ring = when (state.tone) { Tone.YOU -> Ring.YOU; Tone.ALIVE -> Ring.WORKING; else -> null }, size = size) },
            under = { TrailFold(here, task, trail, all, states, 0.45f, 16.dp) },
        ) {
            IconButton(Lucide.PanelRight, "Details", color = Zh.colors.textSecondary, size = 19.dp) { details = true }
            more()
        }
    })
    // What needs him. In a window it stands under the head, and on a phone at the end of the talk.
    val needs: @Composable () -> Unit = {
        if (browser != null) BrowserNow(here, who)
        if (outOfTime != null) {
            Note(OUT_OF_TIME)
            InboxAnswer(here, outOfTime)
        }
        if (wants != null) {
            val title = "What ${answer?.by?.let { actorWords(it, here.all::nameOf) } ?: who ?: "the agent"} needs from you"
            val asked = @Composable {
                wants.question?.let { MarkdownText(it) }
                wants.asks.forEach { MarkdownText("• $it") }
            }
            if (desk == null) NeedsCard(title) { asked() }
            else RequestCard {
                Text(title, style = requestTitle)
                asked()
            }
        }
        for (ask in partAsks) key(ask.id) {
            val part = all.firstOrNull { it.id == ask.taskId }
            PartName(here, part)
            if (ask.kind == "time_limit") { Note(OUT_OF_TIME); InboxAnswer(here, ask) }
            else ChatQuestion(here, ask, (ask.agentId ?: part?.assigneeAgentId)?.let(here.all::nameOf) ?: "The agent") { here.all.inbox.refresh(); refresh() }
        }
        for (request in partRequests) key(request.id) {
            PartName(here, all.firstOrNull { it.id == request.taskId })
            ChatApproval(here, request.id, "${here.all.nameOf(request.agentId)} asks you") { here.all.approvals.refresh(); refresh() }
        }
        for (ask in questions) ChatQuestion(here, ask, ask.agentId?.let(here.all::nameOf) ?: who ?: "The agent") { here.all.inbox.refresh(); refresh() }
        for (request in pending) key(request.id) {
            ChatApproval(here, request.id, "${here.all.nameOf(request.agentId)} asks you") { approvals.refresh(); here.all.approvals.refresh(); refresh() }
        }
    }
    TalkFrame(desk, desk?.panel == true, { DetailsPanel({ desk?.turnPanel() }, about) }) { sides ->
        Column(Modifier.fillMaxSize().statusBarsPadding().dropFiles(!work.busy, { over = it }, files::select)) {
            if (desk != null) Column(Modifier.zIndex(1f).overTalk()) {
                val state = states(task)
                TaskHead(here, task, state.tone, listOfNotNull(state.text, partsWords(handed)).joinToString(" · "), trail, all, states, sides) {
                    more()
                    IconButton(Lucide.PanelRight, if (desk.panel) "Hide details" else "Details", key = Shortcut.PANEL) { if (desk.fits) desk.turnPanel() else details = true }
                }
                if (needsHim) {
                    val scroll = rememberScrollState()
                    Box(Modifier.partOfTheRest()) {
                        Column(Modifier.fillMaxWidth().verticalScroll(scroll).padding(start = sides, end = sides, top = 6.dp, bottom = 4.dp), Arrangement.spacedBy(10.dp)) { needs() }
                        Box(Modifier.matchParentSize()) { Bar(scroll) }
                    }
                    Text("What happened", Modifier.padding(start = sides, top = 14.dp).semantics { heading() }, Zh.type.label)
                }
            }
            TalkList(list, sides, reading, (read ?: newest) < newest, over, { latest() }, head = head, room = if (desk != null) 10.dp else if (typing) room.low else room.tall) {
                item("now") {
                    Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp)) {
                        for (message in sent) key(message.key) {
                            SentMessage(message, outbox.percent[message.key], { outbox.cancelUpload(message.key) }, { outbox.sendAgain(message.key) }) {
                                outbox.take(message.key)?.let { toBox(it) }
                            }
                        }
                        when {
                            going != null -> Column(Modifier.semantics { liveRegion = LiveRegionMode.Polite }) {
                                WorkingLine("${here.all.nameOf(going.agentId)} is working", { stopping = true })
                                Note(RunLiveWords(here, going, "Getting ready"), Modifier.padding(start = 19.dp))
                            }
                            runList.any { !it.isOver } -> Note("${here.all.nameOf(runList.first { !it.isOver }.agentId)} starts in a moment.")
                            wait != null -> WaitLine(here, task, wait, assignee?.id, { refresh() }) { editing = true; showDetails() }
                            assignee?.status == "active" && task.open && handed.any { it.open } -> {
                                val words = "${assignee.name} goes on by itself when all parts are over."
                                if (canStop) WorkingLine(words) { stopping = true } else Note(words)
                            }
                        }
                        // The last thing to do with it, so it is in sight.
                        if (going == null && task.status == "in_review" && (!needsHim || reviewAsk != null)) OutlineButton("Mark as done", enabled = !work.busy, icon = Lucide.Check) { complete() }
                        if (desk == null) needs()
                        Trouble(comments.error ?: runs.error)
                    }
                }
                if (!comments.settled) live(comments, "Loading the messages…") {}
                else itemsIndexed(parts, { _, part -> part.key }) { index, part ->
                    val now = here.all.now
                    val prior = parts.getOrNull(index + 1)
                    Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(9.dp)) {
                        val day = chatDay(part.at, now)
                        if (prior == null || chatDay(prior.at, now) != day) DayLine(day)
                        if (prior != null && from != null && prior.at <= from && part.at > from) NewLine()
                        Part(here, task, part, who, wants?.rest.takeIf { part === answer }, story.takeIf { part is Ended && part.run.id == last?.id },
                            below = parts.getOrNull(index - 1) is Handed,
                            newest = part is Ended && going == null && outOfTime == null && part.run.id == runList.firstOrNull()?.id)
                    }
                }
            }
            TalkBox(here, "Write to this task", draft, files, focus, enabled = !work.busy, offers = if (slash.unreachable) emptyList() else slash.offers({ words, caret ->
                draft.edit { replace(0, length, words); selection = TextRange(caret) }
            }) { send(it) }, dismiss = { slash.pick.settled = written }, sides = sides.takeIf { desk != null } ?: 12.dp, canSend = !slash.blocked, wordless = false, above = {
                if (slash.unreachable) Trouble(SKILL_OUT_OF_REACH)
                confirming?.let { (input, summary) ->
                    Text(summary)
                    Actions {
                        OutlineButton("Confirm", enabled = !work.busy) { command(input, confirmed = true) }
                        PlainButton("Cancel", enabled = !work.busy) { confirming = null }
                    }
                }
                Trouble(work.error)
                (notice ?: commentHint(task, known).takeIf { written.isNotBlank() })?.let { Note(it) }
            }) { send(it) }
        }
    }
    if (details && desk?.fits != true) Sheet("Details", { details = false }, lead = task.title, large = true, out = { PlainButton("Close") { details = false } }) { about() }
    if (stopping) {
        val stopped = suspend { runs.refresh(); here.all.runs.refresh(); here.all.tasks.refresh(); changed() }
        StopTask(here, task.id.takeIf { task.open && openParts }, going?.let { Stopping(it.id, it.agentId) },
            partRuns.map { Stopping(it.id, it.agentId) }, handed.any { it.open }, { stopping = false }, stopped)
    }
}

internal const val OUT_OF_TIME = "The run ran out of time. What it did so far is kept. Continue lets it go on from there."

/** The chat knows these two IDs even when a run is outside the newest hundred. */
internal data class Stopping(val id: String, val agentId: String)

/**
 * Stop for a task with open parts. Either only the run of the task itself ends, and the parts go on, or the
 * computer closes the task and all its parts together, which wakes nobody.
 */
@Composable
private fun StopWhole(here: Here, task: String, own: Stopping?, parts: List<Stopping>, close: () -> Unit, stopped: suspend () -> Unit) {
    val name = own?.let { here.all.nameOf(it.agentId) }
    val others = nameList(parts.map { here.all.nameOf(it.agentId) }.distinct())
    val now = if (parts.isEmpty()) "Nobody works on its open parts now." else "$others ${if (parts.size == 1) "works on a part" else "work on parts"} of this."
    val whole = "Stopping all of it cancels this task and its open parts. What was changed so far stays, and you can open it again."
    suspend fun all() {
        val _ = here.api.tasks.setStatus(task, "cancelled", includeSubtasks = true)
        stopped()
        close()
    }
    if (own == null) return ConfirmSheet("Stop this and its parts?", "$now $whole", "Stop all of it", close, calm = true) { all() }
    val work = rememberWork()
    Sheet("Stop the parts too?", close, now, tone = SheetTone.CALM, busy = work.busy, error = work.error,
        out = { PlainButton("Go back", enabled = !work.busy, onClick = close) },
        main = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp), horizontalAlignment = Alignment.End) {
                OutlineButton("Stop $name only", enabled = !work.busy) { work.run { endRuns(here, listOf(own)); stopped(); close() } }
                OutlineButton("Stop all of it", enabled = !work.busy) { work.run { all() } }
            }
        },
    ) { Note("With $name only, the parts go on, and $name goes on by itself when they are over. $whole") }
}

private suspend fun endRuns(here: Here, runs: List<Stopping>) {
    for (run in runs) try {
        here.api.runs.cancel(run.id)
    } catch (over: ApiError) {
        // It ended by itself meanwhile.
        if (over.code != "conflict") throw over
    }
}

/**
 * Stop without open parts, and on a computer that cannot stop a task with its parts. It ends runs and closes
 * nothing: there a part that is closed would wake the one who handed it on.
 */
@Composable
internal fun StopTask(here: Here, whole: String?, own: Stopping?, parts: List<Stopping>, open: Boolean, close: () -> Unit, stopped: suspend () -> Unit) {
    if (whole != null) return StopWhole(here, whole, own, parts, close, stopped)
    val name = own?.let { here.all.nameOf(it.agentId) }
    val later = if (open) " A part that has not started yet still starts." else ""
    suspend fun stop(runs: List<Stopping>) {
        endRuns(here, runs)
        stopped()
        close()
    }
    if (parts.isEmpty()) return ConfirmSheet("Stop $name’s run?", "It ends now. What it changed so far stays.$later", "Stop the run", close, calm = true) { stop(listOfNotNull(own)) }
    val others = nameList(parts.map { here.all.nameOf(it.agentId) }.distinct())
    if (own == null) return ConfirmSheet("Stop the parts?", "$others ${if (parts.size == 1) "stops" else "stop"} now. What was changed so far stays.$later", "Stop", close, calm = true) { stop(parts) }
    val work = rememberWork()
    Sheet("Stop the parts too?", close, "$others ${if (parts.size == 1) "works on a part" else "work on parts"} of this.", tone = SheetTone.CALM, busy = work.busy, error = work.error,
        out = { PlainButton("Go back", enabled = !work.busy, onClick = close) },
        main = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp), horizontalAlignment = Alignment.End) {
                OutlineButton("Stop $name only", enabled = !work.busy) { work.run { stop(listOf(own)) } }
                OutlineButton("Stop all of them", enabled = !work.busy) { work.run { stop(listOf(own) + parts) } }
            }
        },
    ) { Note("What was changed so far stays.$later") }
}

/** Which part it is that needs him. */
@Composable
private fun PartName(here: Here, part: Task?) {
    if (part != null) TextLink("${part.assigneeAgentId?.let(here.all::nameOf) ?: "A part"}, for “${part.title}”") { here.go(TaskRoute(part.id)) }
}

/** One part that was handed on: who has it, how it stands now, and its result when there is one. */
@Composable
private fun HandedPart(here: Here, part: Task, last: Boolean) {
    val to = part.assigneeAgentId?.let(here.all::nameOf) ?: here.all.teams.value.orEmpty().firstOrNull { it.id == part.assigneeTeamId }?.name
    val all = here.all.tasks.value.orEmpty()
    val below = all.filter { it.parentTaskId == part.id && it.kind != "chat" }
    val state = rememberTaskStates(here)(part)
    var open by rememberSaveable(part.id) { mutableStateOf(false) }
    Hang(if (part.status == "done") Tone.DONE else state.tone, last, gap = TalkGap) {
        Row(
            Modifier.fillMaxWidth().press { here.go(TaskRoute(part.id)) }.padding(vertical = 7.dp),
            Arrangement.spacedBy(10.dp),
        ) {
            AgentFace(part.assigneeAgentId, to ?: "Nobody", ring = if (state.tone == Tone.YOU) Ring.YOU else if (state.tone == Tone.ALIVE) Ring.WORKING else null, size = 30.dp)
            Column(Modifier.weight(1f)) {
                Note(handedWords(part, to, here.all::nameOf))
                Text(part.title, style = Zh.type.strong)
                StateWords(state.tone, listOfNotNull(state.text, partsWords(below)).joinToString(" · "))
            }
        }
        if (!part.open || part.status == "in_review") Column(Modifier.padding(start = 31.dp, end = 13.dp, bottom = 6.dp)) {
            PlainButton("Its result", Modifier.semantics { contentDescription = "The result of ${part.title}" }, icon = if (open) Lucide.ChevronDown else Lucide.ChevronRight) { open = !open }
            if (open) Column(Modifier.padding(start = 9.dp)) { PartResult(here, part) }
        }
    }
}

@Composable
private fun PartResult(here: Here, part: Task) {
    val comments = rememberLive(here.computer, here.key("comments/${part.id}"), TaskChanges::comments) { here.api.tasks.comments(part.id) }
    val runs = rememberLive(here.computer, here.key("runs/${part.id}"), RunChanges::list) { here.api.runs.list(part.id) }
    Loaded(runs, "Loading the result…") { list ->
        val said = taskTalk(part, comments.value.orEmpty(), emptyList(), list, emptyList(), emptyList()).filterIsInstance<Said>()
        val result = said.lastOrNull { it.by.startsWith("agent:") && it.key != "asked" }
        if (result == null) Note("It ended without words.") else MarkdownText(result.text)
    }
}

/** What stands beside the conversation in a wide window. */
@Composable
private fun DetailsPanel(close: () -> Unit, content: @Composable () -> Unit) = Column {
    Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp, vertical = 5.dp), verticalAlignment = Alignment.CenterVertically) {
        Text("Details", Modifier.weight(1f).padding(start = 14.dp).semantics { heading() }, Zh.type.strong)
        IconButton(Lucide.X, "Close the panel", key = Shortcut.PANEL, onClick = close)
    }
    Screen { item("about") { Column { content() } } }
}

/** At most this much of what is left of the height, so that the talk under it stays in sight. It scrolls then. */
private fun Modifier.partOfTheRest() = layout { measurable, constraints ->
    val it = measurable.measure(constraints.copy(maxHeight = constraints.maxHeight * 55 / 100))
    layout(it.width, it.height) { it.place(0, 0) }
}

/** In a window: who does it and for whom, its title, and how it stands in words. */
@Composable
private fun TaskHead(here: Here, task: Task, tone: Tone, state: String, trail: Trail, all: List<Task>, states: TaskStates, sides: Dp, acts: @Composable () -> Unit) =
    Column(Modifier.fillMaxWidth().padding(start = sides, top = 7.dp, bottom = 6.dp)) {
        val pane = LocalPane.current
        val team = here.all.teams.value.orEmpty().firstOrNull { it.id == task.assigneeTeamId }?.name
        val who = task.assigneeAgentId?.let(here.all::nameOf) ?: team?.let { "Given to $it" } ?: "Nobody does it yet"
        Row(Modifier.fillMaxWidth().padding(end = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            val back = here.onBack
            if (back != null && (pane == null || pane.whole || !pane.first)) IconButton(Lucide.ArrowLeft, "Back", Modifier.offset(x = (-9).dp), onClick = back)
            Note(askedForBy(task)?.let { "$who, for ${here.all.nameOf(it)}" } ?: who, Modifier.weight(1f), Zh.colors.textSecondary)
            acts()
            PaneButtons()
        }
        // A low window keeps its room for the talk and the box.
        val high = with(LocalDensity.current) { LocalWindowInfo.current.containerSize.height.toDp() }
        val low = high < LOW
        Column(Modifier.padding(end = sides)) {
            if (!trail.empty && !low) TrailSteps(here, task, trail, states)
            Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp)) {
                if (!trail.empty && !low) AgentFace(task.assigneeAgentId, who, Modifier.padding(top = 1.dp), ring = when (tone) { Tone.YOU -> Ring.YOU; Tone.ALIVE -> Ring.WORKING; else -> null }, size = 30.dp)
                Column(Modifier.weight(1f), Arrangement.spacedBy(3.dp)) {
                    Text(task.title, Modifier.semantics { heading() }, Zh.type.label.copy(fontSize = 22.sp, lineHeight = 27.sp), maxLines = 3)
                    Row(Modifier, Arrangement.spacedBy(7.dp), Alignment.CenterVertically) {
                        if (tone == Tone.ALIVE) Dot(tone, size = 6.dp)
                        Text(state, style = if (tone == Tone.YOU) Zh.type.small.copy(fontWeight = FontWeight(600)) else Zh.type.small, color = if (tone == Tone.YOU) Zh.colors.light else Zh.colors.textSecondary)
                    }
                }
            }
            if (!low) TrailParts(here, task, all, states)
            else TrailFold(here, task, trail, all, states, 0.24f, 0.dp)
        }
    }

/** In a window that is less high the way to a task is one line. */
private val LOW = 820.dp

/** Why nobody starts, and what to press. */
@Composable
private fun WaitLine(here: Here, task: Task, wait: TaskWait, agent: String?, refresh: () -> Unit, give: () -> Unit) = Column(Modifier.semantics { liveRegion = LiveRegionMode.Polite }) {
    val work = rememberWork()
    HoldLine(here, wait.hold, agent.orEmpty(), null, refresh)
    when (wait.press) {
        TaskPress.REOPEN -> OutlineButton(wait.press.word, enabled = !work.busy) {
            work.run {
                val _ = here.api.tasks.setStatus(task.id, "todo")
                refresh()
            }
        }
        TaskPress.GIVE -> OutlineButton(wait.press.word, onClick = give)
        null -> wait.note?.let { note -> TextLink(note.words) { here.go(note.place.route()) } }
    }
    Trouble(work.error)
}

/** [rest]: the answer without what it asks, which stands under it as a card. */
@Composable
private fun Part(here: Here, task: Task, part: TalkPart, who: String?, rest: String?, story: RunStory?, newest: Boolean, below: Boolean) = when (part) {
    is Said -> Words(here, task, part, rest)
    is Shown -> Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(9.dp)) {
        Gallery(here, part.files)
        UiBlocks(here, part.blocks)
    }
    is Noted -> Note(part.text)
    is Handed -> HandedPart(here, part.task, last = !below)
    is Ended -> EndedRun(here, part.run, story, who, newest)
    is Did -> DidLine(here, task, part)
}

@Suppress("DEPRECATION")
@Composable
private fun Words(here: Here, task: Task, said: Said, rest: String?) = Near {
    val clipboard = LocalClipboardManager.current
    var open by remember { mutableStateOf(false) }
    val desk = Zh.desk
    val text = rest ?: said.text
    if (text.isBlank() && said.files.isEmpty() && said.blocks.isEmpty()) return@Near
    // Who it is stands at the top already, unless it is somebody else.
    val by = actorWords(said.by, here.all::nameOf).takeIf { !said.owner && said.by != "agent:${task.assigneeAgentId}" }
    val more: @Composable () -> Unit = {
        Box(Modifier.shyly(open)) {
            IconButton(Lucide.Ellipsis, if (said.owner) "More for your message" else "More for this answer") { open = true }
            if (open) Menu("Message", { open = false }) {
                MenuItem("Copy", { open = false; clipboard.setText(AnnotatedString(said.text)) }, Lucide.Copy)
            }
        }
    }
    Row(Modifier.fillMaxWidth(), if (said.owner) Arrangement.End else Arrangement.Start, Alignment.CenterVertically) {
        val at = clockTime(said.at, here.all.now)
        if (said.owner) {
            if (desk) Note(at, Modifier.shyly(open))
            more()
        }
        // An answer can have a table in it, so it gets all the room.
        ChatBubble(said.owner, if (!said.owner) Modifier.fillMaxWidth() else if (desk) Modifier.weight(1f, fill = false).widthIn(max = 540.dp) else Modifier.weight(1f, fill = false)) {
            if (by != null) Note(if (said.key == "asked") "$by asked for this" else by)
            if (text.isNotBlank()) { if (said.owner && said.key != "asked") Selectable { Text(text) } else MarkdownText(text, chat = true) }
            if (said.files.isNotEmpty()) Gallery(here, said.files)
            if (!said.owner) Row(if (desk) Modifier.closer() else Modifier.fillMaxWidth(), if (desk) Arrangement.spacedBy(4.dp) else Arrangement.SpaceBetween, Alignment.CenterVertically) {
                Text(at, style = Zh.type.small, color = if (desk) Zh.colors.textMuted else Zh.ink)
                more()
            } else if (!desk) Text(at, Modifier.align(Alignment.End), style = Zh.type.small)
        }
    }
    if (said.blocks.isNotEmpty()) Box(Modifier.padding(top = 9.dp)) { UiBlocks(here, said.blocks) }
}

@Composable
private fun EndedRun(here: Here, run: Run, story: RunStory?, who: String?, newest: Boolean) = Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
    val error = story?.error ?: run.error
    val lines = error.orEmpty().lines().filter(String::isNotBlank)
    Note(when {
        run.continues -> "The run ran out of time, continuing."
        run.status == "timed_out" -> "The run ran out of time."
        run.status == "cancelled" -> "The run was stopped before it finished."
        else -> "The run failed. ${errorFirst(lines.joinToString("\n"))}"
    }, color = Zh.colors.textSecondary)
    if (newest && run.fell) {
        if (lines.size > 1) Exact(lines.takeLast(12).joinToString("\n"))
        val tool = run.effectiveAdapter ?: here.all.known(run.agentId)?.adapter
        if (saysSignedOut(tool, error)) PlainButton("Sign in to ${adapterLabel(tool.orEmpty())}") { here.go(AgentToolsRoute) }
        if (!here.levels.hasTasksInChat) Note("It will not be retried automatically.")
        if (who != null) Note("Write to $who below to have it try again.")
    }
}

/** "What Ada did · 4 min · $0.32". Its runs, their logs and what the owner thinks of them stand behind it. */
@Composable
private fun DidLine(here: Here, task: Task, did: Did) = Column {
    var open by rememberSaveable(did.key) { mutableStateOf(false) }
    val name = here.all.nameOf(did.agent)
    val took = roundTime(did.runs, here.all.now).takeIf { it > 0 }
    PlainButton(listOfNotNull("What $name did", took?.let { spanWords(0, it) }, roundCost(did.runs)).joinToString(" · "),
        icon = if (open) Lucide.ChevronDown else Lucide.ChevronRight) { open = !open }
    if (open) for (run in did.runs) key(run.id) {
        val log = rememberRunLog(here, run.id)
        val story = describeRun(log.value.orEmpty(), storyContext(here, run), leaveApprovalOut = true)
        Column(Modifier.padding(start = 9.dp)) {
            RunPassages(story, name, here.all.now, run.resultText?.trim())
            Actions {
                TextLink("Open run") { here.go(RunRoute(run.id)) }
                TextLink("Show the raw log") { here.go(RunRoute(run.id, raw = true)) }
            }
            if (run === did.runs.last()) RunFeedback(here, run.id, run.agentId, task.title, run.resultText)
        }
    }
}

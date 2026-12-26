@file:OptIn(ExperimentalTestApi::class)

package app.zerohead.mobile

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toAwtImage
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.v2.runDesktopComposeUiTest
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import app.zerohead.mobile.connect.ChannelClosed
import app.zerohead.mobile.connect.ConnectComputer
import app.zerohead.mobile.connect.MessageChannel
import app.zerohead.mobile.connect.SignIn
import app.zerohead.mobile.data.Account
import app.zerohead.mobile.data.Computer
import app.zerohead.mobile.data.Stage
import app.zerohead.mobile.rpc.RpcClient
import app.zerohead.mobile.rpc.start
import app.zerohead.mobile.ui.Shell
import app.zerohead.mobile.ui.SignInScreen
import app.zerohead.mobile.ui.ZeroheadTheme
import app.zerohead.mobile.ui.Zh
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.swing.Swing
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import javax.imageio.ImageIO
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private const val NOW = 1_798_300_000_000

/** Answers every request from a table and remembers what was asked for. */
private class TableComputer(private val answers: Map<String, String>) : MessageChannel {
    val asked = CopyOnWriteArrayList<JsonObject>()
    private val out = Channel<String>(Channel.UNLIMITED)

    override suspend fun send(text: String) {
        val request = Json.parseToJsonElement(text).jsonObject
        asked += request
        val answer = answers[request.getValue("method").jsonPrimitive.content]
        out.send(
            if (answer != null) """{"id":${request["id"]},"ok":true,"result":$answer}"""
            else """{"id":${request["id"]},"ok":false,"error":{"code":"not_found","message":"No answer for ${request["method"]!!.jsonPrimitive.content}."}}""",
        )
    }

    override suspend fun receive(onMessage: suspend (String) -> Unit): ChannelClosed {
        for (text in out) onMessage(text)
        awaitCancellation()
    }

    override suspend fun close() = Unit

    fun say(text: String) = out.trySend(text)

    fun params(method: String) = asked.filter { it.getValue("method").jsonPrimitive.content == method }.map { it.getValue("params").jsonObject }
}

private val ANSWERS = mapOf(
    "connect.status" to """{"server":{"version":"0.33.2","api_level":79,"min_app_level":1}}""",
    "companies.list" to """{"companies":[{"id":"c1","name":"Acme Robotics"}]}""",
    "events.subscribe" to "{}",
    "agents.list" to """{"agents":[{"id":"a1","name":"Ada","title":"Writes and answers","status":"active"},{"id":"a2","name":"Bo","title":"Buys what the workshop needs","status":"active"}]}""",
    "inbox.list" to """{"unread_count":2,"needs_count":3,"items":[
        {"id":"i1","kind":"approval","title":"Send the order to the supplier","body":"","agent_id":"a2","approval_id":"p1","task_id":"t1","created_at":$NOW},
        {"id":"i2","kind":"question","title":"Which colour should the housing be?","body":"Blue is **two weeks** faster.","agent_id":"a1","task_id":"t2","created_at":$NOW},
        {"id":"i4","kind":"something_new","title":"From a newer computer","created_at":$NOW},
        {"id":"i5","kind":"decision","title":"Ship now or wait for the new label?","options":["Ship now","Wait"],"agent_id":"a1","created_at":$NOW},
        {"id":"i3","kind":"review","title":"The price comparison is ready","agent_id":"a1","created_at":$NOW}]}""",
    "inbox.answer" to """{"item":{"id":"i5","kind":"decision","title":"x","created_at":$NOW,"done_at":$NOW}}""",
    "inbox.mark_read" to """{"items":[]}""",
    "runs.list" to """{"runs":[{"id":"r1","agent_id":"a1","task_id":"t2","status":"running","started_at":$NOW,"created_at":$NOW}]}""",
    "tasks.list" to """{"tasks":[{"id":"t1","number":1,"title":"Order the parts","description":"","status":"blocked","kind":"work","priority":"medium","assignee_agent_id":"a2","updated_at":$NOW},
        {"id":"t2","number":2,"title":"Compare the prices of three suppliers","description":"","status":"in_progress","kind":"work","priority":"high","assignee_agent_id":"a1","updated_at":$NOW},
        {"id":"t3","number":3,"title":"Name the product","description":"","status":"done","kind":"work","priority":"low","assignee_agent_id":null,"updated_at":$NOW}]}""",
    "tasks.get" to """{"task":{"id":"t2","number":2,"title":"Compare the prices of three suppliers","description":"Look at **shipping** too.\n\n- Nordic Parts\n- Alpine Metal","status":"in_progress","kind":"work","priority":"high","assignee_agent_id":"a1","updated_at":$NOW}}""",
    "tasks.comments" to """{"comments":[{"id":"m1","task_id":"t2","author":"agent:a1","body":"Nordic is cheapest, `12.40` each.","created_at":$NOW},{"id":"m2","task_id":"t2","author":"user","body":"And with shipping?","created_at":$NOW}]}""",
    "approvals.get" to """{"approval":{"id":"p1","kind":"external_action","title":"Send the order to the supplier","details":"","agent_id":"a2","status":"pending","created_at":$NOW,
        "external":{"connector_id":"k1","connector_name":"Gmail","tool":"send_email","exposed_name":"x","arguments_summary":"to: orders@nordic.example (summary)","arguments_digest":"d"},
        "handoff":{"handoff_id":"h1","generation":1,"asked_by":[{"name":"Ada"}],"task_id":"t1","task_number":1,"task_title":"Order the parts","destination":"Gmail"}}}""",
    "approvals.payload" to """{"parts":[{"label":"To","text":"orders@nordic.example"},{"label":"Message","text":"Please send 30 housings to our workshop."}],"more":false,"hidden":false,"chars":60}""",
    "approvals.decide" to "{}",
    "bot_chats.list" to """{"ready":true,"revision":1,"bots":[
        {"agent_id":"a1","name":"Ada","title":"Writes","state":"working","task_id":"ch1","preview":{"kind":"reply","text":"Nordic is cheapest."},"last_at":$NOW,"unread":2,
         "threads":[{"task_id":"ch2","title":"Supplier prices","state":"done","unread":0,"last_at":$NOW}]},
        {"agent_id":"a2","name":"Bo","title":"Buys what the workshop needs","state":"needs","unread":0,"threads":[]}]}""",
    "bot_chats.entries" to """{"has_before":false,"has_after":false,"revision":3,"chat":{"task_id":"ch1","agent_id":"a1","title":"Ada","is_main":true,"generation":4,"last_seq":3,"last_read_seq":1,"state":"working","asks":[],"reply":{"id":"r9","status":"running"}},
        "entries":[{"seq":1,"kind":"owner","at":$NOW,"text":"Who is cheapest?"},{"seq":2,"kind":"reply","at":$NOW,"text":"**Nordic Parts**, at 12.40 each.\n\n1. Nordic\n2. Alpine"},{"seq":3,"kind":"owner","at":$NOW,"text":"And with shipping?"}]}""",
    "bot_chats.read" to """{"last_read_seq":3,"unread":0}""",
    "bot_chats.send" to """{"duplicate":false}""",
)

/** As a screen reader presses it: on the main thread, which the test's own mouse is not on. */
private fun SemanticsNodeInteraction.press() = performSemanticsAction(SemanticsActions.OnClick)

/** Every screen drawn on a computer in memory, and what a press on it asks for. */
class ScreensTest {
    /** Pictures go here when it is set: `ZEROHEAD_SCREENSHOTS=/some/folder ./gradlew :shared:jvmTest`. */
    private val pictures = System.getenv("ZEROHEAD_SCREENSHOTS")?.let(::File)

    private fun ComposeUiTest.picture(name: String) {
        waitForIdle()
        val folder = pictures ?: return
        folder.mkdirs()
        ImageIO.write(onNodeWithTag("phone").captureToImage().toAwtImage(), "png", folder.resolve("$name.png"))
    }

    private fun ComposeUiTest.see(text: String) = waitUntil("“$text” on the screen", 10_000) {
        onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    }

    private fun shell(dark: Boolean = false, answers: Map<String, String> = ANSWERS, test: ComposeUiTest.(TableComputer) -> Unit) = runDesktopComposeUiTest(780, 1560) {
        val channel = TableComputer(answers)
        val scope = CoroutineScope(Dispatchers.Swing + Job())
        val rpc = RpcClient { channel }
        rpc.start(scope)
        val signIn = SignIn("token", computer = ConnectComputer("k", "Studio Mac"))
        val stage = Stage.Open(signIn, signIn.computer!!, Computer(rpc))
        phone(dark) { Shell(Account(MemoryPlatform("https://connect.invalid"), scope), stage, "0.1.0") }
        try {
            see("things need you")
            test(channel)
        } finally {
            scope.cancel()
        }
    }

    private fun ComposeUiTest.phone(dark: Boolean, content: @androidx.compose.runtime.Composable () -> Unit) = setContent {
        CompositionLocalProvider(LocalDensity provides Density(2f)) {
            ZeroheadTheme(dark) {
                Box(Modifier.requiredSize(390.dp, 780.dp).testTag("phone").background(Zh.colors.page)) {
                    Box(Modifier.fillMaxSize()) { content() }
                }
            }
        }
    }

    @Test
    fun home() = shell {
        see("Three things need you.")
        see("Ada keeps working in the meantime.")
        picture("home-light")
    }

    @Test
    fun homeInTheDark() = shell(dark = true) { picture("home-dark") }

    @Test
    fun anItemTheAppDoesNotKnowIsOnlyToRead() = shell { computer ->
        onNodeWithText("Inbox 3").press()
        see("From a newer computer")
        picture("inbox")
        onAllNodesWithText("From a newer computer").onFirst().press()
        waitUntil(timeoutMillis = 10_000) { computer.params("inbox.mark_read").isNotEmpty() }
    }

    @Test
    fun aNewApprovalReachesTheInboxByItself() = shell { computer ->
        val before = computer.params("inbox.list").size
        // The computer sends no `inbox.updated` for it.
        computer.say("""{"event":"approval.requested","company_id":"c1","seq":1,"data":{}}""")
        waitUntil(timeoutMillis = 10_000) { computer.params("inbox.list").size > before }
    }

    @Test
    fun aDecisionIsConfirmedAndSentOnce() = shell { computer ->
        onNodeWithText("Ship now or wait for the new label?").press()
        see("Wait")
        onNodeWithText("Wait").press()
        see("Answer “Wait”?")
        assertTrue(computer.params("inbox.answer").isEmpty())
        onNodeWithText("Answer").press()
        waitUntil(timeoutMillis = 10_000) { computer.params("inbox.answer").isNotEmpty() }
        see("Three things need you.")
        assertEquals("Wait", computer.params("inbox.answer").single().getValue("choice").jsonPrimitive.content)
    }

    @Test
    fun everyWordIsThereBeforeApprove() = shell { computer ->
        onNodeWithText("Send the order to the supplier").press()
        see("Please send 30 housings to our workshop.")
        picture("approval")
        onNodeWithText("Approve").assertIsEnabled().press()
        see("Approve this?")
        picture("approval-question")
        assertTrue(computer.params("approvals.decide").isEmpty())
        onAllNodesWithText("Approve").onLast().press()
        waitUntil(timeoutMillis = 10_000) { computer.params("approvals.decide").isNotEmpty() }
        assertEquals("approved", computer.params("approvals.decide").single().getValue("decision").jsonPrimitive.content)
    }

    @Test
    fun withoutTheExactWordsThereIsNoApprove() = shell(answers = ANSWERS - "approvals.payload") {
        onNodeWithText("Send the order to the supplier").press()
        see("cannot be approved yet")
        onNodeWithText("Approve").assertIsNotEnabled()
        onNodeWithText("Reject").assertIsEnabled()
    }

    @Test
    fun whatThisAppCannotShowIsAnsweredOnTheComputer() = shell(
        answers = ANSWERS + ("approvals.get" to """{"approval":{"id":"p1","kind":"automation_change","title":"Run every hour","details":"{}","agent_id":"a2","status":"pending","created_at":$NOW}}"""),
    ) {
        onNodeWithText("Send the order to the supplier").press()
        see("on your computer")
        onNodeWithText("Approve").assertDoesNotExist()
    }

    @Test
    fun aTask() = shell(dark = true) {
        onNodeWithText("Tasks").press()
        see("Compare the prices")
        picture("tasks")
        onNodeWithText("Compare the prices of three suppliers").press()
        see("And with shipping?")
        picture("task")
    }

    @Test
    fun aChat() = shell { computer ->
        onNodeWithText("Chats").press()
        see("Supplier prices")
        picture("chats")
        onNodeWithText("Ada").press()
        see("And with shipping?")
        see("Ada is working on an answer.")
        picture("chat")
        onNode(hasText("Message Ada")).performTextInput("Thanks")
        onNodeWithContentDescription("Send").press()
        waitUntil(timeoutMillis = 10_000) { computer.params("bot_chats.send").isNotEmpty() }
        val sent = computer.params("bot_chats.send").single()
        assertEquals("Thanks", sent.getValue("body").jsonPrimitive.content)
        assertEquals("4", sent.getValue("generation").jsonPrimitive.content)
    }

    @Test
    fun newTaskAndSettings() = shell {
        onNodeWithText("Settings").press()
        see("Studio Mac")
        picture("settings")
        onNodeWithText("Tasks").press()
        see("New task")
        onNodeWithText("New task").press()
        see("Who does it?")
        picture("new-task")
    }

    @Test
    fun signIn() = runDesktopComposeUiTest(780, 1560) {
        phone(false) { SignInScreen(Account(MemoryPlatform("https://connect.invalid"), CoroutineScope(Job()))) }
        see("Reach your computer.")
        onNodeWithText("Pair this phone").assertIsNotEnabled()
        onNode(hasText("Code from your computer")).performTextInput("abcde-fghjk")
        onNodeWithText("Pair this phone").assertIsEnabled()
        picture("pair")
        onNodeWithText("Sign in with an account").press()
        see("Password")
        picture("sign-in")
    }
}

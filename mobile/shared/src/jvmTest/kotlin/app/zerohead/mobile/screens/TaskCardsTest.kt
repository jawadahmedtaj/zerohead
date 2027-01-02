@file:OptIn(androidx.compose.ui.test.ExperimentalTestApi::class)

package app.zerohead.mobile.screens

import androidx.compose.ui.input.key.Key
import app.zerohead.mobile.desktop.escape
import app.zerohead.mobile.desktop.insert
import app.zerohead.mobile.desktop.key
import app.zerohead.mobile.desktop.openAda
import app.zerohead.mobile.desktop.openDesk
import app.zerohead.mobile.desktop.written
import app.zerohead.mobile.lib.TaskStates
import app.zerohead.mobile.lib.safePath
import app.zerohead.mobile.model.BotTask
import app.zerohead.mobile.model.InboxItem
import app.zerohead.mobile.model.Run
import app.zerohead.mobile.model.Task
import app.zerohead.mobile.platform.Pressed
import app.zerohead.mobile.shell.placeOf
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue
import kotlin.time.measureTime

class TaskCardsTest {
    private val task = taskJson("t2", 2, "Compare the prices", "in_progress", "a1")
    private val child = taskJson("t22", 22, "Check delivery", "in_progress", "a2")
    private val done = taskJson("t21", 21, "Ask for samples", "done", "a2")
    private val question = """{"id":"i7","kind":"question","title":"May I spend 40 euros on samples?","agent_id":"a2","task_id":"t24","created_at":$NOW}"""
    private val parts = """"parts_count":3,"parts_done":1,"parts_need":1,"parts":[
        {"task":$done,"agent_id":"a2","state":"done","ended":"done"},
        {"task":$child,"agent_id":"a2","state":"working","run_id":"r6","step":"reading"},
        {"task":${taskJson("t23", 23, "Test the housing", "in_progress", "a3")},"agent_id":"a3","state":"waiting","parts_count":1,"parts":[
            {"task":${taskJson("t24", 24, "Buy one of each", "blocked", "a2")},"agent_id":"a2","state":"needs","ask":$question}]}]"""
    private fun entry(fields: String, seq: Int = 1, task: String = this.task, result: String? = null) =
        """{"seq":$seq,"kind":"${if (result == null) "work" else "result"}","at":$NOW,"task":$task,"task_card":{"newest":true,"cost_e7":3200000,"unpriced":false,$fields}${result.orEmpty()}}"""
    private val running = entry(""""state":"working","step":"searching","run_id":"r5",$parts""")
    private val finished = entry(""""state":"done","ended":"done","parts_count":1,"parts_done":1,"parts":[{"task":$done,"agent_id":"a2","state":"done"}]""",
        2, task.replace("in_progress", "done"), ""","text":"**Nordic** can deliver by Friday.","more":true,"run":{"id":"r9","status":"succeeded","started_at":${NOW - 240000},"finished_at":$NOW},"attachments":[{"id":"f9","kind":"link","title":"The quote","url":"https://example.org/quote"}]""")
    private val failed = entry(""""state":"failed","ended":"failed","failed":{"id":"r8","status":"failed","error":"The printer is offline."}""", result = "")
    private val withAgent = entry(""""state":"waiting","waits_for_others":true,"parts_count":1,"parts":[{"task":$child,"agent_id":"a2","state":"failed","ended":"failed"}]""")
    private val routine = entry(""""state":"done","ended":"done","routine":{"id":"rt","title":"Morning prices"},"earlier_count":3,"earlier_from":1,"earlier":[${listOf("review", "failed", "done").mapIndexed { i, end -> """{"task":$done,"ended":"$end","at":${NOW - (i + 1) * 86400000L}}""" }.joinToString(",")}]""",
        4, done, ""","text":"No change since yesterday."""")
    private val approval = """{"id":"i1","kind":"approval","title":"Send the order","agent_id":"a1","task_id":"t2","approval_id":"p1","created_at":$NOW}"""
    private val request = entry(""""state":"needs","asks":[$approval]""")
    private val approvalSource = QUIET + mapOf(
        "inbox.list" to """{"items":[$approval],"needs_count":1,"unread_count":1}""",
        "approvals.list" to """{"approvals":[{"id":"p1","task_id":"t2","kind":"external_action","title":"Send the order to the supplier",
            "details":"","agent_id":"a1","status":"pending","created_at":$NOW,
            "external":{"connector_id":"k1","connector_name":"Gmail","tool":"send_email","arguments_summary":"Send the order"}}]}""",
    )
    private val given = entry(""""state":"done","given_away":true,"given_to":"a2"""")
    private val received = entry(""""state":"working","run_id":"r5","step":"writing","from_agent_id":"a3","part_of":${taskJson("t20", 20, "Launch page", "in_progress", "a3")}""")
    private val block = """{"id":"b1","company_id":"c1","task_id":"t2","run_id":"r9","kind":"checklist_card","status":"active","payload":{"title":"Packing list","items":[{"label":"Count the boxes","checked":false}]}}"""
    private fun page(entries: String, last: Int = 1, read: Int = last, unread: Int = 0) =
        """{"chat":{"task_id":"ch1","agent_id":"a1","generation":4,"last_seq":$last,"last_read_seq":$read,"unread":$unread,"state":"done"},"entries":[$entries]}"""
    private fun answers(entries: String, source: Map<String, String> = QUIET) = source + mapOf(
        "connect.status" to ANSWERS.getValue("connect.status").replace("\"api_level\":80", "\"api_level\":90"),
        "agents.hold_status" to """{"held":false}""", "agents.run_now" to "{}", "bot_chats.looking" to "{}",
        "bot_chats.list" to ANSWERS.getValue("bot_chats.list").replace("\"agent_id\":\"a2\"", "\"agent_id\":\"a2\",\"task_id\":\"ch3\"")
            .replace(Regex("\"threads\":\\[\\{.*?}]"), "\"threads\":[]"),
        "bot_chats.entries" to page(entries, Regex("\"seq\":(\\d+)").findAll(entries).last().groupValues[1].toInt()), "bot_chats.results" to """{"items":[]}""",
        "bot_chats.content" to """{"text":"**Nordic** can deliver by Friday. Shipping is included."}""",
        "ui_blocks.list" to "[$block,${block.replace("r9", "r8").replace("Packing list", "Older list").replace("b1", "b2")}]",
        "ui_blocks.list task_id=t2" to "[]",
        "tasks.update" to PARTS.getValue("tasks.get"),
    )

    private fun TestPhone.phoneChat() {
        press("Team, 1 with something new")
        pressFirst("Ada")
        see("Message Ada")
    }

    private val needs = "inbox.list" to ANSWERS.getValue("inbox.list").replace("\"t2\"", "\"other\"")

    @Test
    fun resultsIncludeTheTaskAndGoToItsAnswer() {
        val many = finished + (3..24).joinToString(",", prefix = ",") { """{"seq":$it,"kind":"reply","at":$NOW,"text":"Message $it"}""" }
        openDesk(answers(many, FINISHED) + needs + ("bot_chats.results" to
            """{"items":[{"kind":"star","title":"An older message","task_id":"ch1","seq":1,"at":${NOW - 60000}}]}""")) {
            openAda()
            press("Hide the list")
            see("Message 24")
            see("An older message")
            assertTrue(top("Compare the prices") < top("An older message"))
            press("Compare the prices")
            see("The result of Compare the prices")
            see("Packing list")
            assertTrue(computer.params("tasks.get").isEmpty())
        }
    }

    @Test
    fun aTaskGivenAwayLeadsToItsNewAgent() = openApp(answers(given) + ("bot_chats.entries task_id=ch3" to
        page("""{"seq":1,"kind":"reply","at":$NOW,"text":"I have the order."}""").replace("ch1", "ch3").replace("a1", "a2"))) {
        phoneChat()
        press("Compare the prices · Given to Bo")
        see("Message Bo")
        see("I have the order.")
    }

    @Test
    fun anOlderComputerShowsOnlyTheOldLine() = openApp(answers(received) + ("connect.status" to ANSWERS.getValue("connect.status"))) {
        phoneChat()
        see("Compare the prices")
        assertFalse(has("From Kit, for Launch page"))
        assertFalse(presses("Stop"))
    }

    @Test
    fun aFailedPartCanStillBeWithItsManager() = openApp(answers(withAgent)) {
        phoneChat()
        see("Last run failed")
        see("0 of 1 done")
        assertFalse(has("needs you"))
        assertFalse(has("Waiting on you"))
        assertFalse(presses("Try again"))
    }

    @Test
    fun aNewResultLeavesOneLineWhereItStarted() = openApp(answers(received)) {
        phoneChat()
        see("Writing")
        val first = entry(""""state":"done","ended":"done"""", task = task.replace("in_progress", "done")).replace("\"newest\":true", "\"newest\":false")
        computer.answers["bot_chats.entries"] = page("$first,$finished", 2, 1, 1)
        computer.event("bot_chat.changed", """{"task_id":"ch1"}""")
        see("The result of Compare the prices")
        see("Compare the prices · Finished")
        assertFalse(presses("Stop"))
        assertEquals("2", sent("bot_chats.read").word("through_seq"))
        assertTrue(computer.params("agents.run_now").isEmpty())
    }

    @Test
    fun theManagerShowsWhoWorksForIt() = openApp(answers(running, PARTS) + ("agents.list" to
        ANSWERS.getValue("agents.list").replace("\"id\":\"a3\"", "\"id\":\"a3\",\"reports_to\":\"a1\""))) {
        phoneChat()
        press("Open Ada’s panel")
        see("Works for Ada")
        see("Kit")
        assertTrue(top("Kit") < top("Threads"))
        see("Waiting on you")
    }

    @Test
    fun aTaskAndItsDetailsAgreeOnWhatAPartNeeds() = openDesk(answers(running, PARTS) + mapOf(
        "tasks.list" to PARTS.getValue("tasks.list").replace("\"tasks\":[", "\"tasks\":[${taskJson("t25", 25, "Find a courier", "in_progress", "a2", ""","parent_task_id":"t2","created_at":${NOW - 300000}""")},"),
        "runs.list" to PARTS.getValue("runs.list").replace("\"runs\":[", """"runs":[{"id":"r25","agent_id":"a2","task_id":"t25","created_at":$NOW,"status":"failed","seen_at":$NOW},"""),
    ), width = 1600, height = 1500) {
        see("Today")
        press("Tasks")
        press("1 of 6 parts done")
        see("Test the housing")
        press("Compare the prices of three suppliers")
        see("Write to this task")
        press("Hide the list")
        see("#23 Test the housing")
        see("Waiting on you · 0 of 1 done")
        see("Waiting on you · 1 of 4 done")
        assertTrue(count("Waiting on you") >= 2, "the question stands on both parts in Details")
        assertEquals(2, count("Last run failed"), "the failed part in the conversation and in Details")
        picture("task-card-agreement")
    }

    @Test
    fun besideTheChatAndBackWithTheDraft() {
        for (look in TestLook.entries) for (design in listOf("ashfall", "photocopy")) openDesk(answers(finished, FINISHED) + needs,
            look, 1440, 940, chosen = mapOf("zerohead.design" to design)) {
            openAda()
            press("Hide the list")
            type("Message Ada", "And the samples?")
            press("Open")
            see("Write to this task")
            assertTrue(left("Write to this task") > left("Message Ada"))
            assertEquals("t2", sent("inbox.mark_read").word("task_id"))
            picture("task-card-beside-$design-${look.file}")
            check("task beside a chat")
            escape()
            gone("Write to this task")
            assertEquals("And the samples?", written("Message Ada"))
        }
    }

    @Test
    fun aPartCanCountWithoutANewMessage() = openApp(answers(running, PARTS)) {
        phoneChat()
        assertTrue(computer.params("bot_chats.read").isEmpty())
        computer.answers["bot_chats.entries"] = page(running, unread = 1)
        computer.event("bot_chat.changed", """{"task_id":"ch1"}""")
        assertEquals("1", sent("bot_chats.read").word("through_seq"))
    }

    @Test
    fun theNoticeShowsTheOlderCardAndKeepsItLive() {
        val path = "/chats/a1?at=17"
        assertEquals(path, placeOf(safePath(path)))
        assertEquals("/chats/a1", safePath("/chats/a1?at=7&other=1"))
        assertEquals(null, placeOf("/chats/a1?at=-1"))
        val last = page("""{"seq":99,"kind":"reply","at":$NOW,"text":"The newest message."}""", 99, 12, 2).replace("\"chat\":", "\"has_before\":true,\"chat\":")
        val before = page(entry(""""state":"working","run_id":"r5","step":"planning"""", 17), 99, 12, 2).replace("\"chat\":", "\"has_after\":true,\"chat\":")
        openDesk(answers(received) + needs + mapOf(
            "agents.get" to """{"agent":${agentJson("a1", "Ada", "Writes")}}""",
            "bot_chats.open" to """{"chat":{"task_id":"ch1","agent_id":"a1","state":"working","generation":4}}""",
            "bot_chats.entries" to last, "bot_chats.entries around_seq=17" to before,
        )) { at ->
            see("need you")
            main { at.desk.pressed.value = Pressed(path) }
            see("Planning")
            assertEquals("17", sent("bot_chats.read").word("through_seq"))
            val y = top("Compare the prices")
            computer.answers["bot_chats.entries around_seq=17"] = before.replace("planning", "writing")
            computer.event("bot_chat.changed", """{"task_id":"ch1"}""")
            see("Writing")
            assertEquals(y, top("Compare the prices"))
            press("New messages")
            see("The newest message.")
            waitFor("the end to be read") { computer.params("bot_chats.read").last().word("through_seq") == "99" }
        }
    }

    @Test
    fun backOnAPhoneReturnsToTheCard() = openApp(answers((1..32).joinToString(",") {
        if (it == 7) received.replace("\"seq\":1", "\"seq\":7") else """{"seq":$it,"kind":"reply","at":$NOW,"text":"Message $it"}"""
    }, AT_WORK)) {
        phoneChat()
        scrollTo("Compare the prices")
        see("Back to latest")
        picture("task-card-before-open")
        val y = top("Message 8")
        val before = top("Open")
        press("Open")
        see("Write to this task")
        press("Back")
        see("Back to latest")
        see("Compare the prices")
        picture("task-card-after-back")
        assertEquals(y, top("Message 8"), 1f, "Back returns to the same line (Open: $before to ${top("Open")})")
    }

    @Test
    fun typingAndScrollingWithSixtyCards() {
        val entries = (1..300).joinToString(",") { seq ->
            if (seq % 5 == 0) entry(""""state":"done","ended":"done"""", seq, taskJson("work$seq", seq, "Order $seq", "done", "a1"), ""","text":"Delivered."""")
            else """{"seq":$seq,"kind":"reply","at":$NOW,"text":"Message $seq"}"""
        }
        openDesk(answers(entries) + needs + ("bot_chats.search" to """{"hits":[{"task_id":"ch1","seq":50,"text":"Order 50","bot":"Ada","kind":"result"}]}""")) { at ->
            openAda()
            see("Order 300")
            val before = computer.params("ui_blocks.list").size
            assertFalse(has("Order 50"))
            val words = "Where is my order?"
            val took = measureTime { for (letter in words) insert("Message Ada", letter.toString()) }
            assertEquals(words, written("Message Ada"))
            println("300 entries, 60 cards: ${took.inWholeMilliseconds / words.length} ms per letter")
            key(at, Key.F, control = true)
            type("Find in this chat", "Order 50")
            see("The result of Order 50")
            press("Back to latest")
            see("The result of Order 300")
            val reads = computer.params("ui_blocks.list").size - before
            assertTrue(reads <= 1 && before <= 5, "$before reads including Today, $reads more while navigating")
            assertTrue(computer.params("tasks.get").isEmpty())
        }
    }

    @Test
    fun aPartAndTheWholeSayTheSameInTheChatAndInTasks() {
        val whole = Task("w", 1, "Launch", status = "in_progress")
        val (kit, working, failed, done) = listOf("kit", "running", "failed", "done").map { whole.copy(id = it, parentTaskId = "w", status = if (it == "done") "done" else "in_progress") }
        val leaf = whole.copy(id = "leaf", parentTaskId = kit.id)
        val states = TaskStates(listOf(whole, kit, leaf, working, failed, done), emptyList(), listOf(
            Run("r1", "a2", working.id, "running", createdAt = NOW), Run("r2", "a3", failed.id, "failed", createdAt = NOW),
        ), emptyList(), emptyList(), listOf(InboxItem("i", "question", "Which size?", taskId = leaf.id, createdAt = NOW)), NOW)
        for ((task, live) in listOf(whole to "needs", kit to "waiting", working to "working", failed to "failed", done to "done")) {
            assertEquals(states(task), states.card(BotTask(task.id, task.title, task.kind, task.status), null, live))
        }
        assertEquals("Waiting on you", states(kit).text)
        assertEquals("Waiting on you", states(whole).text)
        assertTrue(states(working).text.startsWith("Running"))
        assertTrue(states(failed).failed)
        assertEquals("Done", states(done).text)
    }

    @Test
    fun partsOpenAndAnswerWhereTheyWereAsked() = openApp(answers(running, PARTS)) {
        phoneChat()
        see("1 of 3 done")
        see("Waiting on you")
        see("Reading")
        assertFalse(presses("Buy one of each"))
        press("Parts of Test the housing")
        assertTrue(presses("Buy one of each"))
        type("Your answer", "Yes, up to 40.")
        press("Answer")
        assertEquals("i7", sent("inbox.answer").word("item_id"))
    }

    @Test
    fun stopAsksAboutTheParts() = openApp(answers(running, PARTS)) {
        phoneChat()
        press("Stop")
        see("Stop Ada only")
        assertTrue(computer.params("tasks.update").isEmpty())
        press("Stop all of it")
        assertEquals("true", sent("tasks.update").word("include_subtasks"))
        assertTrue(computer.params("runs.cancel").isEmpty())
    }

    @Test
    fun theResultKeepsItsOwnFilesCardsAndQuote() = openApp(answers(finished)) {
        phoneChat()
        see("Packing list")
        see("The quote")
        assertFalse(has("Older list"))
        press("Show all")
        see("Shipping is included.")
        press("1 of 1 done")
        see("Ask for samples")
        press("Reply")
        type("Message Ada", "How many?")
        press("Send")
        assertEquals("2", sent("bot_chats.send").word("reply_to_seq"))
        assertTrue(computer.params("tasks.comment").isEmpty())
    }

    @Test
    fun aRetryRunsThisTask() = openApp(answers(failed)) {
        phoneChat()
        see("printer is offline")
        press("Try again")
        assertEquals("t2", sent("agents.run_now").word("task_id"))
        see("Asked Ada to try again")
        assertFalse(presses("Try again"))
    }

    @Test
    fun aRequestShowsTheWholeBeforeAYes() = openApp(answers(request) + ("approvals.payload" to "?")) {
        phoneChat()
        see("Send the order to the supplier")
        assertFalse(presses("Approve"))
        assertTrue(computer.params("approvals.decide").isEmpty())
    }

    @Test
    fun earlierResultsOpenInPlace() = openApp(answers(routine)) {
        phoneChat()
        press("3 earlier")
        see("Yesterday")
        see("Failed")
        press("Morning prices")
        assertTrue(computer.params("bot_chats.send").isEmpty())
    }

    @Test
    fun cardsInBothLooks() {
        val scenes = mapOf("parts" to answers(running, PARTS), "result" to answers(finished, FINISHED), "routine" to answers(routine), "failed" to answers(failed),
            "part-failed" to answers(withAgent), "approval" to answers(request, approvalSource), "given" to answers("$given,${received.replace("\"seq\":1", "\"seq\":2")}"))
        for (look in TestLook.entries) for (design in listOf("ashfall", "photocopy")) {
            val chosen = mapOf("zerohead.design" to design)
            fun TestPhone.cards(width: String) {
                for ((name, fixture) in scenes) {
                    computer.answers.putAll(fixture)
                    computer.event("run.updated")
                    computer.event("task.updated")
                    computer.event("inbox.updated")
                    computer.event("bot_chat.changed", """{"task_id":"ch1"}""")
                    when (name) {
                        "parts" -> { see("May I spend"); see("Waiting on you"); assertFalse(has("Waiting on you · Searching")) }
                        "result" -> { see("Packing list"); see("Finished "); gone("Waiting on you"); assertFalse(has("No results yet")) }
                        "routine" -> { see("3 earlier"); press("3 earlier") }
                        "failed" -> see("printer is offline")
                        "part-failed" -> see("Waiting for the parts")
                        "approval" -> {
                            see("Please send 30 housings")
                            if (width == "window") waitFor("the same need in the panel and card") { count("Waiting on you") >= 2 }
                        }
                        "given" -> { see("From Kit, for Launch page"); see("Writing") }
                    }
                    val file = "task-card-$name-$width-$design-${look.file}"
                    picture(file)
                    check(file)
                }
            }
            for (width in listOf(360, 412)) for (size in listOf(1f, 1.6f)) openApp(scenes.getValue("parts"), look, width, 1100, size, chosen = chosen) {
                phoneChat()
                cards("$width-x$size")
            }
            openDesk(scenes.getValue("parts") + needs, look, 1440, 1000, chosen) { openAda(); cards("window") }
        }
    }
}

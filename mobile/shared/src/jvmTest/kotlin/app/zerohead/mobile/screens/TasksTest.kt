@file:OptIn(androidx.compose.ui.test.ExperimentalTestApi::class)

package app.zerohead.mobile.screens

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.performTouchInput
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class TasksTest {
    private val news = """{"id":"r1","title":"Morning news","agent_id":"a1","schedule":{"kind":"daily","at":"09:00"},"time_zone":"UTC","next_due_at":${NOW + 3_600_000}}"""
    private val report = """{"id":"r2","title":"Weekly report","agent_id":"a3","schedule":{"kind":"weekdays","days":["fri"],"at":"16:00"},"time_zone":"UTC","paused":true}"""

    private fun run(id: String, agent: String, task: String, minutes: Int) =
        """{"id":"$id","agent_id":"$agent","task_id":"$task","status":"running","started_at":${NOW - minutes * 60_000L},"created_at":${NOW - minutes * 60_000L}}"""

    /** Something of everything: two that wait for him, two at work, one that failed, and what comes later. */
    private val busy = ANSWERS + mapOf(
        "tasks.list" to """{"tasks":[${taskJson("t1", 1, "Order the parts", "blocked", "a2")},${taskJson("t2", 2, "Compare the prices of three suppliers", "blocked", "a1")},
            ${taskJson("t4", 4, "Test the reader on a small phone", "in_progress", "a3")},${taskJson("t5", 5, "Write the January newsletter", "in_progress", "a1")},
            ${taskJson("t6", 6, "Print the labels", "in_progress", "a2")},${taskJson("t7", 7, "Plan the spring fair", "todo", "a3").replace("\"medium\"", "\"high\"")},
            ${taskJson("t8", 8, "Find a courier", "todo", null)},${taskJson("t10", 10, "Sort the samples", "backlog", "a2")},${taskJson("t9", 9, "Call the printer", "todo", null).replace("\"work\"", "\"personal\"")},
            ${taskJson("t3", 3, "Name the product", "done", "a1")}]}""",
        "runs.list" to """{"runs":[${run("r4", "a3", "t4", 12)},${run("r5", "a1", "t5", 31)},
            {"id":"r6","agent_id":"a2","task_id":"t6","status":"failed","error":"The printer does not answer.","seen_at":null,"started_at":${NOW - 900_000},"finished_at":${NOW - 800_000},"created_at":${NOW - 900_000}}]}""",
        "runs.log" to """{"entries":[{"seq":1,"at":$NOW,"event":{"type":"tool_call","name":"WebFetch","summary":"https://nordic.example/shipping"}}]}""",
        "costs.by_task" to """{"rows":[{"task_id":"t3","cost_e7":3200000},{"task_id":"t7","cost_e7":null,"unpriced":true}]}""",
        "routines.list" to """{"routines":[$news,$report]}""",
    )

    @Test
    fun taskListInEveryLook() = everyLook("tasks-list", busy) {
        press("Tasks")
        see("View and filters")
        see("Need you")
        see("Waiting on you: Send the order to the supplier")
        see("Working, 2")
    }

    @Test
    fun taskListPrintedInBothLights() {
        for (look in TestLook.entries) openApp(busy, look, chosen = mapOf("zerohead.design" to "photocopy")) {
            press("Tasks")
            see("Working, 2")
            picture("tasks-list-photocopy-${look.file}")
            check("tasks, photocopy, ${look.file}")
        }
    }

    @Test
    fun laterTasksAreOneLineUntilTheyAreOpened() = everyLook("tasks-opened", busy) {
        press("Tasks")
        see("Working, 2")
        assertFalse(has("Plan the spring fair"))
        scrollTo("Next, 3")
        press("Next, 3")
        scrollTo("Finished, 1")
        press("Finished, 1")
        scrollTo("Name the product")
        scrollTo("Every week, 2")
        press("Next, 3")
        gone("Plan the spring fair")
        press("Next, 3")
        scrollTo("High priority")
        scrollTo("Every week, 2")
    }

    @Test
    fun whoseTasksAreShownIsChosenBesideTheTitle() = everyLook("tasks-whose", busy) {
        press("Tasks")
        press("Whose tasks: Everyone")
        see("Nobody yet")
        press("My todos")
        see("Whose tasks: My todos")
        see("Call the printer")
        gone("Order the parts")
        press("Whose tasks: My todos")
        press("Bo")
        see("Order the parts")
        gone("Call the printer")
        press("Whose tasks: Bo")
    }

    @Test
    fun byAgentInEveryLook() = everyLook("tasks-by-agent", busy) {
        press("Tasks")
        press("View and filters")
        press("By agent")
        see("Ada, 1")
    }

    @Test
    fun groupedByAgentAndAllTogether() = everyLook("tasks-view", busy) {
        press("Tasks")
        press("View and filters")
        press("By agent")
        see("Ada, 1")
        see("Waiting on you: Send the order to the supplier")
        press("View and filters")
        press("All together")
        gone("Ada, 1")
        scrollTo("Plan the spring fair")
        scrollTo("Tasks", exact = true)
        press("View and filters")
        see("By what it needs")
    }

    @Test
    fun whatIsSearchedForIsNeverFolded() = everyLook("tasks-search", busy) {
        press("Tasks")
        press("View and filters")
        press("Search and filter")
        type("Filter by title or number", "name")
        press("Show 1 task")
        see("Name the product")
        see("Only “name”")
        assertFalse(has("Order the parts"))
        press("Clear filters")
        see("Order the parts")
        press("View and filters")
        press("Search and filter")
        see("Any priority")
    }

    @Test
    fun aTodoIsTickedInTheList() = openApp(busy + ("tasks.update" to """{"task":${taskJson("t9", 9, "Call the printer", "done", null)}}""")) {
        press("Tasks")
        press("Whose tasks: Everyone")
        press("My todos")
        press("Mark Call the printer as done")
        assertEquals("done", sent("tasks.update").word("status"))
    }

    private val regular = ANSWERS + ("routines.list" to """{"routines":[$news,$report]}""")

    @Test
    fun byWhatTheyNeed() = openApp(ANSWERS + ("inbox.list" to ANSWERS.getValue("inbox.list").replace("\"t2\"", "\"other\""))) {
        press("Tasks")
        see("Needs you")
        see("Waiting on you: Send the order to the supplier")
        scrollTo("Working, 1")
        assertFalse(has("Name the product"))
        press("Finished, 1")
        see("Name the product")
    }

    @Test
    fun theWeekInEveryLook() = everyLook("tasks-week", regular) {
        press("Tasks")
        press("Every week, 2")
        see("Morning news")
        assertFalse(has("Add a todo for yourself"))
    }

    @Test
    fun aRoutineIsPausedAndRunOnlyAfterTheYes() = openApp(regular + mapOf(
        "routines.pause" to """{"routine":$news}""",
        "routines.run_now" to """{"routine":$news,"task":${taskJson("t9", 9, "Morning news", "todo", "a1")}}""",
    )) {
        press("Tasks")
        press("Every week, 2")
        scrollTo("Paused. Every Fri")
        press("Pause Morning news")
        assertEquals("r1", sent("routines.pause").word("routine_id"))
        press("Do it now: Morning news")
        see("Give Ada this task now?")
        assertEquals(0, computer.params("routines.run_now").size)
        press("Make the task")
        assertEquals("r1", sent("routines.run_now").word("routine_id"))
        scrollTo("Ada has it now, as task 9.")
    }

    @Test
    fun boardInEveryLook() = everyLook("tasks-board") {
        press("Tasks")
        press("View and filters")
        press("Board")
        see("In progress, 1")
        check("the board")
    }

    @Test
    fun aTask() = openApp(ANSWERS + ("tasks.comment" to "{}")) {
        press("Tasks")
        see("Compare the prices")
        picture("tasks")
        check("tasks")
        press("Compare the prices of three suppliers")
        see("Nordic is cheapest")
        picture("task")
        check("task")
        see("Which colour should the housing be?")
        type("Write to this task", "Yes, with shipping")
        press("Send")
        assertEquals("Yes, with shipping", sent("tasks.comment").word("body"))
    }

    /** A task that Ada answered, with nothing going on. */
    private val answered = QUIET + mapOf(
        "tasks.get" to """{"task":${taskJson("t2", 2, "Compare the prices of three suppliers", "in_review", "a1", ""","created_at":${NOW - 700_000}""")}}""",
        "tasks.comments" to """{"comments":[]}""",
        "runs.list" to """{"runs":[${ended("r1", "a1", "t2", 3_200_000, "Nordic is cheapest, at 12.40 each.")}]}""",
    )

    /** The owner, 2026-12-30: after Send the page kept the last answer, as if nothing had happened. */
    @Test
    fun whatHeWritesStandsUnderTheAnswerWithTheWork() = openApp(answered + ("tasks.comment" to "{}")) {
        press("Tasks")
        press("Compare the prices of three suppliers")
        see("Nordic is cheapest, at 12.40 each.")
        computer.onAsk = { if (it == "tasks.comment") {
            computer.answers["tasks.comments"] = """{"comments":[{"id":"m1","author":"user","body":"And with shipping?","created_at":${NOW - 2_000}}]}"""
            computer.answers["runs.list"] = """{"runs":[{"id":"r2","agent_id":"a1","task_id":"t2","status":"running","started_at":${NOW - 1_000},"created_at":${NOW - 1_000}},${ended("r1", "a1", "t2", 3_200_000, "Nordic is cheapest, at 12.40 each.")}]}"""
        } }
        type("Write to this task", "And with shipping?")
        press("Send")
        assertEquals("And with shipping?", sent("tasks.comment").word("body"))
        computer.event("run.started", """{"run":{"id":"r2","task_id":"t2"}}""")
        see("Ada is working")
        assertFalse(has("last answer"), "an answer from before stands as if it were the new one")
        assertTrue(top("Nordic is cheapest, at 12.40 each.") < top("And with shipping?"), "the answer from before stands above what he wrote")
        assertTrue(top("And with shipping?") < top("Ada is working"), "the work stands under what he wrote")
    }

    /** Before the computer has said anything. */
    @Test
    fun whatHeSendsIsThereAtOnce() = openApp(answered + ("tasks.comment" to "?")) {
        press("Tasks")
        press("Compare the prices of three suppliers")
        see("Nordic is cheapest, at 12.40 each.")
        type("Write to this task", "And with shipping?")
        press("Send")
        see("Sending")
        assertTrue(top("Nordic is cheapest, at 12.40 each.") < top("And with shipping?"))
        assertTrue(top("And with shipping?") < top("Write to this task"), "it is out of the box and among the messages")
    }

    @Test
    fun aTaskAtWorkInEveryLook() = everyLook("task-working", AT_WORK) {
        open()
        see("Ada is working")
        see("And with shipping to Norway?")
    }

    @Test
    fun aTaskThatWaitsForHimInEveryLook() = everyLook("task-waits", WAITS) {
        open()
        // What he has to answer is there without scrolling.
        see("Which colour should the housing be?")
        see("Your answer")
    }

    @Test
    fun aFinishedTaskInEveryLook() = everyLook("task-finished", FINISHED) {
        open()
        see("What Ada did · 9 min · $0.32")
        see("Finished")
        assertFalse(has("Mark as done"))
    }

    @Test
    fun aLongTaskInEveryLook() = everyLook("task-long", longTask(300)) {
        open()
        see("Message 300")
        assertFalse(has("Message 100"), "only what is near is drawn")
    }

    @Test
    fun whoWorksForWhomInEveryLook() = everyLook("task-parts", PARTS) {
        open()
        see("Part of Launch page, for Kit")
        see("1 of 3 done")
        // What a part of a part needs stands above the box, with whose it is.
        see("Bo, for “Buy one of each”")
        see("May I spend 40 euros on samples?")
        scrollTo("Ask Nordic for samples")
        see("Ada gave Bo")
    }

    @Test
    fun theWayToATaskFoldsOutOnAPhone() = openApp(PARTS) {
        open()
        assertFalse(has("We need a launch page"))
        press("Part of Launch page, for Kit")
        see("Your chat with Kit")
        see("You wrote: “We need a launch page”")
        assertTrue(top("Your chat with Kit") < top("Launch page"))
        see("Kit · A part needs you")
        picture("task-trail")
        check("the way to a task")
    }

    /** One row for the whole, which says whose part needs him, and its parts when they are asked for. */
    @Test
    fun theListHasOneRowForAWhole() = openApp(PARTS) {
        press("Tasks")
        see("Launch page")
        see("Bo asks, for “Buy one of each”")
        assertFalse(has("Write down what shipping costs"))
        picture("tasks-by-job")
        press("1 of 5 parts done")
        see("Write down what shipping costs")
        picture("tasks-by-job-open")
        check("the list by the whole")
    }

    @Test
    fun theResultOfAPartFoldsOutInItsLine() = openApp(PARTS) {
        open()
        scrollTo("Ask Nordic for samples")
        assertFalse(has("samples on Monday"))
        press("The result of Ask Nordic for samples")
        see("They send two samples on Monday.")
        picture("task-part-result")
    }

    private val newer = "connect.status" to ANSWERS.getValue("connect.status").replace("\"api_level\":80", "\"api_level\":90")
    private val free = "agents.hold_status" to """{"held":false}"""

    @Test
    fun stopWithThePartsIsOneRequestForAllOfIt() = openApp(PARTS + newer + free + ("tasks.update" to PARTS.getValue("tasks.get"))) {
        open()
        press("Stop")
        see("Stop the parts too?")
        see("Bo works on a part of this.")
        picture("task-stop-whole")
        check("stop with parts, all at once")
        press("Stop all of it")
        gone("Stop the parts too?")
        val asked = sent("tasks.update")
        assertEquals("cancelled", asked.word("status"))
        assertEquals("true", asked.word("include_subtasks"))
        assertTrue(computer.params("runs.cancel").isEmpty())
    }

    @Test
    fun stopWithoutThePartsEndsOnlyItsRun() = openApp(PARTS + newer + free + ("tasks.update" to PARTS.getValue("tasks.get"))) {
        open()
        press("Stop")
        press("Stop Ada only")
        gone("Stop the parts too?")
        assertEquals("r5", sent("runs.cancel").word("run_id"))
        assertTrue(computer.params("tasks.update").isEmpty())
    }

    /** Also when nobody works on it now: a part that has not started yet would still start. */
    @Test
    fun aTaskThatOnlyWaitsForItsPartsIsStoppedWithThem() = openApp(PARTS + newer + free + mapOf(
        "tasks.update" to PARTS.getValue("tasks.get"), "runs.list" to """{"runs":[]}""", "runs.list task_id=t2" to """{"runs":[]}""",
    )) {
        open()
        press("Stop")
        see("Stop this and its parts?")
        see("Nobody works on its open parts now.")
        picture("task-stop-waiting")
        press("Stop all of it")
        gone("Stop this and its parts?")
        assertEquals("true", sent("tasks.update").word("include_subtasks"))
    }

    @Test
    fun onAnOlderComputerStopAsksAboutThePartsAndClosesNothing() = openApp(PARTS) {
        open()
        press("Stop")
        see("Stop the parts too?")
        see("Bo works on a part of this.")
        picture("task-stop-parts")
        check("stop with parts")
        press("Stop all of them")
        waitFor("both to stop") { computer.params("runs.cancel").size == 2 }
        assertEquals(listOf("r5", "r6"), computer.params("runs.cancel").map { it.word("run_id") })
        // A part that is closed would wake the one who handed it on.
        assertTrue(computer.params("tasks.update").isEmpty())
    }

    @Test
    fun itsDetailsAreASheetOnAPhone() = openApp(FINISHED) {
        open()
        press("Details")
        see("Who does it")
        press("Change the task")
        type("Title", "Compare four suppliers")
        see("Save changes")
        picture("task-details")
        check("the details of a task")
        press("Close")
        gone("Who does it")
        // What was not saved is there again.
        press("Details")
        see("Save changes")
        assertTrue(has("Compare four suppliers"))
    }

    @Test
    fun whatAnAgentDidOpensUnderItsAnswer() = openApp(FINISHED + ("runs.get" to """{"run":${ended("r1", "a1", "t2", 3_200_000, "Nordic.")}}""")) {
        open()
        press("What Ada did · 9 min · $0.32")
        see("Ada started working.")
        see("How did this run go?")
        press("Show the raw log")
        see("Raw log")
    }

    @Test
    fun whyNobodyStartsIsSaid() = openApp(answered + mapOf(
        "agents.list" to """{"agents":[${agentJson("a1", "Ada", "Writes").replace("\"active\"", "\"paused\"")}]}""",
        "agents.update" to """{"agent":${agentJson("a1", "Ada", "Writes")}}""",
        "tasks.comment" to """{"comment":{"id":"m1","author":"user","body":"And now?","created_at":${NOW - 2_000}}}""",
    )) {
        open()
        computer.onAsk = { if (it == "tasks.comment") computer.answers["tasks.comments"] = """{"comments":[{"id":"m1","author":"user","body":"And now?","created_at":${NOW - 2_000}}]}""" }
        type("Write to this task", "And now?")
        press("Send")
        see("Ada is paused. It goes on with this once you resume it.")
        picture("task-paused")
        press("Resume, Ada")
        assertEquals("active", sent("agents.update").word("status"))
    }

    /** The message is in the task, and only the second step failed. It is never written again. */
    @Test
    fun aFinishedTaskThatCouldNotBeReopenedSaysSo() = openApp(FINISHED + mapOf(
        "tasks.comment" to """{"comment":{"id":"m9","author":"user","body":"One more thing","created_at":$NOW}}""", "tasks.update" to "!The task has open blockers.",
    )) {
        open()
        computer.onAsk = { if (it == "tasks.comment") computer.answers["tasks.comments"] = """{"comments":[{"id":"m9","author":"user","body":"One more thing","created_at":$NOW}]}""" }
        type("Write to this task", "One more thing")
        see("Sending this reopens the task and wakes Ada.")
        press("Send")
        see("This task is finished, so nobody starts on it.")
        assertEquals("todo", sent("tasks.update").word("status"))
        press("Reopen")
        see("The task has open blockers.")
        assertEquals(1, computer.params("tasks.comment").size)
    }

    @Test
    fun aTodoOfHisOwnStaysASimplePage() = openApp(ANSWERS + ("tasks.get" to """{"task":${taskJson("t2", 2, "Compare the prices of three suppliers", "todo", null).replace("\"work\"", "\"personal\"")}}""")) {
        open()
        see("You · Personal todo")
        assertFalse(has("What Ada did"))
        picture("task-todo")
        check("a todo")
    }

    private fun TestPhone.open() {
        press("Tasks")
        see("View and filters")
        if (!has("Compare the prices of three suppliers")) press(if (has("1 of 5 parts done")) "1 of 5 parts done" else "Finished, 1")
        press("Compare the prices of three suppliers")
        see("Write to this task")
    }

    /** An agent's task starts in its chat, so here is only a box for himself. */
    @Test
    fun onlyATodoOfHisOwnIsAddedHere() = openApp(ANSWERS + ("tasks.create" to """{"task":${taskJson("t9", 9, "Call the printer", "todo", null).replace("\"work\"", "\"personal\"")}}""")) {
        press("Tasks")
        type("Add a todo for yourself", "Call the printer")
        press("Add todo")
        val made = sent("tasks.create")
        assertEquals("personal", made.word("kind"))
        assertFalse("assignee_agent_id" in made)
        see("Personal todo #9 created.")
        assertFalse(presses("New task"))
    }

    @Test
    fun aTaskThatIsGoneSaysSo() = openApp(ANSWERS - "tasks.get") {
        press("Tasks")
        press("Compare the prices of three suppliers")
        see("This task is gone.")
        picture("task-gone")
        assertFalse(has("Try again"))
        assertFalse(has("Write to this task"))
    }

    @Test
    fun theTitleAndTheBoxStayWhileReadingBack() = openApp(ANSWERS + ("tasks.comments" to
        """{"comments":[${(1..40).joinToString(",") { """{"id":"m$it","author":"user","body":"Message $it","created_at":${NOW - 100_000 + it * 1_000}}""" }}]}""")) {
        press("Tasks")
        press("Compare the prices of three suppliers")
        see("Message 40")
        ui.onNode(hasScrollToNodeAction()).performTouchInput { down(center); repeat(5) { moveBy(Offset(0f, 100f)) }; up() }
        see("Back to latest")
        see("Details")
        see("Write to this task")
        picture("task-reading-back")
        press("Back to latest")
        see("Message 40")
        gone("Back to latest")
    }

    private val skill = """{"name":"prices","label":"Compare prices","description":"Finds the cheapest","kind":"skill","skill_path":"skills/prices.md","skill_scope":"team","qualified_name":"company:prices"}"""
    private val withSkills = ANSWERS + mapOf(
        "slash.catalog" to """{"entries":[$skill,{"name":"model","label":"Model","description":"","kind":"control","qualified_name":"model"}]}""",
        "skills.list" to """{"skills":[{"path":"skills/prices.md","slug":"prices","scope":"team","name":"Compare prices","slash":"prices","team_id":"g1"}]}""",
    )

    @Test
    fun aSlashOffersSkillsInTheBoxOfATask() = openApp(answered + withSkills.filterKeys { it in setOf("slash.catalog", "skills.list") } + mapOf(
        "slash.execute" to """{"kind":"dispatch_ready"}""", "tasks.comment" to "{}",
    )) {
        open()
        type("Write to this task", "for the housing /pri")
        see("Finds the cheapest")
        picture("task-skills")
        assertFalse(has("/model"))
        press("/prices")
        press("Send")
        assertEquals("/prices for the housing", sent("tasks.comment").word("body"))
    }

    @Test
    fun aSkillTheAssigneeCannotReachIsNotSent() = openApp(answered + withSkills.filterKeys { it == "skills.list" } + ("slash.catalog" to """{"entries":[]}""")) {
        open()
        type("Write to this task", "/prices for the housing")
        see("This assignee cannot reach the selected skill.")
        assertFalse(enabled("Send"))
    }
}

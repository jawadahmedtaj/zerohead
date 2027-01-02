@file:OptIn(ExperimentalTestApi::class)

package app.zerohead.mobile.desktop

import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.onFirst
import app.zerohead.mobile.screens.AT_WORK
import app.zerohead.mobile.screens.FINISHED
import app.zerohead.mobile.screens.NOW
import app.zerohead.mobile.screens.PARTS
import app.zerohead.mobile.screens.TestLook
import app.zerohead.mobile.screens.TestPhone
import app.zerohead.mobile.screens.WAITS
import app.zerohead.mobile.screens.longTask
import app.zerohead.mobile.screens.word
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** A task as a conversation in a window (`plan/63` §2). */
class TaskDeskTest {
    private fun TestPhone.openTask(part: Boolean = false) {
        waitFor("the company") { has("Today") }
        press("Tasks")
        see("More filters")
        if (part) press("1 of 5 parts done") else if (!has("Compare the prices of three suppliers")) press("Finished, 1")
        press("Compare the prices of three suppliers")
        see("Write to this task")
    }

    /** Writes [text] into the box, which has the focus then, and presses Enter. */
    private fun TestPhone.enter(at: TestDesk, text: String) {
        type("Write to this task", text)
        val box = ui.onAllNodes(hasContentDescription("Write to this task") and SemanticsMatcher.keyIsDefined(SemanticsActions.RequestFocus)).onFirst().fetchSemanticsNode()
        main { assertTrue(box.config[SemanticsActions.RequestFocus].action!!()) }
        ui.waitForIdle()
        key(at, Key.Enter)
    }

    @Test
    fun inEveryLook() {
        for ((name, answers, words) in listOf(
            Triple("working", AT_WORK, "Ada is working"), Triple("waits", WAITS, "Which colour should the housing be?"),
            Triple("finished", FINISHED, "What Ada did · 9 min · $0.32"), Triple("long", longTask(300), "Message 300"), Triple("parts", PARTS, "May I spend 40 euros on samples?"),
        )) for (look in TestLook.entries) openDesk(answers, look, 1440, 900) {
            openTask(part = name == "parts")
            see(words)
            picture("desk-task-$name-${look.file}")
            check("a task, $name, ${look.file}")
            press("Hide the list")
            see("Who does it")
            picture("desk-task-$name-whole-${look.file}")
            check("a task with its details, $name, ${look.file}")
        }
    }

    /** What needs him is over the talk, and what can be done with the task is under one button. */
    @Test
    fun whatNeedsHimIsOverTheTalk() = openDesk(WAITS, width = 1440, height = 900) {
        openTask()
        see("What happened")
        assertTrue(top("Which colour should the housing be?") < top("What happened"))
        assertTrue(top("What happened") < top("Write to this task"))
        press("More for this task")
        press("Mark as done")
        assertEquals("done", sent("tasks.update").word("status"))
    }

    @Test
    fun aTaskFitsEveryWidth() {
        for (width in listOf(700, 1000, 2000)) for (answers in listOf(WAITS, PARTS)) openDesk(answers, width = width, height = 700) {
            openTask(part = answers === PARTS)
            check("a task at $width")
            if (answers === PARTS) {
                press("Part of Launch page, for Kit")
                see("Your chat with Kit")
                check("a task with its way at $width")
            }
        }
    }

    @Test
    fun enterSendsAndTheMessageStaysOnItsWayWithoutTheTask() = openDesk(FINISHED + ("tasks.comment" to "{}") + ("tasks.update" to """{"task":{"id":"t2","number":2,"title":"x","status":"todo"}}""")) { at ->
        openTask()
        computer.stop()
        waitFor("the connection to be gone") { has("onnect") }
        enter(at, "And in blue?")
        see("Waiting for the connection")
        press("Library")
        gone("And in blue?")
        computer.start()
        assertEquals("And in blue?", sent("tasks.comment").word("body"))
        assertEquals("todo", sent("tasks.update").word("status"))
    }

    /** A task writes twice what comes twice. */
    @Test
    fun aLostAnswerIsLookedUpAfterARestartAndNotWrittenTwice() {
        var kept = emptyMap<String, String>()
        openDesk(FINISHED + ("tasks.comment" to "?")) { at ->
            openTask()
            enter(at, "Only once")
            see("Sending")
            sent("tasks.comment")
            kept = mapOf("zerohead.outbox.here" to checkNotNull(at.platform.settings.get("zerohead.outbox.here")))
        }
        // It did arrive, and only the answer was lost.
        openDesk(FINISHED + ("tasks.comments" to """{"comments":[{"id":"m1","author":"user","body":"Only once","created_at":$NOW}]}"""), chosen = kept) { at ->
            openTask()
            see("Only once")
            waitFor("nothing to wait") { at.platform.settings.get("zerohead.outbox.here") == null }
            assertTrue(computer.params("tasks.comment").isEmpty())
            assertEquals(1, count("Only once"))
        }
    }

    @Test
    fun aRefusedMessageComesBackIntoTheBox() = openDesk(FINISHED + ("tasks.comment" to "!Ada was archived.")) { at ->
        openTask()
        enter(at, "Hello?")
        see("Ada was archived.")
        gone("Sending")
        assertEquals(1, count("Hello?"))
        assertEquals(1, computer.params("tasks.comment").size)
    }

    @Test
    fun theDetailsStandBesideItAndCloseWithAKey() = openDesk(FINISHED, width = 1500) { at ->
        openTask()
        press("Hide the list")
        see("Who does it")
        key(at, Key.J, control = true)
        gone("Who does it")
        press("Details")
        see("Who does it")
        press("Close the panel")
        gone("Who does it")
    }

    @Test
    fun aTaskThatIsOpenedAgainStandsWhereNewThingsBegin() {
        val before = "zerohead.task_seen" to """{"t2":${NOW - 100 * 12_000L}}"""
        openDesk(longTask(300), chosen = mapOf(before)) { at ->
            openTask()
            see("New")
            see("Message 201")
            // The list beside it has the answer in its line.
            assertEquals(0, count("Message 300"))
            press("New messages")
            see("Message 300")
            waitFor("it to be read") { at.platform.settings.get("zerohead.task_seen") != before.second }
        }
    }

    @Test
    fun aQuestionIsWhereItOpensAlsoWithNewThingsAbove() = openDesk(WAITS, chosen = mapOf("zerohead.task_seen" to """{"t2":1}""")) {
        openTask()
        see("Which colour should the housing be?")
        assertFalse(has("Back to latest") || has("New messages"))
    }
}

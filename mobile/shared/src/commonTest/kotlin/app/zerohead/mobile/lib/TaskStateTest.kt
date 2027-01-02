package app.zerohead.mobile.lib

import app.zerohead.mobile.model.Task
import app.zerohead.mobile.parts.Tone
import kotlin.test.Test
import kotlin.test.assertEquals

class TaskStateTest {
    private fun task(id: String, status: String = "todo", kind: String = "work", agent: String? = "a") =
        Task(id, 1, id, status = status, kind = kind, assigneeAgentId = agent)

    @Test
    fun theWordsOfATask() {
        fun words(task: Task, facts: TaskStateFacts = TaskStateFacts(0)) = taskState(task, facts).text
        assertEquals("Next up", words(task("t")))
        assertEquals("Needs an agent", words(task("t", agent = null)))
        assertEquals("Needs an agent", words(task("t", "backlog", agent = null)))
        assertEquals("With its team", words(task("t", agent = null).copy(assigneeTeamId = "g")))
        assertEquals("Waiting on you", words(task("t", "done"), TaskStateFacts(0, approval = true)))
        assertEquals("In review, waiting on you", words(task("t", "in_review")))
        assertEquals("Waiting on you", words(task("t", "in_review").copy(reviewAsk = "Check the draft")))
        assertEquals("Cancelled", words(task("t", "cancelled"), TaskStateFacts(0, pickAgent = true)))
    }

    @Test
    fun theSameTasksByWhatTheyNeed() {
        val tasks = listOf(
            task("next"), task("done", "done"), task("alive"), task("failed"), task("again"), task("mine", kind = "personal"),
            task("mine-done", "done", "personal"), task("asks"), task("asks-done", "done"),
        )
        val groups = groupByState(tasks) {
            when (it.id) {
                "alive" -> TaskState("", Tone.ALIVE)
                "failed" -> TaskState("", Tone.YOU, failed = true)
                "again" -> TaskState("", failed = true)
                "asks", "asks-done" -> TaskState("", Tone.YOU)
                else -> TaskState("")
            }
        }
        assertEquals(
            listOf(
                TaskNeed.WAITING to listOf("asks", "asks-done"), TaskNeed.WORKING to listOf("alive"), TaskNeed.FAILED to listOf("failed", "again"),
                TaskNeed.PERSONAL to listOf("mine"), TaskNeed.NEXT to listOf("next"), TaskNeed.OVER to listOf("done", "mine-done"),
            ),
            groups.map { (need, list) -> need to list.map { it.id } },
        )
    }
}

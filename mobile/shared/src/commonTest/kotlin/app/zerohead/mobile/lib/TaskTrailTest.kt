package app.zerohead.mobile.lib

import app.zerohead.mobile.model.Task
import app.zerohead.mobile.parts.Tone
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class TaskTrailTest {
    private fun task(id: String, number: Long, parent: String? = null, status: String = "todo", kind: String = "work") =
        Task(id, number, id, status = status, kind = kind, assigneeAgentId = "a", parentTaskId = parent)

    @Test
    fun aLongWayKeepsItsEnds() {
        assertNull(listOf(1, 2, 3, 4).trailEnds())
        assertEquals(1 to listOf(5, 6), listOf(1, 2, 3, 4, 5, 6).trailEnds())
    }

    @Test
    fun everyTaskStandsUnderItsWholeOnce() {
        val tasks = listOf(
            task("chat", 1, kind = "chat"), task("whole", 2, "chat"), task("b", 4, "whole"), task("a", 3, "whole", "done"), task("deep", 5, "a", "done"),
            task("over", 6, status = "done"), task("left", 7, "over"),
        )
        val jobs = jobsOf(tasks)
        // What is open under something that is over stands by itself.
        assertEquals(listOf("whole", "over", "left"), jobs.map { it.whole.id })
        assertEquals(listOf("a" to 0, "deep" to 1, "b" to 0), jobs.first().parts.map { (part, depth) -> part.id to depth })
    }

    @Test
    fun aWholeIsAtWorkWhileAPartIs() {
        val tasks = listOf(task("whole", 1), task("part", 2, "whole"), task("asks", 3, "whole"), task("below", 4, "asks"))
        val states = mapOf("part" to TaskState("Running", Tone.ALIVE), "asks" to TaskState("Waiting on you", Tone.YOU), "below" to TaskState("Waiting on you", Tone.YOU))
        val state = { task: Task -> states[task.id] ?: TaskState("Next up") }
        assertEquals(TaskState("Ada works on “part”", Tone.ALIVE), jobState(jobsOf(tasks.take(2)).single(), state) { "Ada" })
        assertEquals(TaskState("Ada needs you, for “asks”", Tone.YOU), jobState(jobsOf(tasks).single(), state) { "Ada" })
        val one = jobsOf(tasks.take(2)).single()
        fun whole(part: TaskState, own: TaskState = TaskState("In progress")) = jobState(one, { if (it.id == "part") part else own }) { "Ada" }
        // Nothing that needs him may hide under a calm row, also while the whole works.
        assertEquals(TaskState("Ada could not finish “part”", Tone.YOU, failed = true), whole(TaskState("Failed", Tone.YOU, failed = true)))
        assertEquals(TaskState("Ada needs you, for “part”", Tone.YOU), whole(TaskState("In review, waiting on you", Tone.YOU), TaskState("Running", Tone.ALIVE)))
        assertEquals(TaskState("Ada could not finish “part”", failed = true), whole(TaskState("Last run failed", failed = true)))
        assertEquals(TaskState("In progress"), whole(TaskState("Next up")))
        // The part that asks is named, and not the one that waits for it.
        assertEquals(listOf("below", "part"), partsNow(tasks.first(), tasks, state).map { it.id })
    }
}

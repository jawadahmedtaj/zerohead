package app.zerohead.mobile.lib

import app.zerohead.mobile.model.Task
import app.zerohead.mobile.parts.Tone

/* How a task hangs together with the others (`plan/72` §3 and §4). */

/** The first step and the last two of a long way, or null when all of it stands there. */
fun <T> List<T>.trailEnds(): Pair<T, List<T>>? = if (size > 4) first() to takeLast(2) else null

/** The parts of [task] that go on or wait for the owner, his first. Of a part and what it waits for only the last one. */
fun partsNow(task: Task, all: List<Task>, state: (Task) -> TaskState): List<Task> {
    val below = taskDescendants(all, task.id)
    val now = all.filter { it.id in below && it.kind != "personal" }.associateWith(state).filterValues { it.tone == Tone.YOU || it.tone == Tone.ALIVE }
    val above = now.filterValues { it.tone == Tone.YOU }.keys.flatMap { partOf(it, all) }.map { it.id }.toSet()
    return now.filterNot { (one, its) -> its.tone == Tone.YOU && one.id in above }.entries.sortedBy { it.value.tone != Tone.YOU }.map { it.key }
}

/** A whole with everything under it, each part with how deep it stands. */
class Job(val whole: Task, val parts: List<Pair<Task, Int>>)

/**
 * The tasks by the whole they belong to, in the order of [tasks]. A part that is open while the one
 * above it is over stands by itself, or nobody would find it.
 */
fun jobsOf(tasks: List<Task>): List<Job> {
    val work = tasks.filter { it.kind != "chat" }
    val byId = work.associateBy { it.id }
    val above = work.associate { one -> one.id to byId[one.parentTaskId]?.takeIf { it.kind != "personal" && one.kind != "personal" && (it.open || !one.open) }?.id }
    val parts = work.groupBy { above[it.id] }
    val seen = mutableSetOf<String>()
    fun under(id: String, depth: Int): List<Pair<Task, Int>> = parts[id].orEmpty().sortedBy { it.number }.filter { seen.add(it.id) }.flatMap { listOf(it to depth) + under(it.id, depth + 1) }
    return parts[null].orEmpty().map { whole -> seen.add(whole.id); Job(whole, under(whole.id, 0)) }
}

/** What a whole is doing. A part that needs the owner, works or failed is named, because it is folded under it. */
fun jobState(job: Job, state: (Task) -> TaskState, nameOf: (String) -> String): TaskState {
    val own = state(job.whole)
    if (own.tone == Tone.YOU || !job.whole.open) return own
    val parts = job.parts.map { it.first to state(it.first) }
    val (part, its) = parts.firstOrNull { it.second.tone == Tone.YOU }
        ?: if (own.tone == Tone.ALIVE || own.failed) return own else parts.firstOrNull { it.second.tone == Tone.ALIVE } ?: parts.firstOrNull { it.second.failed } ?: return own
    val who = part.assigneeAgentId?.let(nameOf) ?: "Somebody"
    val words = when {
        its.failed -> "$who could not finish “${part.title}”"
        its.tone == Tone.YOU -> "$who needs you, for “${part.title}”"
        else -> "$who works on “${part.title}”"
    }
    return TaskState(words, its.tone, its.failed)
}

package app.zerohead.mobile.lib

import app.zerohead.mobile.model.Agent
import app.zerohead.mobile.model.Approval
import app.zerohead.mobile.model.BotTask
import app.zerohead.mobile.model.InboxItem
import app.zerohead.mobile.model.Run
import app.zerohead.mobile.model.Task
import app.zerohead.mobile.model.needsYou
import app.zerohead.mobile.parts.Tone


data class TaskState(val text: String, val tone: Tone = Tone.NONE, val failed: Boolean = false)

class TaskStateFacts(
    val now: Long,
    val agent: Agent? = null,
    /** An approval of this task waits. */
    val approval: Boolean = false,
    /** A run of it failed and the owner did not open it yet. */
    val failedUnseen: Boolean = false,
    /** Its runs, the newest first. */
    val runs: List<Run> = emptyList(),
    /** It was given to a team and the owner has to say who does it. */
    val pickAgent: Boolean = false,
    val stuck: Boolean = false,
    /** A chat also knows about runs outside the newest hundred. */
    val live: String? = null,
)

/** Built once for the list. A question about a part also waits on every task above it. */
internal class TaskStates(
    tasks: List<Task>, agents: List<Agent>, runs: List<Run>, unseen: List<Run>, approvals: List<Approval>, inbox: List<InboxItem>,
    private val now: Long,
) : (Task) -> TaskState {
    private val byId = tasks.associateBy { it.id }
    private val byAgent = agents.associateBy { it.id }
    private val byTask = runs.groupBy { it.taskId }
    private val parents = tasks.filter { it.open && it.kind != "chat" }.mapNotNull { it.parentTaskId }.toSet()
    private val failed = unseen.filter { it.status == "failed" && it.seenAt == null }.mapNotNull { it.taskId }.toSet()
    private val pick = inbox.filter { it.needsYou && it.kind == "team_task" }.mapNotNull { it.taskId }.toSet()
    private val asking = buildSet<String> {
        addAll(approvals.filter { it.status == "pending" }.mapNotNull { it.taskId })
        addAll(inbox.filter { it.needsYou && it.kind != "team_task" }.mapNotNull { it.taskId })
        for (id in this.toList() + pick) {
            var parent = byId[id]?.parentTaskId
            while (parent != null && add(parent)) parent = byId[parent]?.parentTaskId
        }
    }

    fun stuck(task: Task) = task.status == "blocked" && task.id !in parents && task.blockedBy.all { byId[it]?.open == false } &&
        byTask[task.id].orEmpty().none { !it.isOver }

    override fun invoke(task: Task) = state(task, null)

    fun card(line: BotTask, agent: String?, live: String, end: String? = null): TaskState {
        val task = byId[line.id]?.copy(status = line.status, assigneeAgentId = agent)
            ?: Task(line.id, line.number, line.title, status = line.status, kind = line.kind, assigneeAgentId = agent)
        return state(task, end ?: live)
    }

    private fun state(task: Task, live: String?) = taskState(task, TaskStateFacts(
        now, byAgent[task.assigneeAgentId], task.id in asking, task.id in failed, byTask[task.id].orEmpty(), task.id in pick, stuck(task), live,
    ))
}

/** A run whose work goes on by itself after its time was over (`plan/57`). */
const val OUT_OF_TIME_CONTINUING = "Ran out of time, continuing"

/**
 * What a task is doing, in words, first match wins: waiting on the owner, a failed run not yet opened,
 * a run going, its agent held, then its own status. One that is over says so and nothing else.
 */
fun taskState(task: Task, facts: TaskStateFacts): TaskState {
    fun you(text: String) = TaskState(text, Tone.YOU)
    if (task.kind == "personal") return TaskState(taskStatus(task.status))
    if (facts.approval) return you("Waiting on you")
    if (facts.failedUnseen) return TaskState("Failed", Tone.YOU, failed = true)
    if (facts.pickAgent && task.open) return you("Pick an agent")
    if (!task.open) return TaskState(if (task.status == "cancelled") "Cancelled" else if (task.updatedAt == 0L) "Done" else "Finished ${agoWords(task.updatedAt, facts.now)}")
    if (facts.live == "needs" && task.status != "in_review" && !facts.stuck) return you("Waiting on you")
    facts.runs.firstOrNull { it.status == "running" }?.let {
        return TaskState("Running, ${shortDuration(it.startedAt ?: it.createdAt, facts.now).replaceFirstChar(Char::lowercase)}", Tone.ALIVE)
    }
    if (facts.runs.any { it.status == "queued" }) return TaskState("Starting")
    if (facts.live == "working") return TaskState("Running", Tone.ALIVE)
    if (task.status == "in_review" || facts.live == "review") return you(if (task.reviewAsk != null) "Waiting on you" else "In review, waiting on you")
    if (facts.runs.firstOrNull()?.status == "timed_out" && task.status != "blocked") {
        return if (facts.runs.first().continues) TaskState(OUT_OF_TIME_CONTINUING) else TaskState("Ran out of time")
    }
    if (facts.live == "failed" || facts.runs.firstOrNull()?.status == "failed") return TaskState("Last run failed", failed = true)
    if (facts.live == "stopped" || facts.runs.firstOrNull()?.status == "cancelled") return TaskState("Stopped")
    if (facts.stuck) return you("Blocked, waiting on you")
    facts.agent?.let { agent ->
        if (heldBySpendFault(agent)) return you("Held until you acknowledge")
        if (heldByCompanyBudget(agent)) return you("Held, company budget used up")
        if (heldByTeamBudget(agent)) return you("Held, team budget used up")
        if (heldByOwnBudget(agent)) return you("Held, budget used up")
    }
    val waits = task.status == "backlog" || task.status == "todo"
    return TaskState(
        when {
            waits && task.assigneeAgentId == null -> if (task.assigneeTeamId != null) "With its team" else "Needs an agent"
            task.status == "todo" -> "Next up"
            else -> taskStatus(task.status)
        },
    )
}

/** By what a task needs: the owner, nobody because it goes on, a second try, or a start. */
enum class TaskNeed(val label: String) {
    WAITING("Needs you"), WORKING("Working now"), FAILED("Couldn’t finish"), PERSONAL("My todos"), NEXT("Next"), OVER("Finished")
}

/** It says what [state] says of the row, so a heading and its rows never disagree. Each keeps the order of [tasks]. */
fun groupByState(tasks: List<Task>, state: (Task) -> TaskState): List<Pair<TaskNeed, List<Task>>> = tasks.groupBy { task ->
    val now = state(task)
    when {
        task.kind == "personal" -> if (task.open) TaskNeed.PERSONAL else TaskNeed.OVER
        // One that is done can still ask something.
        !task.open && now.tone != Tone.YOU -> TaskNeed.OVER
        now.failed -> TaskNeed.FAILED
        now.tone == Tone.YOU -> TaskNeed.WAITING
        now.tone == Tone.ALIVE -> TaskNeed.WORKING
        else -> TaskNeed.NEXT
    }
}.toList().sortedBy { it.first }

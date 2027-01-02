package app.zerohead.mobile.data

import app.zerohead.mobile.model.Occasion
import app.zerohead.mobile.model.StepsOfTask
import app.zerohead.mobile.model.Task
import app.zerohead.mobile.model.TaskBegan
import app.zerohead.mobile.model.TaskComment
import app.zerohead.mobile.model.TaskCost
import app.zerohead.mobile.model.TaskFile
import app.zerohead.mobile.model.TaskTrackerLink
import app.zerohead.mobile.rpc.ServerEvent
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put

val CompanyApi.tasks get() = TasksApi(this)

/** What a new task says. Only [title] is needed. */
data class NewTask(
    val title: String,
    val description: String = "",
    val agent: String? = null,
    val team: String? = null,
    /** A todo of the owner himself: nobody runs for it. */
    val personal: Boolean = false,
    /** Null is none. [inheritProject] leaves it to the agent's own default. */
    val project: String? = null,
    val inheritProject: Boolean = true,
    val kind: String = "work",
    val status: String? = null,
    val priority: String? = null,
    val parent: String? = null,
    val blockers: List<String> = emptyList(),
    val model: String? = null,
    val effort: String? = null,
    val files: List<String> = emptyList(),
    /** The chat it is made in. The same [key] in the same chat gives the same task again. */
    val chat: String? = null,
    val key: String? = null,
)

class TasksApi internal constructor(private val company: CompanyApi) {
    suspend fun list(): List<Task> = company.read("tasks.list").field("tasks")

    /** The chats of [agent], which are in no list of tasks. */
    suspend fun chatsOf(agent: String): List<Task> = company.read("tasks.list") { put("assignee_agent_id", agent); put("kind", "chat") }.field("tasks")

    suspend fun get(task: String): Task = company.read("tasks.get") { put("task_id", task) }.field("task")

    /** Null when a task began it, and on a computer that does not say it. */
    suspend fun began(task: String): TaskBegan? = company.read("tasks.get") { put("task_id", task) }.jsonObject["began_in"]?.whole<TaskBegan?>()

    /** The occasion a task is a step of, when it is one. */
    suspend fun steps(task: String): StepsOfTask = company.read("steps.of_task") { put("task_id", task) }.whole()

    /** Lets a stopped occasion go on, with [agent] for the next step this time. */
    suspend fun goOn(occasion: String, agent: String?): Occasion = company.change("steps.go_on") {
        put("occasion_id", occasion)
        agent?.let { put("agent_id", it) }
    }.field("occasion")

    suspend fun comments(task: String): List<TaskComment> = company.read("tasks.comments") { put("task_id", task) }.field("comments")

    suspend fun create(new: NewTask): Task = company.change("tasks.create") {
        put("title", new.title)
        put("description", new.description)
        put("kind", if (new.personal) "personal" else new.kind)
        new.agent?.let { put("assignee_agent_id", it) }
        new.team?.let { put("assignee_team_id", it) }
        if (!new.inheritProject) put("project_id", new.project)
        new.status?.let { put("status", it) }
        new.priority?.let { put("priority", it) }
        new.parent?.let { put("parent_task_id", it) }
        new.model?.let { put("model_override", it) }
        new.effort?.let { put("effort_override", it) }
        if (new.blockers.isNotEmpty()) put("blocked_by", strings(new.blockers))
        if (new.files.isNotEmpty()) put("staged_upload_ids", strings(new.files))
        new.chat?.let { put("chat_task_id", it) }
        new.key?.let { put("key", it) }
    }.field("task")

    /** Gives the message as the task has it, when the computer says it. */
    suspend fun comment(task: String, body: String, files: List<String> = emptyList()): TaskComment? {
        val answer = company.change("tasks.comment") {
            put("task_id", task)
            put("body", body)
            if (files.isNotEmpty()) put("staged_upload_ids", strings(files))
        }
        return runCatching { answer.field<TaskComment>("comment") }.getOrNull()
    }

    suspend fun update(task: String, patch: JsonObjectBuilder.() -> Unit): Task = company.change("tasks.update") {
        put("task_id", task)
        patch()
    }.field("task")

    suspend fun setStatus(task: String, status: String, includeSubtasks: Boolean? = null): Task = update(task) {
        put("status", status)
        includeSubtasks?.let { put("include_subtasks", it) }
    }

    suspend fun attachments(task: String): List<TaskFile> {
        val files: List<JsonObject> = company.read("attachments.list") { put("task_id", task) }.field("attachments")
        return files.map { node ->
            TaskFile(node.whole(), node["run_id"]?.whole<String?>(), node["comment_id"]?.whole<String?>(), node["created_at"]?.whole<Long?>() ?: 0)
        }
    }

    suspend fun trackerLinks(tasks: List<String>): Map<String, List<TaskTrackerLink>> = buildMap {
        for (batch in tasks.distinct().sorted().chunked(100)) {
            val links: Map<String, List<TaskTrackerLink>> = company.read("trackers.links_list") {
                put("task_ids", strings(batch))
            }.field("links")
            putAll(links)
        }
    }

    suspend fun syncTracker(integration: String): JsonObject = company.change("trackers.sync_now") {
        put("integration_id", integration)
    }.whole()

    suspend fun worktreeDiff(task: String): JsonObject = company.read("tasks.worktree_diff") { put("task_id", task) }.whole()

    suspend fun fileDiff(task: String, path: String): JsonObject = company.read("tasks.worktree_file_diff") {
        put("task_id", task)
        put("path", path)
    }.whole()

    suspend fun merge(task: String, strategy: String, message: String?, cleanup: Boolean): JsonObject =
        company.change("tasks.worktree_merge") {
            put("task_id", task)
            put("strategy", strategy)
            message?.let { put("commit_message", it) }
            put("cleanup", cleanup)
        }.whole()

    suspend fun openPullRequest(task: String): JsonObject =
        company.change("tasks.worktree_open_pr") { put("task_id", task) }.whole()

    suspend fun discard(task: String, force: Boolean): JsonObject =
        company.change("tasks.worktree_discard") {
            put("task_id", task)
            put("force", force)
        }.whole()

    suspend fun runNow(task: String, agent: String) {
        company.change("agents.run_now") {
            put("task_id", task)
            put("agent_id", agent)
        }
    }

    suspend fun costs(): List<TaskCost> = company.read("costs.by_task").field("rows")

}

object TaskChanges {
    fun list(event: ServerEvent) = event.name == "task.created" || event.name == "task.updated" ||
        event.name == "approval.decided" || event.name == "tracker.synced" || event.name == "task.worktree_updated"

    /** One task. */
    fun one(event: ServerEvent, task: String) = when (event.name) {
        "task.updated" -> event.idOf("task") == task
        "task.worktree_updated" -> event.id("task_id") == task
        "approval.decided", "tracker.synced", "tracker.updated" -> true
        else -> false
    }

    /** A step's state is told with the routine or trigger it belongs to, and with the tasks. */
    fun steps(event: ServerEvent) = event.name in setOf("task.created", "task.updated", "routine.updated", "trigger.updated")

    fun comments(event: ServerEvent) = event.name == "comment.created"
}

internal fun strings(values: List<String>): JsonArray = JsonArray(values.map(::JsonPrimitive))

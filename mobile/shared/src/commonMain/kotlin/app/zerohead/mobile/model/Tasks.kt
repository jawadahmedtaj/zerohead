package app.zerohead.mobile.model

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class Task(
    val id: String,
    val number: Long,
    val title: String,
    val description: String = "",
    val status: String,
    val kind: String = "work",
    val priority: String = "medium",
    /** What the owner has to do on one in review, from level 91. */
    @SerialName("review_ask") val reviewAsk: String? = null,
    @SerialName("assignee_agent_id") val assigneeAgentId: String? = null,
    @SerialName("assignee_team_id") val assigneeTeamId: String? = null,
    @SerialName("asked_agent_id") val askedAgentId: String? = null,
    @SerialName("project_id") val projectId: String? = null,
    @SerialName("updated_at") val updatedAt: Long = 0,
    @SerialName("created_at") val createdAt: Long = 0,
    @SerialName("created_by") val createdBy: String = "user",
    @SerialName("parent_task_id") val parentTaskId: String? = null,
    @SerialName("checkout_run_id") val checkoutRunId: String? = null,
    @SerialName("blocked_by") val blockedBy: List<String> = emptyList(),
    @SerialName("workspace_mode") val workspaceMode: String? = null,
    @SerialName("model_override") val modelOverride: String? = null,
    @SerialName("effort_override") val effortOverride: String? = null,
    @SerialName("model_override_set_by") val modelOverrideSetBy: String? = null,
    val worktree: TaskWorktree? = null,
) {
    val open: Boolean get() = status != "done" && status != "cancelled"
}

/** Where the work began that a task belongs to: `chat`, `routine` or `trigger`. */
@Serializable
data class TaskBegan(
    val kind: String,
    val id: String,
    /** Empty for the main chat of an agent. */
    val title: String = "",
    @SerialName("agent_id") val agentId: String? = null,
    /** The beginning of what the owner wrote there. */
    val words: String? = null,
)

@Serializable
data class TaskComment(
    val id: String,
    /** `user`, `system` or `agent:<id>`. */
    val author: String,
    val body: String,
    @SerialName("created_at") val createdAt: Long,
)

@Serializable
data class TaskWorktree(
    val branch: String,
    @SerialName("base_branch") val baseBranch: String,
    @SerialName("base_commit") val baseCommit: String,
    val status: String,
    val path: String? = null,
    @SerialName("pr_url") val prUrl: String? = null,
)

@Serializable
data class TaskTrackerLink(
    @SerialName("integration_id") val integrationId: String,
    @SerialName("external_id") val externalId: String,
    val kind: String,
    @SerialName("integration_name") val integrationName: String,
    @SerialName("external_key") val externalKey: String,
    @SerialName("external_url") val externalUrl: String,
    @SerialName("external_status") val externalStatus: String,
    @SerialName("sync_state") val syncState: String,
    @SerialName("last_synced_at") val lastSyncedAt: Long? = null,
    @SerialName("last_error") val lastError: String? = null,
)

data class TaskFile(val attachment: Attachment, val runId: String?, val commentId: String?, val createdAt: Long = 0)

@Serializable
data class TaskCost(
    @SerialName("task_id") val taskId: String,
    @SerialName("cost_e7") val costE7: Long? = null,
    val unpriced: Boolean = false,
)

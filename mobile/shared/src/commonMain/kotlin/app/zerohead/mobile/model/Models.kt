package app.zerohead.mobile.model

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject

/*
 * What the app reads from the computer: only the fields it uses. The Rust types are the source,
 * and `ContractTest` checks every name here against the TypeScript generated from them. States and
 * kinds stay text, so a new one from a newer computer is shown plainly and breaks nothing.
 */

@Serializable
data class Company(val id: String, val name: String)

/** Why an agent starts nothing right now. [scope] is that of a budget. */
@Serializable
data class AgentHold(val type: String, val scope: String? = null)

@Serializable
data class Agent(
    val id: String,
    val name: String,
    val title: String = "",
    val status: String = "active",
    val holds: List<AgentHold> = emptyList(),
)

@Serializable
data class Task(
    val id: String,
    val number: Long,
    val title: String,
    val description: String = "",
    val status: String,
    val kind: String = "work",
    val priority: String = "medium",
    @SerialName("assignee_agent_id") val assigneeAgentId: String? = null,
    @SerialName("updated_at") val updatedAt: Long = 0,
) {
    val open: Boolean get() = status != "done" && status != "cancelled"
}

@Serializable
data class TaskComment(
    val id: String,
    /** `user`, `system` or `agent:<id>`. */
    val author: String,
    val body: String,
    @SerialName("created_at") val createdAt: Long,
)

@Serializable
data class Run(
    val id: String,
    @SerialName("agent_id") val agentId: String,
    @SerialName("task_id") val taskId: String? = null,
    val status: String,
    val error: String? = null,
    @SerialName("result_text") val resultText: String? = null,
    @SerialName("started_at") val startedAt: Long? = null,
    @SerialName("finished_at") val finishedAt: Long? = null,
    @SerialName("created_at") val createdAt: Long,
)

@Serializable
data class InboxItem(
    val id: String,
    val kind: String,
    val title: String,
    val body: String = "",
    val options: List<String> = emptyList(),
    @SerialName("agent_id") val agentId: String? = null,
    @SerialName("task_id") val taskId: String? = null,
    @SerialName("approval_id") val approvalId: String? = null,
    @SerialName("root_id") val rootId: String? = null,
    @SerialName("root_revision") val rootRevision: Long? = null,
    @SerialName("read_at") val readAt: Long? = null,
    @SerialName("done_at") val doneAt: Long? = null,
    @SerialName("created_at") val createdAt: Long,
)

@Serializable
data class Inbox(
    val items: List<InboxItem>,
    @SerialName("unread_count") val unreadCount: Int = 0,
    @SerialName("needs_count") val needsCount: Int = 0,
)

@Serializable
data class ExternalAction(
    @SerialName("connector_id") val connectorId: String,
    @SerialName("connector_name") val connectorName: String,
    val tool: String,
    @SerialName("arguments_summary") val argumentsSummary: String,
)

@Serializable
data class DeleteRequest(val name: String, val title: String = "")

@Serializable
data class AskRequest(
    @SerialName("bot_name") val botName: String,
    val brief: String,
    @SerialName("done_when") val doneWhen: String? = null,
    /** Kept whole: everything that is sent of a file is shown. */
    val files: List<JsonObject> = emptyList(),
    val because: String = "",
    @SerialName("can_always") val canAlways: Boolean = false,
)

@Serializable
data class ApprovalAsker(val name: String)

@Serializable
data class ApprovalHandoff(
    @SerialName("asked_by") val askedBy: List<ApprovalAsker> = emptyList(),
    @SerialName("task_number") val taskNumber: Long,
    @SerialName("task_title") val taskTitle: String,
    val destination: String? = null,
)

@Serializable
data class Approval(
    val id: String,
    val kind: String,
    val title: String,
    val details: String = "",
    @SerialName("agent_id") val agentId: String,
    val status: String,
    val external: ExternalAction? = null,
    /** Kept whole, so a setting this app has no words for is still shown. */
    val hire: JsonObject? = null,
    val delete: DeleteRequest? = null,
    val handoff: ApprovalHandoff? = null,
    val ask: AskRequest? = null,
    @SerialName("created_at") val createdAt: Long,
)

@Serializable
data class ApprovalPayloadPart(val label: String? = null, val text: String)

@Serializable
data class ApprovalPayload(val parts: List<ApprovalPayloadPart>, val more: Boolean = false, val hidden: Boolean = false)

@Serializable
data class BotPreview(val kind: String, val text: String = "")

@Serializable
data class BotThread(
    @SerialName("task_id") val taskId: String,
    val title: String,
    val state: String,
    val unread: Long = 0,
    @SerialName("last_at") val lastAt: Long = 0,
)

@Serializable
data class BotRow(
    @SerialName("agent_id") val agentId: String,
    val name: String,
    val title: String = "",
    val state: String,
    @SerialName("task_id") val taskId: String? = null,
    val preview: BotPreview? = null,
    @SerialName("last_at") val lastAt: Long? = null,
    val unread: Long = 0,
    val threads: List<BotThread> = emptyList(),
)

@Serializable
data class BotList(val ready: Boolean, val bots: List<BotRow>)

@Serializable
data class BotWait(val why: String)

@Serializable
data class BotRun(val id: String, val status: String, val error: String? = null)

@Serializable
data class BotConversation(
    @SerialName("task_id") val taskId: String,
    @SerialName("agent_id") val agentId: String,
    val title: String = "",
    @SerialName("is_main") val isMain: Boolean = true,
    val generation: Long,
    @SerialName("last_seq") val lastSeq: Long = 0,
    @SerialName("last_read_seq") val lastReadSeq: Long = 0,
    val state: String,
    val wait: BotWait? = null,
    val closed: String? = null,
    /** The reply being written now. */
    val reply: BotRun? = null,
    val asks: List<InboxItem> = emptyList(),
    @SerialName("retry_seq") val retrySeq: Long? = null,
)

@Serializable
data class Attachment(val id: String, val title: String)

@Serializable
data class BotEntry(
    val seq: Long,
    val kind: String,
    val at: Long,
    val text: String? = null,
    val more: Boolean = false,
    val waiting: Boolean = false,
    val run: BotRun? = null,
    @SerialName("approval_id") val approvalId: String? = null,
    val attachments: List<Attachment> = emptyList(),
)

@Serializable
data class BotPage(
    val chat: BotConversation,
    val entries: List<BotEntry>,
    @SerialName("has_before") val hasBefore: Boolean = false,
)

/** The kinds that wait for the owner. Everything else in the Inbox is only to read. */
private val NEEDS_ANSWER = setOf(
    "question", "action_needed", "decision", "approval", "run_limit", "team_task", "skill_proposal", "bot_file",
)

val InboxItem.needsYou: Boolean get() = doneAt == null && kind in NEEDS_ANSWER
val InboxItem.toRead: Boolean get() = doneAt == null && kind !in NEEDS_ANSWER && readAt == null

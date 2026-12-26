package app.zerohead.mobile.data

import app.zerohead.mobile.rpc.ServerEvent
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/**
 * Which events mean that something has to be read again. The computer sends one event for what
 * happened, and not one for each thing that follows from it: a new approval is in the Inbox too,
 * and only `approval.requested` says so. The same connections as in `web/src/api/events.ts`.
 */
object Changes {
    private val INBOX = setOf(
        "inbox.updated", "inbox.bulk_read", "root.updated", "bot_files.changed",
        "task.created", "task.updated", "comment.created", "run.updated", "run.finished",
        "approval.requested", "approval.decided", "approval.updated",
        "memory.proposal_created", "memory.proposal_resolved",
        "connector.created", "connector.updated", "connector.deleted", "app_sign_in.changed",
        "routine.updated", "routine.deleted", "trigger.updated", "tracker.updated", "tracker.synced",
        "ui_block.created", "ui_block.updated",
    )

    fun inbox(event: ServerEvent) = event.name in INBOX

    fun companies(event: ServerEvent) = event.name == "company.created" || event.name == "company.updated"

    /** Also what holds them, which the budgets decide. */
    fun agents(event: ServerEvent) =
        event.name.startsWith("agent.") || event.name.startsWith("budget.") || event.name.startsWith("usage.")

    fun tasks(event: ServerEvent) = event.name == "task.created" || event.name == "task.updated"

    fun comments(event: ServerEvent) = event.name == "comment.created"

    fun runs(event: ServerEvent) = event.name == "run.started" || event.name == "run.updated" || event.name == "run.finished"

    fun approvals(event: ServerEvent) = event.name.startsWith("approval.")

    /** The list of bots, with what each one does. */
    fun bots(event: ServerEvent) =
        event.name == "bot_chat.changed" || event.name.startsWith("agent.") || inbox(event)

    /** One conversation. A change without a task is about all of the bot's. */
    fun chat(event: ServerEvent, task: String): Boolean {
        if (event.name != "bot_chat.changed") return false
        val changed = (event.data["task_id"] as? JsonPrimitive)?.contentOrNull
        return changed == null || changed == task
    }
}

package app.zerohead.mobile.data

import app.zerohead.mobile.model.Agent
import app.zerohead.mobile.model.Approval
import app.zerohead.mobile.model.ApprovalPayload
import app.zerohead.mobile.model.BotConversation
import app.zerohead.mobile.model.BotList
import app.zerohead.mobile.model.BotPage
import app.zerohead.mobile.model.Company
import app.zerohead.mobile.model.Inbox
import app.zerohead.mobile.model.InboxItem
import app.zerohead.mobile.model.Run
import app.zerohead.mobile.model.Task
import app.zerohead.mobile.model.TaskComment
import app.zerohead.mobile.rpc.RpcClient
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put
import kotlin.uuid.ExperimentalUuidApi
import kotlin.uuid.Uuid

internal val WireJson = Json {
    ignoreUnknownKeys = true
    coerceInputValues = true
}

/** The computer's methods this app uses, by name and with their types. */
class Computer(val rpc: RpcClient) {
    /** What was read last, so a screen that is opened again shows it at once. */
    internal val kept = mutableMapOf<String, Any>()

    suspend fun companies(): List<Company> = field(ask("companies.list"), "companies")

    fun company(id: String) = CompanyApi(id)

    inner class CompanyApi(val id: String) {
        suspend fun agents(): List<Agent> = field(read("agents.list"), "agents")

        suspend fun inbox(): Inbox = WireJson.decodeFromJsonElement(read("inbox.list"))

        suspend fun markRead(item: String) {
            change("inbox.mark_read") { put("item_id", item) }
        }

        /** Also closes the item. A decision needs one of its options as [choice]. */
        suspend fun answer(item: String, choice: String?, body: String?): InboxItem =
            field(
                change("inbox.answer") {
                    put("item_id", item)
                    choice?.let { put("choice", it) }
                    body?.let { put("body", it) }
                },
                "item",
            )

        /** Allows more runs for something that reached its limit. A second press for the same limit adds nothing. */
        suspend fun continueRuns(root: String, revision: Long) {
            change("roots.continue") {
                put("root_id", root)
                put("expected_revision", revision)
                put("request_id", "continue:$revision")
            }
        }

        suspend fun approval(approval: String): Approval =
            field(read("approvals.get") { put("approval_id", approval) }, "approval")

        /** Every word an approval would send. */
        suspend fun approvalPayload(approval: String): ApprovalPayload = WireJson.decodeFromJsonElement(
            read("approvals.payload") {
                put("approval_id", approval)
                put("whole", true)
            },
        )

        suspend fun decide(approval: String, approve: Boolean) {
            change("approvals.decide") {
                put("approval_id", approval)
                put("decision", if (approve) "approved" else "rejected")
            }
        }

        /** Whether one bot may ask another: `once`, `always` or `no`. */
        suspend fun decideAsk(approval: String, decision: String) {
            change("handoffs.decide") {
                put("approval_id", approval)
                put("decision", decision)
            }
        }

        suspend fun tasks(): List<Task> = field(read("tasks.list"), "tasks")

        suspend fun task(task: String): Task = field(read("tasks.get") { put("task_id", task) }, "task")

        suspend fun comments(task: String): List<TaskComment> =
            field(read("tasks.comments") { put("task_id", task) }, "comments")

        suspend fun createTask(title: String, description: String, agent: String?): Task = field(
            change("tasks.create") {
                put("title", title)
                if (description.isNotEmpty()) put("description", description)
                agent?.let { put("assignee_agent_id", it) }
            },
            "task",
        )

        suspend fun comment(task: String, body: String) {
            change("tasks.comment") {
                put("task_id", task)
                put("body", body)
            }
        }

        suspend fun setTaskStatus(task: String, status: String) {
            change("tasks.update") {
                put("task_id", task)
                put("status", status)
            }
        }

        suspend fun runs(task: String? = null, limit: Int = 50): List<Run> = field(
            read("runs.list") {
                task?.let { put("task_id", it) }
                put("limit", limit)
            },
            "runs",
        )

        suspend fun cancelRun(run: String) {
            change("runs.cancel") { put("run_id", run) }
        }

        suspend fun bots(): BotList = WireJson.decodeFromJsonElement(read("bot_chats.list"))

        /** The bot's main chat, made when there is none. It starts nothing. */
        suspend fun openBot(agent: String): BotConversation =
            field(change("bot_chats.open") { put("agent_id", agent) }, "chat")

        suspend fun entries(task: String, before: Long? = null): BotPage = WireJson.decodeFromJsonElement(
            read("bot_chats.entries") {
                put("task_id", task)
                before?.let { put("before_seq", it) }
            },
        )

        /** All the words of an entry that is longer than a page carries. */
        suspend fun entryText(task: String, seq: Long): String {
            val text = StringBuilder()
            var offset: JsonElement = JsonNull
            do {
                val part = read("bot_chats.content") {
                    put("task_id", task)
                    put("seq", seq)
                    if (offset != JsonNull) put("offset", offset)
                }.jsonObject
                text.append(WireJson.decodeFromJsonElement<String>(part.getValue("text")))
                offset = part["next_offset"] ?: JsonNull
            } while (offset != JsonNull)
            return text.toString()
        }

        /** [key] is made once for each message: the same one again sends nothing. */
        suspend fun send(task: String, generation: Long, key: String, body: String) {
            change("bot_chats.send") {
                put("task_id", task)
                put("generation", generation)
                put("key", key)
                put("body", body)
            }
        }

        suspend fun readChat(task: String, through: Long) {
            change("bot_chats.read") {
                put("task_id", task)
                put("through_seq", through)
            }
        }

        suspend fun stopChat(task: String) {
            change("bot_chats.stop") { put("task_id", task) }
        }

        suspend fun retryChat(task: String, seq: Long) {
            change("bot_chats.retry") {
                put("task_id", task)
                put("seq", seq)
                put("key", newKey())
            }
        }

        private suspend fun read(method: String, params: JsonObjectBuilder.() -> Unit = {}) =
            ask(method, withCompany(params), changes = false)

        private suspend fun change(method: String, params: JsonObjectBuilder.() -> Unit) =
            ask(method, withCompany(params), changes = true)

        private fun withCompany(params: JsonObjectBuilder.() -> Unit) = buildJsonObject {
            put("company_id", id)
            params()
        }
    }

    private suspend fun ask(method: String, params: JsonObject? = null, changes: Boolean = false): JsonElement =
        rpc.call(method, params, changes)

    private inline fun <reified T> field(answer: JsonElement, name: String): T =
        WireJson.decodeFromJsonElement(answer.jsonObject.getValue(name))
}

@OptIn(ExperimentalUuidApi::class)
fun newKey(): String = Uuid.random().toString()

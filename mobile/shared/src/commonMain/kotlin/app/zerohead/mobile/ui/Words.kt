package app.zerohead.mobile.ui

import app.zerohead.mobile.model.Agent
import app.zerohead.mobile.model.InboxItem
import app.zerohead.mobile.model.Run
import kotlinx.datetime.TimeZone
import kotlinx.datetime.TimeZoneContext
import kotlinx.datetime.daysUntil
import kotlinx.datetime.toLocalDateTime
import kotlin.time.Clock
import kotlin.time.Instant

/* What the app says about states, in one place. The words follow the web app's. */

fun inboxKind(kind: String): String = when (kind) {
    "question" -> "Question"
    "action_needed" -> "Action needed"
    "decision" -> "Decision"
    "review" -> "Review"
    "note" -> "Note"
    "approval" -> "Approval"
    "team_task" -> "Pick an agent"
    "in_review" -> "In review"
    "failed_run" -> "Run failed"
    "routine_result" -> "Routine"
    "routine_paused" -> "Routine paused"
    "expired_account" -> "Account expired"
    "skill_proposal" -> "Skill proposal"
    "spend_anomaly" -> "Spend spike"
    "run_limit" -> "Run limit"
    "bot_file" -> "Agent file"
    else -> plain(kind)
}

fun taskStatus(status: String): String = when (status) {
    "todo" -> "To do"
    else -> plain(status)
}

/** A bot's state. Null when there is nothing to say. */
fun botState(state: String): String? = when (state) {
    "needs" -> "Needs you"
    "idle" -> null
    "held" -> "On hold"
    else -> plain(state)
}

fun threadState(state: String): String = when (state) {
    "needs" -> "Needs you"
    "not_sent" -> "Not sent"
    else -> plain(state)
}

/** Why a message has no answer yet. */
fun waitWords(why: String, bot: String): String = when (why) {
    "next_pass" -> "Starting."
    "run_limit" -> "$bot reached its limit of runs for this. Continue it from the Inbox."
    "updating" -> "zerohead is updating. It starts by itself afterwards."
    "paused" -> "$bot is paused. It answers once you resume it on the computer."
    "lane_busy", "folder_in_use" -> "$bot finishes something else first."
    "threads_busy" -> "Three threads are working already. It starts by itself."
    "owner_limit", "automatic_limit" -> "$bot reached its limit for this hour. Your message is kept."
    "spend_fault", "unknown_start" -> "Stopped until you look at it on the computer. Your message is kept."
    "budget_reached" -> "The monthly budget is used up. Your message is kept."
    "budget_reserved" -> "Waiting for room in the budget. It starts by itself."
    "not_connected", "key_missing", "sandbox_required" -> "$bot's tool needs attention on the computer. Your message is kept."
    "usage_full" -> "No usage left for now. Your message is kept and answered later."
    "computer_full" -> "The computer runs as much at once as you allow. It starts by itself."
    else -> "Waiting."
}

private fun plain(word: String): String = word.replace('_', ' ').replaceFirstChar(Char::titlecase)

/** The sentence at the top of Home. */
class HomeWords(val title: String, val note: String)

fun homeWords(needs: Int, running: List<Run>, agents: List<Agent>): HomeWords {
    val working = running.map { it.agentId }.distinct().map { id -> agents.firstOrNull { it.id == id }?.name ?: "An agent" }
    val stopped = when {
        agents.isEmpty() -> null
        agents.all { agent -> agent.holds.any { it.type == "spend_fault" } } ->
            "Spending could not be recorded, so nothing starts until you acknowledge it on the computer."
        agents.all { agent -> agent.holds.any { it.type == "budget_reached" && it.scope == "company" } } ->
            "The company's budget is spent, so nothing starts until you raise it on the computer."
        else -> null
    }
    return when {
        stopped != null -> HomeWords("Everything is stopped.", stopped)
        needs > 0 -> HomeWords(
            if (needs == 1) "One thing needs you." else "${count(needs)} things need you.",
            if (working.isEmpty()) "No agent is working right now." else "${names(working)} ${if (working.size == 1) "keeps" else "keep"} working in the meantime.",
        )
        working.isNotEmpty() -> HomeWords(
            if (working.size == 1) "One agent is at work." else "${count(working.size)} agents are at work.",
            "Nothing in your Inbox waits for you.",
        )
        else -> HomeWords("All quiet.", "Nobody is working and nothing in your Inbox waits for you.")
    }
}

private val NUMBERS = listOf("Zero", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten", "Eleven", "Twelve")

private fun count(n: Int): String = NUMBERS.getOrNull(n) ?: n.toString()

private fun names(names: List<String>): String = when (names.size) {
    1 -> names[0]
    2 -> "${names[0]} and ${names[1]}"
    else -> "${count(names.size)} agents"
}

private val MONTHS = listOf("Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec")

/** "9:41" today, "Yesterday", then "12 Dec", with the year when it is another one. */
fun whenWords(at: Long, now: Instant = Clock.System.now(), zone: TimeZone = TimeZoneContext.System.currentTimeZone()): String {
    val then = Instant.fromEpochMilliseconds(at).toLocalDateTime(zone)
    val today = now.toLocalDateTime(zone).date
    return when (then.date.daysUntil(today)) {
        0 -> "${then.hour}:${then.minute.toString().padStart(2, '0')}"
        1 -> "Yesterday"
        else -> "${then.date.day} ${MONTHS[then.date.month.ordinal]}" + if (then.year == today.year) "" else " ${then.year}"
    }
}

/** One line under an Inbox item: what it is, who asked and when. */
fun inboxNote(item: InboxItem, agents: List<Agent>): String =
    listOfNotNull(inboxKind(item.kind), agents.firstOrNull { it.id == item.agentId }?.name, whenWords(item.createdAt)).joinToString(" · ")

/** Who wrote something: the owner, zerohead itself, or an agent. */
fun authorName(author: String, agents: List<Agent>): String = when {
    author == "user" -> "You"
    author.startsWith("agent:") -> agents.firstOrNull { it.id == author.removePrefix("agent:") }?.name ?: "An agent"
    else -> "zerohead"
}

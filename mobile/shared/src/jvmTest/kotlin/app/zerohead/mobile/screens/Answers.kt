package app.zerohead.mobile.screens

import kotlin.time.Clock

/** Now, so that what ended a moment ago ended today. */
val NOW: Long = Clock.System.now().toEpochMilliseconds()

fun agentJson(id: String, name: String, title: String, more: String = "") =
    """{"id":"$id","name":"$name","title":"$title","status":"active","adapter":"claude_code","adapter_config":{},"created_at":1$more}"""

fun taskJson(id: String, number: Int, title: String, status: String, agent: String?, more: String = "") =
    """{"id":"$id","number":$number,"title":"$title","description":"","status":"$status","kind":"work","priority":"medium","assignee_agent_id":${agent?.let { "\"$it\"" }},"updated_at":$NOW$more}"""

/**
 * A computer with one company at work. A group's tests change what they are about:
 * `ANSWERS + ("tasks.list" to …)`. A method that is not here is answered with an error.
 */
val ANSWERS: Map<String, String> = mapOf(
    "connect.status" to """{"server":{"version":"0.35.0","api_level":80,"min_app_level":1}}""",
    "devices.list" to """{"devices":[]}""",
    "companies.list" to """{"companies":[{"id":"c1","name":"Acme Robotics"}]}""",
    "events.subscribe" to "{}",
    "events.unsubscribe" to "{}",
    "agents.list" to """{"agents":[${agentJson("a1", "Ada", "Writes and answers")},${agentJson("a2", "Bo", "Buys what the workshop needs")},${agentJson("a3", "Kit", "Tests")}]}""",
    "teams.list" to """{"teams":[]}""",
    "projects.list" to """{"projects":[]}""",
    "inbox.list" to """{"unread_count":2,"needs_count":3,"items":[
        {"id":"i1","kind":"approval","title":"Send the order to the supplier","body":"","agent_id":"a2","approval_id":"p1","task_id":"t1","created_at":$NOW},
        {"id":"i2","kind":"question","title":"Which colour should the housing be?","body":"Blue is **two weeks** faster.","agent_id":"a1","task_id":"t2","created_at":$NOW},
        {"id":"i4","kind":"something_new","title":"From a newer computer","created_at":$NOW},
        {"id":"i5","kind":"decision","title":"Ship now or wait for the new label?","options":["Ship now","Wait"],"agent_id":"a1","created_at":$NOW},
        {"id":"i3","kind":"review","title":"The price comparison is ready","agent_id":"a1","created_at":$NOW}]}""",
    "inbox.answer" to """{"item":{"id":"i5","kind":"decision","title":"x","created_at":$NOW,"done_at":$NOW}}""",
    "inbox.mark_read" to """{"items":[]}""",
    "runs.list" to """{"runs":[
        {"id":"r1","agent_id":"a1","task_id":"t2","status":"running","started_at":${NOW - 240_000},"created_at":${NOW - 240_000}}]}""",
    "tasks.list" to """{"tasks":[${taskJson("t1", 1, "Order the parts", "blocked", "a2")},${taskJson("t2", 2, "Compare the prices of three suppliers", "in_progress", "a1")},${taskJson("t3", 3, "Name the product", "done", null)}]}""",
    "tasks.get" to """{"task":{"id":"t2","number":2,"title":"Compare the prices of three suppliers","description":"Look at **shipping** too.\n\n- Nordic Parts\n- Alpine Metal","status":"in_progress","kind":"work","priority":"high","assignee_agent_id":"a1","updated_at":$NOW}}""",
    "tasks.comments" to """{"comments":[{"id":"m1","author":"agent:a1","body":"Nordic is cheapest, `12.40` each.","created_at":$NOW},{"id":"m2","author":"user","body":"And with shipping?","created_at":$NOW}]}""",
    "tasks.create" to """{"task":${taskJson("t9", 9, "Print the labels", "todo", "a1")}}""",
    "approvals.list" to """{"approvals":[{"id":"p1","kind":"risky_step","title":"Send the order to the supplier","details":"30 housings from **Nordic Parts**, 372.00 with shipping.","agent_id":"a2","run_id":"r0","task_id":"t1","status":"pending","created_at":${NOW - 120_000}}]}""",
    "approvals.get" to """{"approval":{"id":"p1","kind":"external_action","title":"Send the order to the supplier","details":"","agent_id":"a2","status":"pending","created_at":$NOW,
        "external":{"connector_id":"k1","connector_name":"Gmail","tool":"send_email","arguments_summary":"to: orders@nordic.example (summary)"},
        "handoff":{"asked_by":[{"name":"Ada"}],"task_number":1,"task_title":"Order the parts","destination":"Gmail"}}}""",
    "approvals.payload" to """{"parts":[{"label":"To","text":"orders@nordic.example"},{"label":"Message","text":"Please send 30 housings to our workshop."}],"more":false,"hidden":false}""",
    "approvals.decide" to """{"approval":{"id":"p1","kind":"risky_step","title":"Send the order to the supplier","agent_id":"a2","status":"approved","created_at":$NOW}}""",
    "bot_chats.list" to """{"ready":true,"bots":[
        {"agent_id":"a1","name":"Ada","title":"Writes","state":"working","task_id":"ch1","look":{"shape":"bear","color":"tangerine"},"doing":{"is":"run","run_id":"r1","step":"searching"},
         "preview":{"kind":"reply","text":"Nordic is cheapest."},"last_at":$NOW,"unread":2,"threads":[{"task_id":"ch2","title":"Supplier prices","state":"done","unread":0,"last_at":$NOW}]},
        {"agent_id":"a2","name":"Bo","title":"Buys what the workshop needs","state":"needs","look":{"shape":"cat","color":"violet"},"unread":0,"threads":[]},
        {"agent_id":"a3","name":"Kit","title":"Tests","state":"idle","look":{"shape":"puff","color":"honey"},"unread":0,"threads":[]}]}""",
    "bot_chats.entries" to """{"has_before":false,"chat":{"task_id":"ch1","agent_id":"a1","title":"Ada","is_main":true,"generation":4,"last_seq":3,"last_read_seq":1,"state":"working","asks":[],"reply":{"id":"r9","status":"running"}},
        "entries":[{"seq":1,"kind":"owner","at":$NOW,"text":"Who is cheapest?"},{"seq":2,"kind":"reply","at":$NOW,"text":"**Nordic Parts**, at 12.40 each.\n\n1. Nordic\n2. Alpine"},{"seq":3,"kind":"owner","at":$NOW,"text":"And with shipping?"}]}""",
    "bot_chats.read" to "{}",
    "bot_chats.send" to "{}",
    "budgets.list" to """{"budgets":[{"id":"b1","scope":"company","limit_e7":2000000000,"warn_percent":80,"hard_stop":true,"reservation_e7":5000000}]}""",
    "costs.summary" to """{"rows":[{"agent_id":"a1","cost_e7":620000000,"estimated_cost_e7":0,"unpriced_input_tokens":0,"unpriced_output_tokens":0},{"agent_id":"a2","cost_e7":118000000,"estimated_cost_e7":0,"unpriced_input_tokens":0,"unpriced_output_tokens":0}]}""",
    "memory.list" to """{"pages":[]}""",
    "attachments.list_company" to """{"items":[],"total_count":0}""",
    "memory.proposals" to """{"proposals":[]}""",
    "connectors.list" to """{"connectors":[]}""",
    "triggers.list" to """{"triggers":[]}""",
    "harness.list" to """{"harnesses":[{"harness":"claude_code","label":"Claude Code","state":"connected"}]}""",
    "harness.waiting" to """{"agents":[]}""",
    "openrouter.status" to """{"key":{"set":false}}""",
    "openrouter.waiting" to """{"agents":[]}""",
    "update.status" to """{"mode":"notify","running":"0.35.0","phase":{"state":"idle"},"runs_going":0}""",
    "routines.list" to """{"routines":[]}""",
    "lenses.list" to "[]",
    "companies.update" to """{"company":{"id":"c1","name":"Acme"}}""",
)

internal fun ended(id: String, agent: String, task: String, cost: Long, text: String) =
    """{"id":"$id","agent_id":"$agent","task_id":"$task","status":"succeeded","cost_e7":$cost,"result_text":"$text","started_at":${NOW - 600_000},"finished_at":${NOW - 5_000},"created_at":${NOW - 600_000}}"""

/** The same company with nothing that needs the owner, two at work and some of it finished. */
val WORKING: Map<String, String> = ANSWERS + mapOf(
    "inbox.list" to """{"items":[],"unread_count":0,"needs_count":0}""",
    "approvals.list" to """{"approvals":[]}""",
    "budgets.list" to """{"budgets":[]}""",
    "runs.list" to """{"runs":[
        {"id":"r1","agent_id":"a1","task_id":"t2","status":"running","started_at":${NOW - 20_000},"created_at":${NOW - 20_000}},
        {"id":"r2","agent_id":"a2","task_id":"t1","status":"running","started_at":${NOW - 30_000},"created_at":${NOW - 30_000}},
        ${ended("r3", "a2", "t3", 2_900_000, "The letters are 18 px now, with more room between the lines. A larger step is there for people who set it on their phone, and it is remembered.")},
        ${ended("r4", "a3", "t1", 4_700_000, "The reader opens on the page you left. Tested on a restart and on an update.")}]}""",
    "bot_chats.list" to ANSWERS.getValue("bot_chats.list").replace("\"state\":\"needs\"", "\"state\":\"working\",\"doing\":{\"is\":\"run\",\"run_id\":\"r2\",\"step\":\"running\"}"),
)

/** The same company with nothing going on at all. */
val QUIET: Map<String, String> = WORKING + mapOf(
    "runs.list" to """{"runs":[]}""",
    "costs.summary" to """{"rows":[]}""",
    "bot_chats.list" to ANSWERS.getValue("bot_chats.list").replace(Regex("\"state\":\"(needs|working)\""), "\"state\":\"idle\"").replace(Regex("\"doing\":\\{[^}]*\\},"), "").replace("\"unread\":2", "\"unread\":0"),
)

private const val T2 = "Compare the prices of three suppliers"
private const val MINUTE = 60_000L

private fun wrote(id: String, by: String, ago: Long, text: String) = """{"id":"$id","author":"$by","body":"$text","created_at":${NOW - ago}}"""

private fun priced(id: String, from: Long, took: Long, cost: Long, text: String) =
    """{"id":"$id","agent_id":"a1","task_id":"t2","status":"succeeded","cost_e7":$cost,"result_text":"$text","started_at":${NOW - from},"finished_at":${NOW - from + took},"created_at":${NOW - from}}"""

private const val TABLE = "Nordic is cheapest, also with shipping.\\n\\n| Supplier | Each | Shipping |\\n|---|---|---|\\n| Nordic Parts | 12.40 | 9.00 |\\n| Alpine Metal | 13.10 | free |\\n\\nAlpine is worth it from **40 pieces** on."

private fun aTask(status: String, comments: String, runs: String) = QUIET + mapOf(
    "tasks.list" to """{"tasks":[${taskJson("t2", 2, T2, status, "a1")},${taskJson("t1", 1, "Order the parts", "todo", "a2")}]}""",
    "tasks.get" to """{"task":${taskJson("t2", 2, T2, status, "a1", ""","created_at":${NOW - 90 * MINUTE}""").replace("\"description\":\"\"", "\"description\":\"Look at **shipping** too. We need 30 housings by the end of the month.\"")}}""",
    "tasks.comments" to """{"comments":[$comments]}""",
    "runs.list" to """{"runs":[$runs]}""",
    "runs.log" to """{"entries":[{"seq":1,"at":${NOW - 3 * MINUTE},"event":{"type":"tool_call","name":"WebFetch","summary":"https://nordic.example/shipping"}}]}""",
    "skills.run_context" to """{"used_skills":[]}""",
    "attachments.list" to """{"attachments":[]}""",
)

private val BEFORE = priced("r1", 80 * MINUTE, 9 * MINUTE, 3_200_000, TABLE)

/** One task that Ada answered once and works on again. */
val AT_WORK: Map<String, String> = aTask("in_progress", wrote("m1", "user", 4 * MINUTE, "And with shipping to Norway?"),
    """{"id":"r2","agent_id":"a1","task_id":"t2","status":"running","started_at":${NOW - 3 * MINUTE},"created_at":${NOW - 3 * MINUTE}},$BEFORE""")

/** The same one, waiting for his answer. */
val WAITS: Map<String, String> = aTask("blocked", "", BEFORE) + mapOf(
    "inbox.list" to """{"unread_count":1,"needs_count":1,"items":[{"id":"i2","kind":"question","title":"Which colour should the housing be?","body":"Blue is **two weeks** faster.","agent_id":"a1","task_id":"t2","created_at":${NOW - 70 * MINUTE}}]}""",
)

val FINISHED: Map<String, String> = aTask("done", "", BEFORE)

/** One he and Ada wrote [count] messages in. */
fun longTask(count: Int): Map<String, String> = aTask("in_review", (1..count).joinToString(",") { wrote("m$it", if (it % 2 == 1) "user" else "agent:a1", (count - it) * MINUTE / 5 + 1_000, "Message $it") },
    "${priced("r9", 12_500, 12_000, 400_000, "Message $count")},$BEFORE")

private fun part(id: String, number: Int, title: String, status: String, agent: String, by: String, ago: Long, parent: String = "t2") =
    taskJson(id, number, title, status, agent, ""","parent_task_id":"$parent","created_by":"$by","created_at":${NOW - ago * MINUTE}""")

/** A part of a larger task that Ada handed on in three parts: one is over, one works, and one of Kit's waits for him. */
val PARTS: Map<String, String> = aTask("in_progress", "", BEFORE).let { answers ->
    val self = taskJson("t2", 2, T2, "in_progress", "a1", ""","parent_task_id":"t20","created_by":"user","created_at":${NOW - 90 * MINUTE}""")
    answers + mapOf(
        "tasks.get" to """{"task":$self,"began_in":{"kind":"chat","id":"main1","title":"","agent_id":"a3","words":"We need a launch page"}}""",
        "tasks.list" to """{"tasks":[$self,${taskJson("t20", 20, "Launch page", "in_progress", "a3")},${part("t21", 21, "Ask Nordic for samples", "done", "a2", "agent:a1", 78)},
            ${part("t22", 22, "Write down what shipping costs", "in_progress", "a2", "agent:a1", 77)},${part("t23", 23, "Test the housing", "in_progress", "a3", "agent:a1", 76)},
            ${part("t24", 24, "Buy one of each", "blocked", "a2", "agent:a3", 40, parent = "t23")}]}""",
        "runs.list" to """{"runs":[{"id":"r5","agent_id":"a1","task_id":"t2","status":"running","started_at":${NOW - 3 * MINUTE},"created_at":${NOW - 3 * MINUTE}},
            {"id":"r6","agent_id":"a2","task_id":"t22","status":"running","started_at":${NOW - 2 * MINUTE},"created_at":${NOW - 2 * MINUTE}},$BEFORE]}""",
        "runs.list task_id=t2" to """{"runs":[{"id":"r5","agent_id":"a1","task_id":"t2","status":"running","started_at":${NOW - 3 * MINUTE},"created_at":${NOW - 3 * MINUTE}},$BEFORE]}""",
        "runs.list task_id=t21" to """{"runs":[{"id":"r7","agent_id":"a2","task_id":"t21","status":"succeeded","result_text":"They send **two** samples on Monday.","started_at":${NOW - 70 * MINUTE},"finished_at":${NOW - 60 * MINUTE},"created_at":${NOW - 70 * MINUTE}}]}""",
        "runs.cancel" to "{}",
        "inbox.list" to """{"unread_count":1,"needs_count":1,"items":[{"id":"i7","kind":"question","title":"May I spend 40 euros on samples?","agent_id":"a2","task_id":"t24","created_at":${NOW - 30 * MINUTE}}]}""",
    )
}

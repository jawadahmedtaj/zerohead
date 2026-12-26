package app.zerohead.mobile

import app.zerohead.mobile.connect.ChannelClosed
import app.zerohead.mobile.connect.MessageChannel
import app.zerohead.mobile.rpc.ApiError
import app.zerohead.mobile.rpc.ConnectionState
import app.zerohead.mobile.rpc.LostError
import app.zerohead.mobile.rpc.Problem
import app.zerohead.mobile.rpc.RpcClient
import app.zerohead.mobile.rpc.ServerEvent
import app.zerohead.mobile.rpc.start
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import kotlinx.coroutines.selects.select
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertIs
import kotlin.test.assertTrue

/** A computer in memory. It answers `connect.status` itself and leaves the rest to the test. */
private class FakeComputer(private val level: Int = 79) : MessageChannel {
    val requests = mutableListOf<JsonObject>()
    private val out = Channel<String>(Channel.UNLIMITED)
    private val ended = CompletableDeferred<ChannelClosed>()

    override suspend fun send(text: String) {
        val request = Json.parseToJsonElement(text).jsonObject
        requests += request
        when (request.method) {
            "connect.status" -> answer(request, """{"server":{"version":"1","api_level":$level,"min_app_level":1}}""")
            "events.subscribe" -> answer(request, "{}")
        }
    }

    override suspend fun receive(onMessage: suspend (String) -> Unit): ChannelClosed {
        while (true) {
            select<ChannelClosed?> {
                ended.onAwait { it }
                out.onReceive { onMessage(it); null }
            }?.let { return it }
        }
    }

    override suspend fun close() {
        ended.complete(ChannelClosed(1000))
    }

    fun drop(code: Int, reason: String = "") = ended.complete(ChannelClosed(code, reason))

    fun say(text: String) = out.trySend(text)

    fun answer(request: JsonObject, result: String) = say("""{"id":${request["id"]},"ok":true,"result":$result}""")

    fun named(method: String) = requests.filter { it.method == method }
}

private val JsonObject.method get() = getValue("method").jsonPrimitive.content

@OptIn(ExperimentalCoroutinesApi::class)
class RpcClientTest {
    private val computers = mutableListOf<FakeComputer>()

    private fun TestScope.client(level: Int = 79): RpcClient {
        val client = RpcClient { FakeComputer(level).also { computers += it } }
        client.start(backgroundScope)
        runCurrent()
        return client
    }

    @Test
    fun answersAndErrorsReachWhoAsked() = runTest {
        val client = client()
        assertIs<ConnectionState.Connected>(client.state.value)
        val good = async { client.call("companies.list", changes = false) }
        val bad = async { assertFailsWith<ApiError> { client.call("tasks.get", changes = false) } }
        runCurrent()
        val computer = computers.single()
        // Out of order, and as one batch, as the computer may send them.
        computer.say(
            """[{"id":${computer.named("tasks.get").single()["id"]},"ok":false,"error":{"code":"not_found","message":"Gone."}},""" +
                """{"id":${computer.named("companies.list").single()["id"]},"ok":true,"result":7}]""",
        )
        assertEquals(JsonPrimitive(7), good.await())
        assertEquals("not_found", bad.await().code)
    }

    @Test
    fun aChangeWhoseAnswerIsLostIsNeverSentAgain() = runTest {
        val client = client()
        val change = async { assertFailsWith<LostError> { client.call("tasks.create", changes = true) } }
        runCurrent()
        computers.single().drop(1006)
        assertTrue(change.await().mayBeSaved)
        advanceTimeBy(60_000)
        assertEquals(2, computers.size)
        assertTrue(computers[1].named("tasks.create").isEmpty())
    }

    @Test
    fun aRequestThatWasNeverSentSaysSo() = runTest {
        val client = client()
        // Every place is taken by requests without an answer, so this one waits its turn.
        repeat(16) { launch { val _ = runCatching { client.call("tasks.list", changes = false) } } }
        val change = async { assertFailsWith<LostError> { client.call("tasks.create", changes = true) } }
        runCurrent()
        assertTrue(computers.single().named("tasks.create").isEmpty())
        computers.single().drop(1006)
        assertFalse(change.await().mayBeSaved)
    }

    @Test
    fun placesComeBackAfterTheConnectionIsReplaced() = runTest {
        val client = client()
        repeat(20) { launch { val _ = runCatching { client.call("tasks.list", changes = false) } } }
        runCurrent()
        computers.single().drop(1006)
        advanceTimeBy(5_000)
        val asked = async { client.call("companies.list", changes = false) }
        runCurrent()
        computers[1].answer(computers[1].named("companies.list").single(), "1")
        assertEquals(JsonPrimitive(1), asked.await())
    }

    @Test
    fun itSubscribesAgainAfterAReconnect() = runTest {
        val client = client()
        client.follow(setOf("c1"))
        computers.single().drop(4005)
        advanceTimeBy(6_000)
        assertEquals("c1", computers[1].named("events.subscribe").single().getValue("params").jsonObject.getValue("company_id").jsonPrimitive.content)
        val seen = mutableListOf<ServerEvent>()
        backgroundScope.launch { client.events.collect { seen += it } }
        runCurrent()
        computers[1].say("""{"event":"task.updated","company_id":"c1","seq":1,"data":{}}""")
        runCurrent()
        assertEquals("task.updated", seen.single().name)
    }

    @Test
    fun aRefusedPhoneStopsUntilTheOwnerTriesAgain() = runTest {
        val client = client()
        computers.single().drop(4401, "device_refused")
        advanceTimeBy(600_000)
        assertEquals(ConnectionState.Blocked(Problem.REFUSED), client.state.value)
        assertEquals(1, computers.size)
        assertFailsWith<LostError> { client.call("companies.list", changes = false) }
        client.retryNow()
        runCurrent()
        assertIs<ConnectionState.Connected>(client.state.value)
    }

    @Test
    fun aRevokedPhoneStops() = runTest {
        val client = client()
        val asked = async { assertFailsWith<ApiError> { client.call("companies.list", changes = false) } }
        runCurrent()
        computers.single().say("""{"id":${computers.single().named("companies.list").single()["id"]},"ok":false,"error":{"code":"unauthenticated","message":"No."}}""")
        asked.await()
        advanceTimeBy(60_000)
        assertEquals(ConnectionState.Blocked(Problem.REFUSED), client.state.value)
    }

    @Test
    fun anOldComputerIsNamed() = runTest {
        assertEquals(ConnectionState.Blocked(Problem.SERVER_OUTDATED), client(level = 40).state.value)
    }

    @Test
    fun aSocketThatDiedInTheBackgroundIsReplaced() = runTest {
        val client = client()
        val check = launch { client.checkAlive() }
        advanceTimeBy(6_000)
        check.join()
        assertEquals(2, computers.size)
        assertIs<ConnectionState.Connected>(client.state.value)
    }
}

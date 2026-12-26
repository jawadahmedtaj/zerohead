package app.zerohead.mobile.rpc

import app.zerohead.mobile.connect.ChannelClosed
import app.zerohead.mobile.connect.MessageChannel
import app.zerohead.mobile.connect.ServiceError
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.put
import kotlin.random.Random
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds
import kotlin.time.TimeMark
import kotlin.time.TimeSource

/** What the computer says about itself in its first answer. A missing number is an old computer: 0. */
data class ServerInfo(val version: String?, val apiLevel: Int, val minAppLevel: Int)

sealed interface ConnectionState {
    data object Connecting : ConnectionState

    data class Connected(val server: ServerInfo) : ConnectionState

    /** It tries again by itself. */
    data class Waiting(val problem: Problem) : ConnectionState

    /** It stays like this until the owner acts. */
    data class Blocked(val problem: Problem) : ConnectionState
}

/** The computer answered with an error. */
class ApiError(val code: String, message: String) : Exception(message)

/** The connection failed around a request. [mayBeSaved]: it was sent, and nobody knows what became of it. */
class LostError(message: String, val mayBeSaved: Boolean) : Exception(message)

/** Something changed on the computer: `{"event": …, "company_id": …, "data": …}`. */
data class ServerEvent(val name: String, val companyId: String?, val data: JsonObject)

/**
 * Requests and events over one channel at a time, opened again when it ends. A request that
 * changes something is never sent twice: once it is out and its answer is lost, the caller is
 * told so and decides.
 */
class RpcClient(
    private val random: Random = Random.Default,
    private val open: suspend () -> MessageChannel,
) {
    private val _state = MutableStateFlow<ConnectionState>(ConnectionState.Connecting)
    val state: StateFlow<ConnectionState> = _state.asStateFlow()

    // An event only says what to ask for again. The readers do nothing but note it, so 512 is plenty.
    private val _events = MutableSharedFlow<ServerEvent>(extraBufferCapacity = 512, onBufferOverflow = BufferOverflow.DROP_OLDEST)
    val events: SharedFlow<ServerEvent> = _events.asSharedFlow()

    private val live = MutableStateFlow<Live?>(null)
    private val wake = Channel<Unit>(Channel.CONFLATED)
    private var companies = emptySet<String>()
    private var nextId = 0L

    /** One open channel and what waits on it. */
    private class Live(val channel: MessageChannel) {
        val waiting = mutableMapOf<String, CompletableDeferred<JsonElement>>()
        val ended = CompletableDeferred<ChannelClosed>()

        /**
         * Requests the computer may still be working on. It closes a session with more than 32, so
         * a place is free again when the answer comes, not when the caller stopped waiting for it.
         */
        val places = Semaphore(16)

        /** The first reason counts. Everybody who waits is told, and those in the queue go on and see it. */
        fun end(why: ChannelClosed) {
            if (!ended.complete(why)) return
            val gone = waiting.values.toList()
            waiting.clear()
            gone.forEach {
                it.completeExceptionally(ConnectionGone())
                places.release()
            }
        }
    }

    /**
     * Keeps a connection until it is cancelled. Everything of this client runs on the caller's
     * dispatcher, which has to be a single thread: the maps above have no lock.
     */
    suspend fun run(): Nothing {
        var attempt = 0
        var refusedPasses = 0
        while (true) {
            var opened: TimeMark? = null
            val problem = try {
                val closed = serve(open()) { opened = TimeSource.Monotonic.markNow() }
                Problem.of(closed)
            } catch (error: CancellationException) {
                throw error
            } catch (error: ChannelClosed) {
                Problem.of(error)
            } catch (error: Stop) {
                error.problem
            } catch (_: ServiceError) {
                Problem.SERVICE_ERROR
            } catch (_: Exception) {
                Problem.NETWORK
            }
            // A connection that held for a while starts the waits from the beginning.
            opened?.let { if (it.elapsedNow() >= 5.seconds) attempt = 0 }
            if (opened != null) refusedPasses = 0

            val shown = when {
                problem != Problem.PASS_REJECTED -> problem
                ++refusedPasses > 2 -> Problem.PASS_NOT_ACCEPTED
                else -> problem
            }
            if (shown.retry == Retry.NEVER) {
                _state.value = ConnectionState.Blocked(shown)
                wake.tryReceive()
                wake.receive()
                attempt = 0
                refusedPasses = 0
            } else {
                _state.value = ConnectionState.Waiting(shown)
                val woken = withTimeoutOrNull(backoff(shown.retry, attempt++)) { wake.receive() }
                if (woken != null) attempt = 0
            }
            _state.value = ConnectionState.Connecting
        }
    }

    /** Try now instead of after the wait. Also ends a stop. */
    fun retryNow() {
        if (_state.value !is ConnectionState.Connected) wake.trySend(Unit)
    }

    /**
     * After the phone slept: a dead socket often looks open, so the computer is asked something
     * small, and the channel is dropped when no answer comes.
     */
    suspend fun checkAlive() {
        val now = live.value
        if (now == null) {
            if (_state.value is ConnectionState.Waiting) retryNow()
            return
        }
        val answered = withTimeoutOrNull(4.seconds) { runCatching { exchange(now, "devices.list", null, changes = false) }.isSuccess }
        if (answered != true) now.end(ChannelClosed(ChannelClosed.DROPPED, "unresponsive"))
    }

    /** Which companies' events are sent, now and after every reconnect. */
    suspend fun follow(ids: Set<String>) {
        val before = companies
        companies = ids
        val now = live.value ?: return
        for (id in ids - before) subscribe(now, id)
        for (id in before - ids) { val _ = runCatching { exchange(now, "events.unsubscribe", company(id), changes = false) } }
    }

    /**
     * One request. It waits for a connection first, and then for its answer, up to [timeout] each.
     * [changes] says whether the computer does something for it, which decides what a lost answer means.
     */
    suspend fun call(method: String, params: JsonObject? = null, changes: Boolean, timeout: Duration = 20.seconds): JsonElement {
        (_state.value as? ConnectionState.Blocked)?.let { throw LostError(it.problem.title, mayBeSaved = false) }
        val now = withTimeoutOrNull(timeout) { live.first { it != null } }
            ?: throw LostError("The computer could not be reached. Nothing was sent.", mayBeSaved = false)
        var sent = false
        return withTimeoutOrNull(timeout) { exchange(now, method, params, changes) { sent = true } }
            ?: throw lost(changes && sent, "The computer did not answer in time.")
    }

    private suspend fun serve(channel: MessageChannel, onConnected: () -> Unit): ChannelClosed = coroutineScope {
        val now = Live(channel)
        val reader = launch {
            val closed = channel.receive { onMessage(now, it) }
            now.end(closed)
        }
        try {
            // The computer says nothing when it accepts a session, so its first answer is the proof.
            val server = try {
                withTimeoutOrNull(20.seconds) { serverInfo(exchange(now, "connect.status", null, changes = false)) }
                    ?: return@coroutineScope ChannelClosed(ChannelClosed.DROPPED, "timeout")
            } catch (_: LostError) {
                return@coroutineScope now.ended.await()
            } catch (error: ApiError) {
                if (error.code == "unauthenticated") return@coroutineScope now.ended.await()
                return@coroutineScope ChannelClosed(ChannelClosed.DROPPED, error.code)
            }
            if (server.apiLevel < MIN_SERVER_API_LEVEL) throw Stop(Problem.SERVER_OUTDATED)
            if (APP_LEVEL < server.minAppLevel) throw Stop(Problem.APP_OUTDATED)

            companies.map { id -> async { subscribe(now, id) } }.awaitAll()
            live.value = now
            _state.value = ConnectionState.Connected(server)
            onConnected()
            now.ended.await()
        } finally {
            live.value = null
            withContext(NonCancellable) {
                now.end(ChannelClosed(ChannelClosed.NORMAL))
                withTimeoutOrNull(2.seconds) { channel.close() }
                reader.cancelAndJoin()
            }
        }
    }

    private suspend fun subscribe(now: Live, id: String) {
        // The company can be gone since, which its list says too.
        try {
            exchange(now, "events.subscribe", company(id), changes = false)
        } catch (_: ApiError) {
        } catch (_: LostError) {
        }
    }

    private suspend fun exchange(now: Live, method: String, params: JsonObject?, changes: Boolean, onSent: () -> Unit = {}): JsonElement {
        now.places.acquire()
        if (now.ended.isCompleted) {
            now.places.release()
            throw LostError("Connection lost. Nothing was sent.", mayBeSaved = false)
        }
        val id = (++nextId).toString()
        val answer = CompletableDeferred<JsonElement>()
        now.waiting[id] = answer
        val request = buildJsonObject {
            put("id", id)
            put("method", method)
            if (params != null) put("params", params)
        }
        onSent()
        try {
            // Not cancellable: half a message, or a sealed frame that never goes out, ends the session.
            withContext(NonCancellable) { now.channel.send(request.toString()) }
        } catch (error: IllegalArgumentException) {
            if (now.waiting.remove(id) != null) now.places.release()
            throw LostError(error.message ?: "The request is too large.", mayBeSaved = false)
        } catch (_: Exception) {
            now.end(ChannelClosed(ChannelClosed.DROPPED, "send_failed"))
            throw lost(changes, "Connection lost.")
        }
        try {
            return answer.await()
        } catch (_: ConnectionGone) {
            throw lost(changes, "Connection lost.")
        }
    }

    private fun lost(changes: Boolean, what: String) =
        LostError(if (changes) "$what Your change may have been saved. Look before you try again." else what, mayBeSaved = changes)

    private fun onMessage(now: Live, text: String) {
        // One envelope, or several that waited for this session at the same time, in order.
        when (val message = runCatching { Json.parseToJsonElement(text) }.getOrNull()) {
            is JsonArray -> message.forEach { onEnvelope(now, it) }
            is JsonObject -> onEnvelope(now, message)
            else -> Unit
        }
    }

    private fun onEnvelope(now: Live, envelope: JsonElement) {
        if (envelope !is JsonObject) return
        val event = envelope.string("event")
        if (event != null) {
            _events.tryEmit(ServerEvent(event, envelope.string("company_id"), envelope["data"] as? JsonObject ?: JsonObject(emptyMap())))
            return
        }
        val waiting = now.waiting.remove(envelope.string("id") ?: return) ?: return
        now.places.release()
        if ((envelope["ok"] as? JsonPrimitive)?.booleanOrNull == true) {
            waiting.complete(envelope["result"] ?: JsonNull)
        } else {
            val error = envelope["error"] as? JsonObject
            val code = error?.string("code") ?: "internal"
            waiting.completeExceptionally(ApiError(code, error?.string("message") ?: "The computer answered with an error."))
            // The computer no longer takes this phone. The same as being refused at the door.
            if (code == "unauthenticated") now.end(ChannelClosed(4401, "device_refused"))
        }
    }

    private fun backoff(retry: Retry, attempt: Int): Duration {
        val base = (retry.first * (1 shl attempt.coerceAtMost(10))).coerceAtMost(retry.last)
        return base * (1 - 0.25 * random.nextDouble())
    }

    private class ConnectionGone : Exception()

    private class Stop(val problem: Problem) : Exception()

    companion object {
        /** The app's own level, which a computer can ask for. The same number as the web app's. */
        const val APP_LEVEL = 1

        /**
         * The oldest computer this app works with: the first with bots that ask each other, whose
         * requests this app can answer. Older ones say so and are not shown half of a screen.
         */
        const val MIN_SERVER_API_LEVEL = 78
    }
}

private fun JsonObject.string(name: String): String? = (this[name] as? JsonPrimitive)?.contentOrNull

private fun company(id: String) = buildJsonObject { put("company_id", id) }

private fun serverInfo(answer: JsonElement): ServerInfo {
    val server = (answer as? JsonObject)?.get("server") as? JsonObject
    fun level(name: String) = (server?.get(name) as? JsonPrimitive)?.intOrNull ?: 0
    return ServerInfo(server?.string("version"), level("api_level"), level("min_app_level"))
}

/** Starts [RpcClient.run] in [scope]. */
fun RpcClient.start(scope: CoroutineScope): Job = scope.launch { run() }

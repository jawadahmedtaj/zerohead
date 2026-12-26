package app.zerohead.mobile

import app.zerohead.mobile.connect.ConnectService
import app.zerohead.mobile.connect.ServiceError
import app.zerohead.mobile.connect.SignIn
import app.zerohead.mobile.crypto.AgreementKey
import app.zerohead.mobile.crypto.Crypto
import app.zerohead.mobile.data.Computer
import app.zerohead.mobile.data.newKey
import app.zerohead.mobile.model.needsYou
import app.zerohead.mobile.platform.DeviceKeyStore
import app.zerohead.mobile.platform.Platform
import app.zerohead.mobile.platform.SecretStore
import app.zerohead.mobile.rpc.ConnectionState
import app.zerohead.mobile.rpc.Problem
import app.zerohead.mobile.rpc.RpcClient
import app.zerohead.mobile.rpc.start
import io.ktor.client.HttpClient
import io.ktor.client.HttpClientConfig
import io.ktor.client.engine.okhttp.OkHttp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assume.assumeTrue
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertIs
import kotlin.test.assertTrue
import kotlin.time.Duration.Companion.seconds

/** A phone that keeps everything in memory. */
internal class MemoryPlatform(override val serviceUrl: String) : Platform {
    override val deviceName = "Test phone"
    override val appVersion = "0"
    override val deviceKeys = object : DeviceKeyStore {
        private var key: AgreementKey? = null
        override suspend fun loadOrCreate() = key ?: Crypto.ephemeralKey().also { key = it }
        override suspend fun delete() {
            key = null
        }
    }
    override val secrets = object : SecretStore {
        private val values = mutableMapOf<String, String>()
        override suspend fun get(name: String) = values[name]
        override suspend fun set(name: String, value: String?) {
            if (value == null) values.remove(name) else values[name] = value
        }
        override suspend fun clear() = values.clear()
    }

    override fun httpClient(configure: HttpClientConfig<*>.() -> Unit) = HttpClient(OkHttp) { configure() }
}

/**
 * The app's own code against a real service and a real computer. Skipped unless
 * `pnpm --dir connect interop:mobile` started them.
 */
class LiveTest {
    private val url: String? = System.getenv("ZEROHEAD_LIVE_URL")

    private fun live(name: String) = checkNotNull(System.getenv("ZEROHEAD_LIVE_$name"))

    private suspend fun <T : Any> eventually(what: String, look: suspend () -> T?): T = try {
        withTimeout(60.seconds) {
            var found = look()
            while (found == null) {
                delay(200)
                found = look()
            }
            found
        }
    } catch (error: Exception) {
        throw AssertionError("Waiting for $what: $error", error)
    }

    private suspend fun CoroutineScope.connect(service: ConnectService, signIn: SignIn): Pair<RpcClient, () -> Unit> {
        val rpc = RpcClient { service.openChannel(signIn, signIn.computer!!.id) }
        val job = rpc.start(this)
        return rpc to { job.cancel() }
    }

    @Test
    fun aPairedPhoneDoesWhatTheScreensDo() = runBlocking {
        assumeTrue("no computer to test against", url != null)
        val phone = MemoryPlatform(url!!)
        val service = ConnectService(phone)

        assertEquals("invalid_pairing_code", assertFailsWith<ServiceError> { service.pair("AAAAA-AAAAA") }.code)
        val signIn = service.pair(live("CODE"))
        assertTrue(signIn.paired)
        assertEquals("Studio Mac", signIn.computer?.name)

        val (rpc, disconnect) = connect(service, signIn)
        withTimeout(30.seconds) { rpc.state.first { it is ConnectionState.Connected } }
        val computer = Computer(rpc)
        val api = computer.company(computer.companies().single().id)
        rpc.follow(setOf(api.id))
        val agents = api.agents().associateBy { it.name }

        // A task whose agent asks first: the request reaches the Inbox, is read and approved.
        val task = api.createTask("Order the parts", "Three of each.", agents.getValue("Bo").id)
        val item = eventually("the request in the Inbox") { api.inbox().items.firstOrNull { it.kind == "approval" && it.needsYou } }
        val approval = api.approval(item.approvalId!!)
        assertEquals("pending", approval.status)
        api.decide(approval.id, approve = true)
        assertEquals("approved", api.approval(approval.id).status)
        assertTrue(api.tasks().any { it.id == task.id })
        api.comment(task.id, "Take the blue ones.")
        assertTrue(api.comments(task.id).any { it.author == "user" && it.body == "Take the blue ones." })
        assertTrue(api.runs(task.id).isNotEmpty())
        api.setTaskStatus(task.id, "done")
        assertEquals("done", api.task(task.id).status)

        // A chat: a message sent twice with one key is there once, and gets an answer.
        assertTrue(api.bots().ready)
        val chat = api.openBot(agents.getValue("Ada").id)
        val key = newKey()
        repeat(2) { api.send(chat.taskId, chat.generation, key, "Good morning, é ✓") }
        val page = eventually("the answer in the chat") { api.entries(chat.taskId).takeIf { page -> page.entries.any { it.kind == "reply" } } }
        assertEquals(1, page.entries.count { it.kind == "owner" })
        assertEquals("Good morning, é ✓", page.entries.first { it.kind == "owner" }.text)
        api.readChat(chat.taskId, page.chat.lastSeq)

        // The socket is replaced and everything goes on.
        disconnect()
        val (again, stop) = connect(service, signIn)
        withTimeout(30.seconds) { again.state.first { it is ConnectionState.Connected } }
        stop()

        // A computer that shows another key than the one this phone remembers is not talked to.
        val pin = ConnectService.PIN_PREFIX + signIn.computer!!.id
        val known = phone.secrets.get(pin)!!
        phone.secrets.set(pin, known.reversed())
        val (tampered, stopTampered) = connect(service, signIn)
        val blocked = withTimeout(30.seconds) { tampered.state.first { it is ConnectionState.Blocked } }
        assertEquals(Problem.KEY_CHANGED, assertIs<ConnectionState.Blocked>(blocked).problem)
        stopTampered()
        phone.secrets.set(pin, known)

        // Removed at the service, it cannot come back.
        service.removeDevice(signIn)
        val (removed, stopRemoved) = connect(service, signIn)
        withTimeout(30.seconds) { removed.state.first { it is ConnectionState.Blocked } }
        stopRemoved()
    }

    @Test
    fun anAccountFindsItsComputer() = runBlocking {
        assumeTrue("no computer to test against", url != null)
        val service = ConnectService(MemoryPlatform(url!!))
        assertFailsWith<ServiceError> { service.signIn(live("EMAIL"), "not the password") }
        val signIn = service.signIn(live("EMAIL"), live("PASSWORD"))
        val computer = service.computers(signIn.token).single()
        assertTrue(computer.online)
        val device = service.registerDevice(signIn.token)
        assertEquals(device.id, service.registerDevice(signIn.token).id)
        val ready = signIn.copy(device = device, computer = computer)
        val (rpc, disconnect) = connect(service, ready)
        withTimeout(30.seconds) { rpc.state.first { it is ConnectionState.Connected } }
        assertEquals("Acme Robotics", Computer(rpc).companies().single().name)
        disconnect()
        service.removeDevice(ready)
        service.signOut(signIn.token)
        assertEquals(401, assertFailsWith<ServiceError> { service.computers(signIn.token) }.status)
    }
}

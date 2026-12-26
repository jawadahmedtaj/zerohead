package app.zerohead.mobile.connect

import app.zerohead.mobile.crypto.AgreementKey
import app.zerohead.mobile.crypto.PUBLIC_KEY_BYTES
import app.zerohead.mobile.crypto.fromBase64Url
import app.zerohead.mobile.crypto.toBase64Url
import app.zerohead.mobile.platform.Platform
import io.ktor.client.plugins.HttpTimeout
import io.ktor.client.plugins.timeout
import io.ktor.client.plugins.websocket.WebSockets
import io.ktor.client.plugins.websocket.webSocketSession
import io.ktor.client.request.header
import io.ktor.client.request.request
import io.ktor.client.request.setBody
import io.ktor.client.statement.HttpResponse
import io.ktor.client.statement.bodyAsText
import io.ktor.http.ContentType
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.contentType
import io.ktor.http.encodeURLParameter
import io.ktor.http.encodeURLPathPart
import io.ktor.http.isSuccess
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put

@Serializable
data class ConnectComputer(
    val id: String,
    val name: String,
    @SerialName("last_seen_at") val lastSeenAt: Long? = null,
    val online: Boolean = false,
)

@Serializable
data class ConnectDevice(
    val id: String,
    val name: String,
    @SerialName("public_key") val publicKey: String,
)

/** How this phone proves itself to the service: an account's session, or a paired device's own. */
@Serializable
data class SignIn(
    val token: String,
    /** Set for an account. A phone that was paired with a code has none. */
    val email: String? = null,
    /** This phone at the service, once it is registered. */
    val device: ConnectDevice? = null,
    /** The one computer of a paired phone, or the computer an account opened last. */
    val computer: ConnectComputer? = null,
) {
    val paired: Boolean get() = email == null
}

@Serializable
private data class AccessPass(
    val token: String,
    @SerialName("computer_id") val computerId: String,
    @SerialName("computer_public_key") val computerPublicKey: String,
)

/**
 * The Connect service, as a client that is not a browser: it sends its token as a bearer and no
 * `Origin`, so the service gives it the token to keep (PROTOCOL.md §3.1 and §10.2).
 */
class ConnectService(private val platform: Platform) {
    private val base = platform.serviceUrl.trimEnd('/')
    private val json = Json { ignoreUnknownKeys = true }
    private val http = platform.httpClient {
        followRedirects = false
        expectSuccess = false
        install(HttpTimeout) { connectTimeoutMillis = 15_000 }
        install(WebSockets)
    }

    suspend fun signIn(email: String, password: String): SignIn {
        val response = send(HttpMethod.Post, "/api/auth/sign-in/email", null, buildJsonObject {
            put("email", email.trim())
            put("password", password)
        })
        val answer = parse(response).jsonObject
        val token = response.headers["set-auth-token"] ?: (answer["token"] as? JsonPrimitive)?.contentOrNull
        val user = answer["user"] as? JsonObject
        if (token.isNullOrEmpty()) throw ServiceError(response.status.value, "invalid_response", "The service gave no session.")
        return SignIn(token, email = (user?.get("email") as? JsonPrimitive)?.contentOrNull ?: email.trim())
    }

    suspend fun signOut(token: String) {
        parse(send(HttpMethod.Post, "/api/auth/sign-out", token, JsonObject(emptyMap())))
    }

    /** Uses a pairing code. The phone becomes a device of that one computer, with no account. */
    suspend fun pair(code: String): SignIn {
        val answer = parse(send(HttpMethod.Post, "/v1/pairing/redeem", null, buildJsonObject {
            put("code", code.trim())
            put("name", platform.deviceName)
            put("public_key", platform.deviceKeys.loadOrCreate().publicKey.toBase64Url())
        })).jsonObject
        val credential = (answer["credential"] as? JsonPrimitive)?.contentOrNull
            ?: throw ServiceError(200, "invalid_response", "The service gave no credential.")
        return SignIn(
            token = credential,
            device = json.decodeFromJsonElement(answer.getValue("device")),
            computer = json.decodeFromJsonElement(answer.getValue("computer")),
        )
    }

    suspend fun computers(token: String): List<ConnectComputer> =
        json.decodeFromJsonElement(parse(send(HttpMethod.Get, "/v1/computers", token)).jsonObject.getValue("computers"))

    /** This phone at the account: the one registered with its key, or a new one. */
    suspend fun registerDevice(token: String): ConnectDevice {
        val key = platform.deviceKeys.loadOrCreate().publicKey.toBase64Url()
        val known: List<ConnectDevice> =
            json.decodeFromJsonElement(parse(send(HttpMethod.Get, "/v1/devices", token)).jsonObject.getValue("devices"))
        known.firstOrNull { it.publicKey == key }?.let { return it }
        val made = parse(send(HttpMethod.Post, "/v1/devices", token, buildJsonObject {
            put("name", platform.deviceName)
            put("public_key", key)
        }))
        return json.decodeFromJsonElement(made.jsonObject.getValue("device"))
    }

    /** Removes this phone at the service. One that is gone already, or signed out, is as good as removed. */
    suspend fun removeDevice(signIn: SignIn) {
        val device = signIn.device ?: return
        val path = if (signIn.paired) "/v1/devices/me" else "/v1/devices/${device.id.encodeURLPathPart()}"
        try {
            parse(send(HttpMethod.Delete, path, signIn.token))
        } catch (error: ServiceError) {
            if (error.status != 404 && error.status != 401) throw error
        }
    }

    /**
     * Opens the encrypted channel to a computer (PROTOCOL.md §9.3). Every call gets a new pass,
     * because the computer takes each one once. Fails with [ChannelClosed].
     */
    internal suspend fun openChannel(signIn: SignIn, computerId: String): RelayChannel {
        val device = signIn.device ?: throw ChannelClosed(ChannelClosed.DEVICE_NOT_FOUND)
        val key: AgreementKey
        val pass: AccessPass
        try {
            key = platform.deviceKeys.loadOrCreate()
            pass = json.decodeFromJsonElement(
                parse(
                    send(
                        HttpMethod.Post,
                        "/v1/computers/${computerId.encodeURLPathPart()}/access-pass",
                        signIn.token,
                        buildJsonObject { put("device_id", device.id) },
                    ),
                ),
            )
        } catch (error: ServiceError) {
            throw closeOf(error)
        }

        // A wrong key is refused before anything is sent anywhere (§9.2).
        val computerKey = runCatching { pass.computerPublicKey.fromBase64Url() }.getOrNull()
            ?.takeIf { it.size == PUBLIC_KEY_BYTES && it[0] == 0x04.toByte() }
            ?: throw ChannelClosed(ChannelClosed.DECRYPTION_FAILED, "invalid_computer_key")
        val pinName = "$PIN_PREFIX$computerId"
        val pin = platform.secrets.get(pinName)
        val presented = computerKey.toBase64Url()
        if (pin != null && pin != presented) {
            throw ChannelClosed(ChannelClosed.DECRYPTION_FAILED, "computer_key_mismatch")
        }

        val started = try {
            Session.start(key, computerKey, computerId, pass.token)
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
            throw ChannelClosed(ChannelClosed.DECRYPTION_FAILED, "invalid_computer_key")
        }
        try {
            val socket = http.webSocketSession(
                "${base.replaceFirst("http", "ws")}/v1/relay/device/${computerId.encodeURLPathPart()}" +
                    "?device_id=${device.id.encodeURLParameter()}",
            ) {
                header(HttpHeaders.Authorization, "Bearer ${signIn.token}")
            }
            val channel = RelayChannel(socket, started.session)
            channel.sendHandshake(started.handshake)
            if (pin == null) platform.secrets.set(pinName, presented)
            return channel
        } catch (error: Throwable) {
            started.session.wipe()
            throw error
        }
    }

    private suspend fun send(method: HttpMethod, path: String, token: String?, body: JsonElement? = null): HttpResponse =
        http.request("$base$path") {
            this.method = method
            timeout { requestTimeoutMillis = 30_000 }
            if (token != null) header(HttpHeaders.Authorization, "Bearer $token")
            if (body != null) {
                contentType(ContentType.Application.Json)
                setBody(body.toString())
            }
        }

    /** The service's own routes answer `{error: {code, message}}`, the account ones `{code, message}`. */
    private suspend fun parse(response: HttpResponse): JsonElement {
        val body = runCatching { json.parseToJsonElement(response.bodyAsText()) }.getOrDefault(JsonNull)
        if (response.status.isSuccess()) return body
        val fields = (body as? JsonObject)?.let { it["error"] as? JsonObject ?: it }
        throw ServiceError(
            status = response.status.value,
            code = (fields?.get("code") as? JsonPrimitive)?.contentOrNull ?: "request_failed",
            message = (fields?.get("message") as? JsonPrimitive)?.contentOrNull ?: "The service answered ${response.status.value}.",
        )
    }

    private fun closeOf(error: ServiceError) = when {
        error.status == 401 -> ChannelClosed(ChannelClosed.SIGNED_OUT, error.code)
        error.code == "device_not_found" || error.code == "device_not_registered" ->
            ChannelClosed(ChannelClosed.DEVICE_NOT_FOUND, error.code)
        error.code == "computer_not_found" -> ChannelClosed(ChannelClosed.COMPUTER_NOT_FOUND, error.code)
        else -> ChannelClosed(ChannelClosed.SERVICE_ERROR, error.code)
    }

    companion object {
        /** The computer's key, remembered from the first connection. */
        const val PIN_PREFIX = "pin:"
    }
}

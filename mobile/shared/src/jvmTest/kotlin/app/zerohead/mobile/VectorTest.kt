package app.zerohead.mobile

import app.zerohead.mobile.connect.ChannelClosed
import app.zerohead.mobile.connect.Session
import app.zerohead.mobile.crypto.AgreementKey
import app.zerohead.mobile.crypto.Crypto
import app.zerohead.mobile.crypto.fromBase64Url
import app.zerohead.mobile.crypto.toBase64Url
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.io.File
import java.math.BigInteger
import java.security.AlgorithmParameters
import java.security.KeyFactory
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPrivateKeySpec
import java.security.spec.ECPublicKeySpec
import javax.crypto.KeyAgreement
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith

internal val repo = File(System.getProperty("zerohead.repo"))

private val p256: ECParameterSpec = AlgorithmParameters.getInstance("EC").run {
    init(ECGenParameterSpec("secp256r1"))
    getParameterSpec(ECParameterSpec::class.java)
}

/** A key with known bytes. The app itself has no way to make one. */
private class KnownKey(private val private: ByteArray, override val publicKey: ByteArray) : AgreementKey {
    override suspend fun agree(peer: ByteArray): ByteArray {
        val keys = KeyFactory.getInstance("EC")
        val point = ECPoint(BigInteger(1, peer.copyOfRange(1, 33)), BigInteger(1, peer.copyOfRange(33, 65)))
        return KeyAgreement.getInstance("ECDH").run {
            init(keys.generatePrivate(ECPrivateKeySpec(BigInteger(1, private), p256)))
            doPhase(keys.generatePublic(ECPublicKeySpec(point, p256)), true)
            generateSecret()
        }
    }
}

/**
 * The same vectors the service, the computer and the web app are held to
 * (`connect/protocol/vectors`, PROTOCOL.md §7.8).
 */
@OptIn(ExperimentalStdlibApi::class)
class VectorTest {
    private val vector = Json.parseToJsonElement(repo.resolve("connect/protocol/vectors/device-session.json").readText()).jsonObject
    private fun JsonObject.text(name: String) = getValue(name).jsonPrimitive.content
    private fun JsonObject.hex(name: String) = text(name).hexToByteArray()

    private suspend fun start(): Session.Started {
        // The vector gives the seed of the one-time key. DeriveKeyPair (RFC 9180 §7.1.3) is only
        // for tests, so it is written out here and not in the app.
        val kem = "KEM".encodeToByteArray() + byteArrayOf(0, 0x10)
        val prk = Crypto.hmacSha256(ByteArray(32), "HPKE-v1".encodeToByteArray() + kem + "dkp_prk".encodeToByteArray() + vector.hex("ephemeral_ikm_hex"))
        val seed = Crypto.hmacSha256(
            prk,
            byteArrayOf(0, 32) + "HPKE-v1".encodeToByteArray() + kem + "candidate".encodeToByteArray() + byteArrayOf(0, 1),
        )
        val handshake = vector.hex("handshake_wire_frame_hex")
        return Session.start(
            device = KnownKey(vector.hex("device_private_key_hex"), vector.hex("device_public_key_hex")),
            computerKey = vector.hex("computer_public_key_hex"),
            computerId = vector.text("computer_id"),
            accessPass = vector.text("access_pass"),
            ephemeral = KnownKey(seed, handshake.copyOfRange(1, 66)),
        )
    }

    @Test
    fun theHandshakeAndEveryFrameAreTheSameByteForByte() = runTest {
        val started = start()
        assertEquals(vector.text("handshake_wire_frame_hex"), started.handshake.toHexString())
        for (message in vector.getValue("device_to_computer_messages").jsonArray.map { it.jsonObject }) {
            assertEquals(message.text("wire_frame_hex"), started.session.seal(message.text("plaintext_utf8").encodeToByteArray()).toHexString())
        }
        for (message in vector.getValue("computer_to_device_messages").jsonArray.map { it.jsonObject }) {
            assertEquals(message.text("plaintext_utf8"), started.session.open(message.hex("wire_frame_hex")).decodeToString())
        }
    }

    @Test
    fun aFrameThatIsAlteredRepeatedOrSkippedEndsTheSession() = runTest {
        val frames = vector.getValue("computer_to_device_messages").jsonArray.map { it.jsonObject.hex("wire_frame_hex") }
        val altered = frames[0].copyOf().also { it[it.lastIndex] = (it.last().toInt() xor 1).toByte() }
        for (bad in listOf(altered, frames[1], ByteArray(10))) {
            val session = freshSession()
            assertEquals(4400, assertFailsWith<ChannelClosed> { session.open(bad) }.code)
            // Nothing works after it, not even the right frame.
            assertFailsWith<ChannelClosed> { session.open(frames[0]) }
            assertFailsWith<ChannelClosed> { session.seal(ByteArray(1)) }
        }
        val session = freshSession()
        session.open(frames[0])
        assertFailsWith<ChannelClosed> { session.open(frames[0]) }
    }

    /**
     * The vector's one-time key is always the same, and Java refuses to seal twice in a row with one
     * key and nonce. A message in between lets the next handshake be sealed again.
     */
    private suspend fun freshSession(): Session = start().session.also { it.seal(ByteArray(1)) }

    @Test
    fun theAppsOwnKeysAgree() = runTest {
        val one = Crypto.ephemeralKey()
        val other = Crypto.ephemeralKey()
        assertContentEquals(one.agree(other.publicKey), other.agree(one.publicKey))
        // A point that is not on the curve is refused.
        assertFailsWith<Exception> { one.agree(byteArrayOf(4) + ByteArray(64) { 1 }) }
    }

    @Test
    fun base64UrlHasNoPaddingAndTakesNone() {
        val keys = Json.parseToJsonElement(repo.resolve("connect/protocol/vectors/key-generation.json").readText()).jsonObject
        val key = keys.getValue("device_key").jsonObject
        assertEquals(key.text("public_key_base64url"), key.hex("public_key_hex").toBase64Url())
        assertContentEquals(key.hex("public_key_hex"), key.text("public_key_base64url").fromBase64Url())
        assertFailsWith<IllegalArgumentException> { "AA==".fromBase64Url() }
        assertFailsWith<IllegalArgumentException> { "A+/A".fromBase64Url() }
    }
}

package app.zerohead.mobile.connect

import app.zerohead.mobile.crypto.AgreementKey
import app.zerohead.mobile.crypto.Crypto
import app.zerohead.mobile.crypto.HpkeSender
import app.zerohead.mobile.crypto.NONCE_BYTES
import app.zerohead.mobile.crypto.concat
import app.zerohead.mobile.crypto.u64be
import app.zerohead.mobile.crypto.xorSequence
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/** The largest relay frame, and so the largest encrypted one (PROTOCOL.md §6.5). */
internal const val MAX_FRAME_BYTES = 1_048_576
private const val SEQUENCE_BYTES = 8
private const val TAG_BYTES = 16

/** The largest message of the application: a frame without its sequence number and tag (§7.4). */
internal const val MAX_PLAINTEXT_BYTES = MAX_FRAME_BYTES - SEQUENCE_BYTES - TAG_BYTES

private const val VERSION: Byte = 0x01
private const val DEVICE_TO_COMPUTER: Byte = 0x00
private const val COMPUTER_TO_DEVICE: Byte = 0x01

private fun messageAad(direction: Byte, sequence: Long) = concat(byteArrayOf(VERSION, direction), u64be(sequence))

/**
 * The device's half of one encrypted session (PROTOCOL.md §7). Each direction is strictly
 * ordered. Any failure wipes the keys, and the session refuses everything after it (§7.6).
 */
internal class Session private constructor(
    private val sender: HpkeSender,
    private val replyKey: ByteArray,
    private val replyNonce: ByteArray,
) {
    private val sealing = Mutex()
    private val opening = Mutex()
    private var sendSequence = 1L
    private var receiveSequence = 0L
    private var over = false

    /** Device to computer (§7.4). The caller has to send the frames in the order they were sealed. */
    suspend fun seal(plaintext: ByteArray): ByteArray = sealing.withLock {
        require(plaintext.size <= MAX_PLAINTEXT_BYTES) { "a message is at most $MAX_PLAINTEXT_BYTES bytes" }
        guarded {
            val sequence = sendSequence++
            concat(u64be(sequence), sender.seal(messageAad(DEVICE_TO_COMPUTER, sequence), plaintext))
        }
    }

    /** Computer to device (§7.5). The sequence number is checked before anything is decrypted. */
    suspend fun open(frame: ByteArray): ByteArray = opening.withLock {
        guarded {
            if (frame.size > MAX_FRAME_BYTES) throw ChannelClosed(ChannelClosed.TOO_BIG, "message_too_big")
            check(frame.size >= SEQUENCE_BYTES + TAG_BYTES)
            val sequence = receiveSequence
            check(frame.copyOf(SEQUENCE_BYTES).contentEquals(u64be(sequence)))
            val plaintext = Crypto.aesGcmOpen(
                key = replyKey,
                nonce = xorSequence(replyNonce, sequence),
                aad = messageAad(COMPUTER_TO_DEVICE, sequence),
                ciphertext = frame.copyOfRange(SEQUENCE_BYTES, frame.size),
            )
            receiveSequence = sequence + 1
            plaintext
        }
    }

    fun wipe() {
        over = true
        sender.wipe()
        replyKey.fill(0)
        replyNonce.fill(0)
    }

    private suspend fun <T> guarded(work: suspend () -> T): T {
        if (over) throw failed()
        return try {
            work()
        } catch (error: CancellationException) {
            // A sequence number may be spent, so nothing can follow on this session.
            wipe()
            throw error
        } catch (error: ChannelClosed) {
            wipe()
            throw error
        } catch (_: Throwable) {
            wipe()
            throw failed()
        }
    }

    private fun failed() = ChannelClosed(ChannelClosed.DECRYPTION_FAILED, "decryption_failed")

    class Started(val handshake: ByteArray, val session: Session)

    companion object {
        /** Sets the session up and builds Message 0 (§7.2, §7.3). [ephemeral] is only for the vectors. */
        suspend fun start(
            device: AgreementKey,
            computerKey: ByteArray,
            computerId: String,
            accessPass: String,
            ephemeral: AgreementKey? = null,
        ): Started {
            val sender = HpkeSender.setup(
                recipient = computerKey,
                sender = device,
                info = "zerohead-connect-e2ee-v1:$computerId".encodeToByteArray(),
                ephemeral = ephemeral,
            )
            val header = concat(byteArrayOf(VERSION), sender.enc, device.publicKey)
            val pass = buildJsonObject { put("access_pass", accessPass) }.toString().encodeToByteArray()
            val handshake = concat(header, sender.seal(header, pass))
            return Started(
                handshake = handshake,
                session = Session(
                    sender = sender,
                    replyKey = sender.export("zerohead-connect-e2ee-v1-c2d-key".encodeToByteArray(), 32),
                    replyNonce = sender.export("zerohead-connect-e2ee-v1-c2d-nonce".encodeToByteArray(), NONCE_BYTES),
                ),
            )
        }
    }
}

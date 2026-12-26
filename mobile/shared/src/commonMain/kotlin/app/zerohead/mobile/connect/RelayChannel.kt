package app.zerohead.mobile.connect

import io.ktor.client.plugins.websocket.DefaultClientWebSocketSession
import io.ktor.websocket.CloseReason
import io.ktor.websocket.Frame
import io.ktor.websocket.close
import io.ktor.websocket.readBytes
import io.ktor.websocket.readText
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull

/** A two-way pipe of whole text messages. The real one is [RelayChannel]. */
interface MessageChannel {
    /** One message at a time, in order. */
    suspend fun send(text: String)

    /** Hands over every message in order until the channel ends, then says why. */
    suspend fun receive(onMessage: suspend (String) -> Unit): ChannelClosed

    suspend fun close()
}

/** An open encrypted channel to one computer, through the relay, which sees only ciphertext. */
internal class RelayChannel(
    private val socket: DefaultClientWebSocketSession,
    private val session: Session,
) : MessageChannel {
    private val writing = Mutex()
    private val pacer = FramePacer()

    suspend fun sendHandshake(frame: ByteArray) {
        pacer.take()
        socket.send(Frame.Binary(true, frame))
    }

    override suspend fun send(text: String) {
        val pieces = splitMessage(text)
        writing.withLock {
            for (piece in pieces) {
                pacer.take()
                socket.send(Frame.Binary(true, session.seal(piece)))
            }
        }
    }

    override suspend fun receive(onMessage: suspend (String) -> Unit): ChannelClosed {
        val assembler = MessageAssembler()
        try {
            for (frame in socket.incoming) {
                when (frame) {
                    is Frame.Binary -> assembler.push(session.open(frame.readBytes()))?.let { onMessage(it) }
                    is Frame.Text -> when (frame.readText()) {
                        "ping" -> socket.send(Frame.Text("pong"))
                        "pong" -> Unit
                        else -> return refuse(ChannelClosed(ChannelClosed.UNSUPPORTED_DATA, "unsupported_data"))
                    }
                    else -> Unit
                }
            }
        } catch (error: CancellationException) {
            throw error
        } catch (error: ChannelClosed) {
            return refuse(error)
        } catch (_: Throwable) {
            session.wipe()
            return peerClose() ?: ChannelClosed(ChannelClosed.DROPPED, "network")
        }
        session.wipe()
        return peerClose() ?: ChannelClosed(ChannelClosed.DROPPED, "network")
    }

    override suspend fun close() {
        session.wipe()
        val _ = runCatching { socket.close(CloseReason(CloseReason.Codes.NORMAL, "normal_closure")) }
    }

    /** What the other side said when it closed. */
    private suspend fun peerClose(): ChannelClosed? =
        withTimeoutOrNull(1_000) { runCatching { socket.closeReason.await() }.getOrNull() }
            ?.let { ChannelClosed(it.code.toInt() and 0xffff, it.message) }

    private suspend fun refuse(why: ChannelClosed): ChannelClosed {
        session.wipe()
        // 1003 and 1009 are the relay's own; a device says 4400 with the reason (§9.5).
        val _ = runCatching { socket.close(CloseReason(ChannelClosed.DECRYPTION_FAILED.toShort(), why.reason)) }
        return why
    }
}

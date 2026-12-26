package app.zerohead.mobile.connect

import app.zerohead.mobile.crypto.concat

/**
 * How one JSON message travels in channel messages (`plan/05` §9): each piece starts with a flag,
 * `0` for the last or only one and `1` when more follow.
 */
internal const val MAX_PIECE_BYTES = MAX_PLAINTEXT_BYTES - 1

/** The computer closes a session that sends more than this in one request. */
internal const val MAX_REQUEST_BYTES = 2 * 1024 * 1024
private const val MAX_ASSEMBLED_BYTES = 64 * 1024 * 1024

private const val LAST: Byte = 0
private const val MORE: Byte = 1

internal fun splitMessage(text: String): List<ByteArray> {
    val bytes = text.encodeToByteArray()
    require(bytes.size <= MAX_REQUEST_BYTES) { "The request is larger than the computer accepts (2 MiB)." }
    val pieces = mutableListOf<ByteArray>()
    var offset = 0
    do {
        val end = minOf(offset + MAX_PIECE_BYTES, bytes.size)
        pieces += concat(byteArrayOf(if (end == bytes.size) LAST else MORE), bytes.copyOfRange(offset, end))
        offset = end
    } while (offset < bytes.size)
    return pieces
}

/** Joins what the computer sends. One for each channel, fed in the order things arrive. */
internal class MessageAssembler {
    private val pieces = mutableListOf<ByteArray>()
    private var size = 0

    /** The whole text with its last piece, null before it. Throws on a malformed piece. */
    fun push(message: ByteArray): String? {
        val flag = message.firstOrNull()
        if (flag != LAST && flag != MORE) throw malformed()
        size += message.size - 1
        if (size > MAX_ASSEMBLED_BYTES) throw malformed()
        pieces += message.copyOfRange(1, message.size)
        if (flag == MORE) return null
        val whole = concat(*pieces.toTypedArray())
        pieces.clear()
        size = 0
        return try {
            whole.decodeToString(throwOnInvalidSequence = true)
        } catch (_: CharacterCodingException) {
            throw malformed()
        }
    }

    private fun malformed() = ChannelClosed(ChannelClosed.UNSUPPORTED_DATA, "unsupported_data")
}

package app.zerohead.mobile

import app.zerohead.mobile.connect.ChannelClosed
import app.zerohead.mobile.connect.FramePacer
import app.zerohead.mobile.connect.MAX_PIECE_BYTES
import app.zerohead.mobile.connect.MAX_REQUEST_BYTES
import app.zerohead.mobile.connect.MessageAssembler
import app.zerohead.mobile.connect.splitMessage
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.currentTime
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.testTimeSource
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNull
import kotlin.test.assertTrue

class FramingTest {
    @Test
    fun aLongMessageIsJoinedAgain() {
        val text = "é".repeat(MAX_PIECE_BYTES)
        val pieces = splitMessage(text)
        assertEquals(3, pieces.size + 1)
        val assembler = MessageAssembler()
        pieces.dropLast(1).forEach { assertNull(assembler.push(it)) }
        assertEquals(text, assembler.push(pieces.last()))
        assertEquals("", assembler.push(splitMessage("").single()))
    }

    @Test
    fun whatIsMalformedIsRefused() {
        assertFailsWith<IllegalArgumentException> { splitMessage("a".repeat(MAX_REQUEST_BYTES + 1)) }
        assertFailsWith<ChannelClosed> { MessageAssembler().push(ByteArray(0)) }
        assertFailsWith<ChannelClosed> { MessageAssembler().push(byteArrayOf(2, 65)) }
        assertFailsWith<ChannelClosed> { MessageAssembler().push(byteArrayOf(0, 0xff.toByte())) }
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun framesStayUnderTheRelaysLimit() = runTest {
        val pacer = FramePacer(testTimeSource)
        val sent = List(200) { pacer.take(); currentTime }
        // In any ten seconds, wherever they start.
        assertTrue(sent.all { start -> sent.count { it >= start && it < start + 10_000 } <= 59 })
        assertTrue(sent.last() <= 31_000)
    }
}

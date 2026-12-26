package app.zerohead.mobile.connect

import kotlinx.coroutines.delay
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds
import kotlin.time.TimeMark
import kotlin.time.TimeSource

/**
 * Spreads frames over time, so a screen that asks for a lot at once does not get the connection
 * closed. The relay allows 120 in a fixed ten seconds, counted as they arrive, so two of these
 * windows and the handshake have to fit under that: 2 × 59 + 1.
 */
internal class FramePacer(private val clock: TimeSource = TimeSource.Monotonic) {
    private val lock = Mutex()
    private val sent = ArrayDeque<TimeMark>()

    suspend fun take() = lock.withLock {
        while (true) {
            while (sent.firstOrNull()?.let { it.elapsedNow() >= WINDOW } == true) sent.removeFirst()
            if (sent.size < MAX_FRAMES) break
            delay((WINDOW - sent.first().elapsedNow()).coerceAtLeast(1.milliseconds))
        }
        sent.addLast(clock.markNow())
    }

    private companion object {
        const val MAX_FRAMES = 59
        val WINDOW = 10.seconds
    }
}

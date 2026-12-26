package app.zerohead.mobile.data

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import app.zerohead.mobile.rpc.ApiError
import app.zerohead.mobile.rpc.ConnectionState
import app.zerohead.mobile.rpc.ServerEvent
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.SerializationException

/** Something read from the computer and kept current while it is on the screen. */
@Stable
class Live<T : Any> internal constructor(initial: T?) {
    var value by mutableStateOf(initial)
        internal set

    /** Why it could not be read, in words. What was there before stays in [value]. */
    var error by mutableStateOf<String?>(null)
        internal set

    internal val again = Channel<Unit>(Channel.CONFLATED)

    fun refresh() {
        again.trySend(Unit)
    }
}

/**
 * Reads [load] now, after every reconnect, and shortly after an event that [on] says changes it.
 * [key] names it: the same key later starts with what was read last.
 */
@Composable
fun <T : Any> rememberLive(computer: Computer, key: String, on: (ServerEvent) -> Boolean, load: suspend () -> T): Live<T> {
    @Suppress("UNCHECKED_CAST")
    val live = remember(computer, key) { Live(computer.kept[key] as T?) }
    val currentLoad by rememberUpdatedState(load)
    val currentOn by rememberUpdatedState(on)
    LaunchedEffect(live) {
        launch { computer.rpc.events.collect { if (currentOn(it)) live.refresh() } }
        launch { computer.rpc.state.collect { if (it is ConnectionState.Connected) live.refresh() } }
        for (request in live.again) {
            try {
                val value = currentLoad()
                live.value = value
                live.error = null
                computer.kept[key] = value
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                live.error = error.words()
            }
            // Several events for one change become one more request.
            delay(300)
        }
    }
    return live
}

/** An error as a sentence for the owner. */
fun Throwable.words(): String = when (this) {
    is ApiError -> message?.takeIf { it.isNotBlank() } ?: "The computer refused it."
    is SerializationException, is NoSuchElementException -> "The computer sent something this app does not understand. Update the app."
    else -> message?.takeIf { it.isNotBlank() } ?: "Something went wrong. Try again."
}

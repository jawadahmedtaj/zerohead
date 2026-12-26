package app.zerohead.mobile.data

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.zerohead.mobile.connect.ConnectComputer
import app.zerohead.mobile.connect.ConnectService
import app.zerohead.mobile.connect.ServiceError
import app.zerohead.mobile.connect.SignIn
import app.zerohead.mobile.platform.Platform
import app.zerohead.mobile.rpc.RpcClient
import app.zerohead.mobile.rpc.start
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.serialization.encodeToString

/** Where the app is before a computer is open. */
sealed interface Stage {
    data object Starting : Stage

    /** The phone's own storage did not answer. Nothing is deleted for it. */
    data class Failed(val message: String) : Stage

    data object SignedOut : Stage

    /** Signed in to an account, with a computer still to pick. */
    data class Computers(val signIn: SignIn) : Stage

    data class Open(val signIn: SignIn, val computer: ConnectComputer, val api: Computer) : Stage
}

/** Who is signed in on this phone and which computer is open. Runs on the main thread. */
@Stable
class Account(private val platform: Platform, private val scope: CoroutineScope) {
    private val service = ConnectService(platform)
    private var connection: Job? = null

    var stage by mutableStateOf<Stage>(Stage.Starting)
        private set

    suspend fun start() {
        stage = Stage.Starting
        try {
            val saved = platform.secrets.get(SIGN_IN)?.let { WireJson.decodeFromString<SignIn>(it) }
            when {
                saved == null -> stage = Stage.SignedOut
                saved.computer != null && saved.device != null -> show(saved)
                else -> stage = Stage.Computers(saved)
            }
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
            stage = Stage.Failed("This phone's secure storage could not be read. Unlock the phone and try again.")
        }
    }

    /** Uses a pairing code from the computer and opens that computer. */
    suspend fun pair(code: String) {
        val signIn = service.pair(code)
        save(signIn)
        show(signIn)
    }

    suspend fun signIn(email: String, password: String) {
        val signIn = service.signIn(email, password)
        save(signIn)
        stage = Stage.Computers(signIn)
    }

    suspend fun computers(signIn: SignIn): List<ConnectComputer> = service.computers(signIn.token)

    suspend fun open(signIn: SignIn, computer: ConnectComputer) {
        val ready = signIn.copy(device = signIn.device ?: service.registerDevice(signIn.token), computer = computer)
        save(ready)
        show(ready)
    }

    /** Back to the list of computers. A phone paired with a code has only its one. */
    suspend fun leaveComputer() {
        val signIn = (stage as? Stage.Open)?.signIn ?: return
        if (signIn.paired) return
        close()
        // Asked for again when the next one opens, in case this phone was removed at the service.
        val left = signIn.copy(computer = null, device = null)
        save(left)
        stage = Stage.Computers(left)
    }

    /**
     * Signs out and removes this phone at the service, with its key and every remembered computer.
     * When the service cannot be told, nothing is forgotten, unless [anyway].
     */
    suspend fun forget(anyway: Boolean = false) {
        val signIn = when (val now = stage) {
            is Stage.Open -> now.signIn
            is Stage.Computers -> now.signIn
            else -> return
        }
        try {
            service.removeDevice(signIn)
            if (!signIn.paired) {
                try {
                    service.signOut(signIn.token)
                } catch (error: ServiceError) {
                    if (error.status != 401) throw error
                }
            }
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            if (!anyway) throw error
        }
        close()
        platform.secrets.clear()
        platform.deviceKeys.delete()
        stage = Stage.SignedOut
    }

    private fun show(signIn: SignIn) {
        close()
        val computer = checkNotNull(signIn.computer)
        val rpc = RpcClient { service.openChannel(signIn, computer.id) }
        connection = rpc.start(scope)
        stage = Stage.Open(signIn, computer, Computer(rpc))
    }

    private fun close() {
        connection?.cancel()
        connection = null
    }

    private suspend fun save(signIn: SignIn) = platform.secrets.set(SIGN_IN, WireJson.encodeToString(signIn))

    private companion object {
        const val SIGN_IN = "sign-in"
    }
}

/** What went wrong at the service, in the words of the web app. */
fun Throwable.accountWords(): String = when ((this as? ServiceError)?.code) {
    null -> "zerohead Connect could not be reached. Check your connection and try again."
    "INVALID_EMAIL_OR_PASSWORD" -> "That email and password do not match."
    "invalid_pairing_code" -> "That code is not right, or it ran out. Check it, or ask your computer for a new one."
    "rate_limited" -> "Too many tries. Wait a few minutes and try again."
    "too_many_paired_devices" -> "That computer has as many paired devices as it can. Remove one there, then try again."
    "plan_limit_exceeded" -> "Your account has as many devices as its plan allows. Remove one, or pair with a code instead."
    else -> message?.takeIf { it.isNotBlank() } ?: "The service refused it."
}

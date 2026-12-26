package app.zerohead.mobile

import app.zerohead.mobile.crypto.Crypto
import app.zerohead.mobile.platform.IosPlatform
import kotlinx.coroutines.runBlocking
import platform.Foundation.NSProcessInfo
import platform.posix.exit
import kotlin.experimental.ExperimentalNativeApi

/**
 * Uses the Keychain and the device key for real, says how it went and ends the app. Only in a debug
 * build started with `ZEROHEAD_SELF_CHECK=1`, which `mobile.yml` does: a test program has no Keychain.
 * It removes the sign-in and the key it finds.
 */
@OptIn(ExperimentalNativeApi::class)
internal fun selfCheckIfAsked() {
    if (!kotlin.native.Platform.isDebugBinary) return
    if (NSProcessInfo.processInfo.environment["ZEROHEAD_SELF_CHECK"] != "1") return
    val steps = listOf<Pair<String, suspend () -> Unit>>(
        "secrets" to {
            val secrets = IosPlatform().secrets
            secrets.clear()
            check(secrets.get("check") == null)
            secrets.set("check", "first")
            secrets.set("check", "second ✓")
            check(IosPlatform().secrets.get("check") == "second ✓")
            secrets.set("check", null)
            check(secrets.get("check") == null)
        },
        "device key" to {
            val keys = IosPlatform().deviceKeys
            keys.delete()
            val made = keys.loadOrCreate()
            val found = IosPlatform().deviceKeys.loadOrCreate()
            check(made.publicKey.contentEquals(found.publicKey)) { "Another key was found." }
            val peer = Crypto.ephemeralKey()
            check(found.agree(peer.publicKey).contentEquals(peer.agree(made.publicKey))) { "The secrets differ." }
            keys.delete()
            val next = keys.loadOrCreate()
            check(!next.publicKey.contentEquals(made.publicKey)) { "The key was not deleted." }
            keys.delete()
        },
    )
    var failed = false
    for ((name, step) in steps) {
        val error = runCatching { runBlocking { step() } }.exceptionOrNull()
        failed = failed || error != null
        println("self-check $name: ${error ?: "ok"}")
    }
    println(if (failed) "self-check failed" else "self-check passed")
    exit(if (failed) 1 else 0)
}

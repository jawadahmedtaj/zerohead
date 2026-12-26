package app.zerohead.mobile.rpc

import app.zerohead.mobile.connect.ChannelClosed
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds

/** How a problem ends: by itself after growing waits, or only when the owner does something. */
enum class Retry(val first: Duration, val last: Duration) {
    NORMAL(500.milliseconds, 15.seconds),

    /** The computer is not there right now. */
    SLOW(5.seconds, 60.seconds),

    /** The service or the computer applied a limit. */
    LIMIT(15.seconds, 120.seconds),
    NEVER(Duration.INFINITE, Duration.INFINITE),
}

/** Why the computer cannot be reached, in words. The same cases as `web/src/api/problems.ts`. */
enum class Problem(val title: String, val message: String, val retry: Retry) {
    SIGNED_OUT("You are signed out", "Sign in again to reach your computer.", Retry.NEVER),
    COMPUTER_OFFLINE(
        "Your computer is offline",
        "Check that it is on, awake and online, and that zerohead is running. This tries again by itself.",
        Retry.SLOW,
    ),
    COMPUTER_REPLACED("Connecting again", "The computer opened a newer connection.", Retry.SLOW),
    COMPUTER_UNLINKED(
        "This computer was unlinked",
        "It can no longer be reached from here. Link it again on the computer, or pick another one.",
        Retry.NEVER,
    ),
    REFUSED(
        "The computer refused this phone",
        "It was refused or revoked in zerohead's settings. Allow it again on the computer in Settings, Remote access.",
        Retry.NEVER,
    ),
    DEVICE_REMOVED("This phone was removed", "Sign in or pair again to reach the computer.", Retry.NEVER),
    LIMIT("Too many connections", "This waits a while and tries again.", Retry.LIMIT),
    KEY_CHANGED(
        "The computer's encryption key changed",
        "This phone remembers another key for this computer, so it did not connect. Someone may be interfering. " +
            "Forget this phone and pair again only if you expected the change.",
        Retry.NEVER,
    ),
    SERVER_OUTDATED("zerohead on the computer is too old", "Update zerohead on the computer, then try again.", Retry.NEVER),
    APP_OUTDATED("This app is too old", "The zerohead on your computer needs a newer version of this app.", Retry.NEVER),
    PASS_REJECTED("Connecting again", "The computer did not take this phone's pass.", Retry.NORMAL),
    PASS_NOT_ACCEPTED(
        "The computer did not let this phone in",
        "Restart zerohead on the computer and check that its clock is right. Then try again.",
        Retry.NEVER,
    ),
    RESTARTING("zerohead on the computer is restarting", "This tries again by itself.", Retry.SLOW),
    NETWORK("Connection lost", "Reconnecting.", Retry.NORMAL),
    SERVICE_ERROR("Connect had a problem", "This tries again by itself.", Retry.SLOW),
    PROTOCOL("The encrypted session failed", "Reconnecting with a new one.", Retry.NORMAL),
    ;

    companion object {
        fun of(closed: ChannelClosed): Problem = when (closed.code) {
            ChannelClosed.SIGNED_OUT -> SIGNED_OUT
            ChannelClosed.DEVICE_NOT_FOUND, 4004 -> DEVICE_REMOVED
            ChannelClosed.COMPUTER_NOT_FOUND, 4003 -> COMPUTER_UNLINKED
            ChannelClosed.SERVICE_ERROR -> SERVICE_ERROR
            ChannelClosed.DROPPED -> NETWORK
            4002 -> COMPUTER_OFFLINE
            4001, 4005 -> COMPUTER_REPLACED
            4008, 4009, 4010 -> LIMIT
            // Only this reason is about the phone. Any other is a pass the computer would not take.
            4401 -> if (closed.reason == "device_refused") REFUSED else PASS_REJECTED
            ChannelClosed.DECRYPTION_FAILED ->
                if (closed.reason == "computer_key_mismatch" || closed.reason == "invalid_computer_key") KEY_CHANGED else PROTOCOL
            ChannelClosed.NORMAL -> if (closed.reason == "server_stopping") RESTARTING else NETWORK
            1011 -> RESTARTING
            else -> PROTOCOL
        }
    }
}

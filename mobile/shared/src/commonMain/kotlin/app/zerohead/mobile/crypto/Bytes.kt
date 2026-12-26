package app.zerohead.mobile.crypto

import kotlin.io.encoding.Base64

private val base64Url = Base64.UrlSafe.withPadding(Base64.PaddingOption.ABSENT)

/** Unpadded base64url, the only form the Connect protocol uses (PROTOCOL.md §1). */
fun ByteArray.toBase64Url(): String = base64Url.encode(this)

/** Throws `IllegalArgumentException` on anything that is not unpadded base64url. */
fun String.fromBase64Url(): ByteArray = base64Url.decode(this)

internal fun concat(vararg parts: ByteArray): ByteArray {
    val out = ByteArray(parts.sumOf { it.size })
    var offset = 0
    for (part in parts) {
        part.copyInto(out, offset)
        offset += part.size
    }
    return out
}

internal fun u64be(value: Long): ByteArray = ByteArray(8) { (value ushr (56 - 8 * it)).toByte() }

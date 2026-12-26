package app.zerohead.mobile.crypto

/**
 * The sender's half of RFC 9180 HPKE in auth mode, for the one suite the Connect protocol uses
 * (PROTOCOL.md §7.1): DHKEM(P-256, HKDF-SHA256), HKDF-SHA256, AES-256-GCM.
 *
 * `HpkeVectorTest` holds it to the vectors that the service and the computer are held to.
 */
internal class HpkeSender private constructor(
    /** The ephemeral public key, which the computer needs to set up its own half. */
    val enc: ByteArray,
    private val key: ByteArray,
    private val baseNonce: ByteArray,
    private val exporterSecret: ByteArray,
) {
    private var sequence = 0L

    /** Seals the next message. The sequence number is spent whether or not the caller sends it. */
    suspend fun seal(aad: ByteArray, plaintext: ByteArray): ByteArray {
        check(sequence < Long.MAX_VALUE) { "the sequence number would wrap" }
        val nonce = xorSequence(baseNonce, sequence)
        sequence += 1
        return Crypto.aesGcmSeal(key, nonce, aad, plaintext)
    }

    suspend fun export(context: ByteArray, length: Int): ByteArray =
        labeledExpand(HPKE_SUITE, exporterSecret, "sec", context, length)

    fun wipe() {
        key.fill(0)
        baseNonce.fill(0)
        exporterSecret.fill(0)
    }

    companion object {
        /** `SetupAuthS`. [ephemeral] is given only by the vector tests. */
        suspend fun setup(
            recipient: ByteArray,
            sender: AgreementKey,
            info: ByteArray,
            ephemeral: AgreementKey? = null,
        ): HpkeSender {
            requirePoint(recipient)
            val once = ephemeral ?: Crypto.ephemeralKey()
            val enc = once.publicKey

            // AuthEncap
            val dh = concat(once.agree(recipient), sender.agree(recipient))
            val kemContext = concat(enc, recipient, sender.publicKey)
            val eaePrk = labeledExtract(KEM_SUITE, EMPTY, "eae_prk", dh)
            val sharedSecret = labeledExpand(KEM_SUITE, eaePrk, "shared_secret", kemContext, 32)

            // KeySchedule, with no pre-shared key
            val pskIdHash = labeledExtract(HPKE_SUITE, EMPTY, "psk_id_hash", EMPTY)
            val infoHash = labeledExtract(HPKE_SUITE, EMPTY, "info_hash", info)
            val context = concat(byteArrayOf(MODE_AUTH), pskIdHash, infoHash)
            val secret = labeledExtract(HPKE_SUITE, sharedSecret, "secret", EMPTY)
            val result = HpkeSender(
                enc = enc,
                key = labeledExpand(HPKE_SUITE, secret, "key", context, 32),
                baseNonce = labeledExpand(HPKE_SUITE, secret, "base_nonce", context, NONCE_BYTES),
                exporterSecret = labeledExpand(HPKE_SUITE, secret, "exp", context, 32),
            )
            listOf(dh, eaePrk, sharedSecret, secret).forEach { it.fill(0) }
            return result
        }
    }
}

internal const val NONCE_BYTES = 12
private const val MODE_AUTH: Byte = 0x02
private const val HASH_BYTES = 32
private val EMPTY = ByteArray(0)
private val HPKE_V1 = "HPKE-v1".encodeToByteArray()
private val KEM_SUITE = "KEM".encodeToByteArray() + byteArrayOf(0x00, 0x10)
private val HPKE_SUITE = "HPKE".encodeToByteArray() + byteArrayOf(0x00, 0x10, 0x00, 0x01, 0x00, 0x02)

/** The base nonce with the sequence number mixed into its last eight bytes. */
internal fun xorSequence(base: ByteArray, sequence: Long): ByteArray {
    val nonce = base.copyOf()
    val counter = u64be(sequence)
    for (i in counter.indices) {
        val at = nonce.size - counter.size + i
        nonce[at] = (nonce[at].toInt() xor counter[i].toInt()).toByte()
    }
    return nonce
}

private suspend fun labeledExtract(suite: ByteArray, salt: ByteArray, label: String, ikm: ByteArray): ByteArray =
    // HKDF pads a salt with zeros, so an empty one is a block of them. Some libraries refuse an empty key.
    Crypto.hmacSha256(if (salt.isEmpty()) ByteArray(HASH_BYTES) else salt, concat(HPKE_V1, suite, label.encodeToByteArray(), ikm))

private suspend fun labeledExpand(suite: ByteArray, prk: ByteArray, label: String, info: ByteArray, length: Int): ByteArray {
    // Everything this protocol derives fits one block of the hash.
    require(length in 1..HASH_BYTES)
    val labeled = concat(byteArrayOf(0, length.toByte()), HPKE_V1, suite, label.encodeToByteArray(), info)
    return Crypto.hmacSha256(prk, concat(labeled, byteArrayOf(1))).copyOf(length)
}

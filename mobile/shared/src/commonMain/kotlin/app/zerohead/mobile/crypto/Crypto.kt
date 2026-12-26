package app.zerohead.mobile.crypto

import dev.whyoleg.cryptography.CryptographyProvider
import dev.whyoleg.cryptography.DelicateCryptographyApi
import dev.whyoleg.cryptography.algorithms.AES
import dev.whyoleg.cryptography.algorithms.EC
import dev.whyoleg.cryptography.algorithms.ECDH
import dev.whyoleg.cryptography.algorithms.HMAC
import dev.whyoleg.cryptography.algorithms.SHA256

/** The size of an uncompressed P-256 point: `0x04 || X || Y`. */
const val PUBLIC_KEY_BYTES = 65

/**
 * One P-256 key pair that can do a key agreement and nothing else. The private half has no
 * accessor on purpose: on a phone the device's own key stays in the system's key hardware.
 */
interface AgreementKey {
    /** 65 bytes, uncompressed. */
    val publicKey: ByteArray

    /** The X coordinate of the shared point, 32 bytes. Fails for a [peer] that is not on the curve. */
    suspend fun agree(peer: ByteArray): ByteArray
}

/** The few primitives the channel is built from, each done by the platform's own library. */
internal object Crypto {
    private val provider = CryptographyProvider.Default

    /** A key for one use, in memory. */
    suspend fun ephemeralKey(): AgreementKey {
        val ecdh = provider.get(ECDH)
        val pair = ecdh.keyPairGenerator(EC.Curve.P256).generateKey()
        val public = pair.publicKey.encodeToByteArray(EC.PublicKey.Format.RAW)
        return object : AgreementKey {
            override val publicKey = public

            override suspend fun agree(peer: ByteArray): ByteArray {
                requirePoint(peer)
                val key = ecdh.publicKeyDecoder(EC.Curve.P256).decodeFromByteArray(EC.PublicKey.Format.RAW, peer)
                return pair.privateKey.sharedSecretGenerator().generateSharedSecretToByteArray(key)
            }
        }
    }

    suspend fun hmacSha256(key: ByteArray, data: ByteArray): ByteArray =
        provider.get(HMAC).keyDecoder(SHA256)
            .decodeFromByteArray(HMAC.Key.Format.RAW, key)
            .signatureGenerator()
            .generateSignature(data)

    @OptIn(DelicateCryptographyApi::class)
    suspend fun aesGcmSeal(key: ByteArray, nonce: ByteArray, aad: ByteArray, plaintext: ByteArray): ByteArray =
        aesKey(key).cipher().encryptWithIv(nonce, plaintext, aad)

    /** Throws when the ciphertext, the tag or [aad] is not what was sealed. */
    @OptIn(DelicateCryptographyApi::class)
    suspend fun aesGcmOpen(key: ByteArray, nonce: ByteArray, aad: ByteArray, ciphertext: ByteArray): ByteArray =
        aesKey(key).cipher().decryptWithIv(nonce, ciphertext, aad)

    private suspend fun aesKey(key: ByteArray): AES.GCM.Key =
        provider.get(AES.GCM).keyDecoder().decodeFromByteArray(AES.Key.Format.RAW, key)
}

internal fun requirePoint(key: ByteArray) {
    require(key.size == PUBLIC_KEY_BYTES && key[0] == 0x04.toByte()) { "not an uncompressed P-256 public key" }
}

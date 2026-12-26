package app.zerohead.mobile.platform

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.core.content.edit
import app.zerohead.mobile.crypto.AgreementKey
import app.zerohead.mobile.crypto.PUBLIC_KEY_BYTES
import app.zerohead.mobile.crypto.requirePoint
import io.ktor.client.HttpClient
import io.ktor.client.HttpClientConfig
import io.ktor.client.engine.okhttp.OkHttp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.math.BigInteger
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec
import java.util.concurrent.TimeUnit
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class AndroidPlatform(context: Context, override val serviceUrl: String, override val appVersion: String) : Platform {
    override val deviceName: String =
        "${Build.MANUFACTURER.replaceFirstChar(Char::titlecase)} ${Build.MODEL}".take(100)
    override val deviceKeys: DeviceKeyStore = AndroidDeviceKeys()
    override val secrets: SecretStore = AndroidSecrets(context.applicationContext)

    override fun httpClient(configure: HttpClientConfig<*>.() -> Unit) = HttpClient(OkHttp) {
        engine {
            // Finds a socket that died without a word, such as after a change of network.
            config { pingInterval(30, TimeUnit.SECONDS) }
        }
        configure()
    }
}

private const val STORE = "AndroidKeyStore"

private fun store(): KeyStore = KeyStore.getInstance(STORE).apply { load(null) }

/** The device key, made in the Android Keystore for key agreement only. It never leaves it. */
private class AndroidDeviceKeys : DeviceKeyStore {
    private val lock = Mutex()

    override suspend fun loadOrCreate(): AgreementKey = lock.withLock {
        withContext(Dispatchers.IO) {
            val store = store()
            if (!store.containsAlias(ALIAS)) {
                KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, STORE).run {
                    initialize(
                        KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_AGREE_KEY)
                            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                            .build(),
                    )
                    generateKeyPair()
                }
            }
            KeystoreKey(store.getKey(ALIAS, null) as PrivateKey, store.getCertificate(ALIAS).publicKey as ECPublicKey)
        }
    }

    override suspend fun delete() = lock.withLock {
        withContext(Dispatchers.IO) { store().deleteEntry(ALIAS) }
    }

    private companion object {
        const val ALIAS = "zerohead.device"
    }
}

private class KeystoreKey(private val private: PrivateKey, private val public: ECPublicKey) : AgreementKey {
    override val publicKey: ByteArray =
        byteArrayOf(0x04) + public.w.affineX.toFixed32() + public.w.affineY.toFixed32()

    override suspend fun agree(peer: ByteArray): ByteArray = withContext(Dispatchers.IO) {
        requirePoint(peer)
        val point = ECPoint(BigInteger(1, peer.copyOfRange(1, 33)), BigInteger(1, peer.copyOfRange(33, PUBLIC_KEY_BYTES)))
        val key = KeyFactory.getInstance("EC").generatePublic(ECPublicKeySpec(point, public.params))
        KeyAgreement.getInstance("ECDH", STORE).run {
            init(private)
            doPhase(key, true)
            generateSecret()
        }
    }
}

private fun BigInteger.toFixed32(): ByteArray {
    val bytes = toByteArray()
    return ByteArray(32).also { out ->
        val from = maxOf(0, bytes.size - 32)
        bytes.copyInto(out, 32 - (bytes.size - from), from)
    }
}

/** Values encrypted with a Keystore key. The file alone is worth nothing on another phone. */
private class AndroidSecrets(context: Context) : SecretStore {
    private val file = context.getSharedPreferences("secrets", Context.MODE_PRIVATE)
    private val lock = Mutex()

    override suspend fun get(name: String): String? = locked {
        val sealed = file.getString(name, null)?.let { Base64.decode(it, Base64.NO_WRAP) } ?: return@locked null
        val cipher = cipher()
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, sealed, 0, NONCE))
        cipher.updateAAD(name.encodeToByteArray())
        cipher.doFinal(sealed, NONCE, sealed.size - NONCE).decodeToString()
    }

    override suspend fun set(name: String, value: String?) = locked {
        val sealed = value?.let {
            val cipher = cipher()
            cipher.init(Cipher.ENCRYPT_MODE, key())
            cipher.updateAAD(name.encodeToByteArray())
            Base64.encodeToString(cipher.iv + cipher.doFinal(it.encodeToByteArray()), Base64.NO_WRAP)
        }
        file.edit(commit = true) { if (sealed == null) remove(name) else putString(name, sealed) }
    }

    override suspend fun clear() = locked {
        file.edit(commit = true) { clear() }
        store().deleteEntry(ALIAS)
    }

    private suspend fun <T> locked(work: () -> T): T = lock.withLock { withContext(Dispatchers.IO) { work() } }

    private fun cipher() = Cipher.getInstance("AES/GCM/NoPadding")

    private fun key(): SecretKey = store().getKey(ALIAS, null) as SecretKey?
        ?: KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE).run {
            init(
                KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .build(),
            )
            generateKey()
        }

    private companion object {
        const val ALIAS = "zerohead.secrets"
        const val NONCE = 12
    }
}

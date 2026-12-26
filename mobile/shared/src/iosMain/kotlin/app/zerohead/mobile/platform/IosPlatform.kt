@file:OptIn(ExperimentalForeignApi::class, BetaInteropApi::class)

package app.zerohead.mobile.platform

import app.zerohead.mobile.crypto.AgreementKey
import app.zerohead.mobile.crypto.requirePoint
import io.ktor.client.HttpClient
import io.ktor.client.HttpClientConfig
import io.ktor.client.engine.darwin.Darwin
import kotlinx.cinterop.BetaInteropApi
import kotlinx.cinterop.ExperimentalForeignApi
import kotlinx.cinterop.addressOf
import kotlinx.cinterop.alloc
import kotlinx.cinterop.memScoped
import kotlinx.cinterop.ptr
import kotlinx.cinterop.usePinned
import kotlinx.cinterop.value
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import platform.CoreFoundation.CFDictionaryRef
import platform.CoreFoundation.CFErrorRefVar
import platform.CoreFoundation.CFRelease
import platform.CoreFoundation.CFTypeRef
import platform.CoreFoundation.CFTypeRefVar
import platform.CoreFoundation.kCFBooleanTrue
import platform.Foundation.CFBridgingRelease
import platform.Foundation.CFBridgingRetain
import platform.Foundation.NSBundle
import platform.Foundation.NSData
import platform.Foundation.create
import platform.Security.SecAccessControlCreateWithFlags
import platform.Security.SecItemAdd
import platform.Security.SecItemCopyMatching
import platform.Security.SecItemDelete
import platform.Security.SecKeyCopyExternalRepresentation
import platform.Security.SecKeyCopyKeyExchangeResult
import platform.Security.SecKeyCopyPublicKey
import platform.Security.SecKeyCreateRandomKey
import platform.Security.SecKeyCreateWithData
import platform.Security.SecKeyRef
import platform.Security.errSecItemNotFound
import platform.Security.errSecSuccess
import platform.Security.kSecAccessControlPrivateKeyUsage
import platform.Security.kSecAttrAccessControl
import platform.Security.kSecAttrAccessible
import platform.Security.kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
import platform.Security.kSecAttrAccount
import platform.Security.kSecAttrApplicationTag
import platform.Security.kSecAttrIsPermanent
import platform.Security.kSecAttrKeyClass
import platform.Security.kSecAttrKeyClassPublic
import platform.Security.kSecAttrKeySizeInBits
import platform.Security.kSecAttrKeyType
import platform.Security.kSecAttrKeyTypeECSECPrimeRandom
import platform.Security.kSecAttrService
import platform.Security.kSecAttrTokenID
import platform.Security.kSecAttrTokenIDSecureEnclave
import platform.Security.kSecClass
import platform.Security.kSecClassGenericPassword
import platform.Security.kSecClassKey
import platform.Security.kSecKeyAlgorithmECDHKeyExchangeStandard
import platform.Security.kSecPrivateKeyAttrs
import platform.Security.kSecReturnData
import platform.Security.kSecReturnRef
import platform.Security.kSecValueData
import platform.UIKit.UIDevice
import platform.posix.memcpy

class IosPlatform : Platform {
    private val info = NSBundle.mainBundle
    override val serviceUrl =
        info.objectForInfoDictionaryKey("ZeroheadConnectURL") as? String ?: "https://connect.zerohead.app"
    override val appVersion = info.objectForInfoDictionaryKey("CFBundleShortVersionString") as? String ?: ""

    // Since iOS 16 this is the model, such as "iPhone", and not the name the owner gave it.
    override val deviceName = UIDevice.currentDevice.name.take(100)
    override val deviceKeys: DeviceKeyStore = IosDeviceKeys()
    override val secrets: SecretStore = IosSecrets()

    override fun httpClient(configure: HttpClientConfig<*>.() -> Unit) = HttpClient(Darwin) { configure() }
}

/** A Keychain query as Core Foundation wants it. Released after [use]. */
private inline fun <T> query(vararg entries: Pair<CFTypeRef?, Any?>, use: (CFDictionaryRef) -> T): T {
    val map = entries.associate { (key, value) -> bridge(key) to value }
    val dictionary = CFBridgingRetain(map)
    try {
        @Suppress("UNCHECKED_CAST")
        return use(dictionary as CFDictionaryRef)
    } finally {
        CFRelease(dictionary)
    }
}

/** A Core Foundation constant as an object. It is retained first, because the release gives one back. */
private fun bridge(ref: CFTypeRef?): Any? = CFBridgingRelease(platform.CoreFoundation.CFRetain(ref))

private fun ByteArray.toData(): NSData =
    if (isEmpty()) NSData() else usePinned { NSData.create(bytes = it.addressOf(0), length = size.toULong()) }

private fun NSData.toBytes(): ByteArray {
    val out = ByteArray(length.toInt())
    if (out.isNotEmpty()) out.usePinned { memcpy(it.addressOf(0), bytes, length) }
    return out
}

/** The device key, made in the Secure Enclave. Only a simulator without one keeps it in the Keychain. */
private class IosDeviceKeys : DeviceKeyStore {
    private val lock = Mutex()
    private val tag = "app.zerohead.device".encodeToByteArray().toData()
    private var loaded: AgreementKey? = null

    override suspend fun loadOrCreate(): AgreementKey = lock.withLock {
        loaded ?: IosKey(find() ?: create(enclave = true) ?: create(enclave = false) ?: error("The device key could not be made."))
            .also { loaded = it }
    }

    override suspend fun delete() = lock.withLock {
        loaded = null
        query(kSecClass to bridge(kSecClassKey), kSecAttrApplicationTag to tag) { SecItemDelete(it) }
        Unit
    }

    private fun find(): SecKeyRef? = memScoped {
        val found = alloc<CFTypeRefVar>()
        val status = query(
            kSecClass to bridge(kSecClassKey),
            kSecAttrApplicationTag to tag,
            kSecAttrKeyType to bridge(kSecAttrKeyTypeECSECPrimeRandom),
            kSecReturnRef to bridge(kCFBooleanTrue),
        ) { SecItemCopyMatching(it, found.ptr) }
        when (status) {
            errSecSuccess -> {
                @Suppress("UNCHECKED_CAST")
                found.value as SecKeyRef?
            }
            errSecItemNotFound -> null
            // A locked phone, for example. Making another key here would make this another device.
            else -> error("The Keychain answered $status.")
        }
    }

    private fun create(enclave: Boolean): SecKeyRef? = memScoped {
        val access = SecAccessControlCreateWithFlags(
            null,
            kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            if (enclave) kSecAccessControlPrivateKeyUsage else 0u,
            null,
        ) ?: return null
        val private = mapOf(
            bridge(kSecAttrIsPermanent) to bridge(kCFBooleanTrue),
            bridge(kSecAttrApplicationTag) to tag,
            bridge(kSecAttrAccessControl) to CFBridgingRelease(access),
        )
        val base = arrayOf<Pair<CFTypeRef?, Any?>>(
            kSecAttrKeyType to bridge(kSecAttrKeyTypeECSECPrimeRandom),
            kSecAttrKeySizeInBits to 256,
            kSecPrivateKeyAttrs to private,
        )
        val all = if (enclave) base + (kSecAttrTokenID to bridge(kSecAttrTokenIDSecureEnclave)) else base
        query(*all) { SecKeyCreateRandomKey(it, null) }
    }
}

private class IosKey(private val private: SecKeyRef) : AgreementKey {
    override val publicKey: ByteArray = run {
        val public = checkNotNull(SecKeyCopyPublicKey(private))
        val data = CFBridgingRelease(SecKeyCopyExternalRepresentation(public, null)) as NSData
        CFRelease(public)
        data.toBytes().also(::requirePoint)
    }

    override suspend fun agree(peer: ByteArray): ByteArray {
        requirePoint(peer)
        val data = CFBridgingRetain(peer.toData())
        val other = query(
            kSecAttrKeyType to bridge(kSecAttrKeyTypeECSECPrimeRandom),
            kSecAttrKeyClass to bridge(kSecAttrKeyClassPublic),
        ) {
            @Suppress("UNCHECKED_CAST")
            SecKeyCreateWithData(data as platform.CoreFoundation.CFDataRef, it, null)
        }
        CFRelease(data)
        requireNotNull(other) { "not a point on P-256" }
        try {
            val secret = memScoped {
                val error = alloc<CFErrorRefVar>()
                query { SecKeyCopyKeyExchangeResult(private, kSecKeyAlgorithmECDHKeyExchangeStandard, other, it, error.ptr) }
            }
            return (CFBridgingRelease(checkNotNull(secret) { "The key agreement failed." }) as NSData).toBytes()
        } finally {
            CFRelease(other)
        }
    }
}

/** Values in the Keychain, readable after the first unlock and never moved to another phone. */
private class IosSecrets : SecretStore {
    private val service = "app.zerohead.mobile"

    override suspend fun get(name: String): String? = memScoped {
        val found = alloc<CFTypeRefVar>()
        val status = query(
            kSecClass to bridge(kSecClassGenericPassword),
            kSecAttrService to service,
            kSecAttrAccount to name,
            kSecReturnData to bridge(kCFBooleanTrue),
        ) { SecItemCopyMatching(it, found.ptr) }
        when (status) {
            errSecSuccess -> (CFBridgingRelease(found.value) as NSData).toBytes().decodeToString()
            errSecItemNotFound -> null
            else -> error("The Keychain answered $status.")
        }
    }

    override suspend fun set(name: String, value: String?) {
        remove(kSecAttrAccount to name)
        if (value == null) return
        val status = query(
            kSecClass to bridge(kSecClassGenericPassword),
            kSecAttrService to service,
            kSecAttrAccount to name,
            kSecAttrAccessible to bridge(kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly),
            kSecValueData to value.encodeToByteArray().toData(),
        ) { SecItemAdd(it, null) }
        check(status == errSecSuccess) { "The Keychain answered $status." }
    }

    override suspend fun clear() = remove()

    private fun remove(vararg more: Pair<CFTypeRef?, Any?>) {
        val status = query(
            kSecClass to bridge(kSecClassGenericPassword),
            kSecAttrService to service,
            *more,
        ) { SecItemDelete(it) }
        check(status == errSecSuccess || status == errSecItemNotFound) { "The Keychain answered $status." }
    }
}

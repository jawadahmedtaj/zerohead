package app.zerohead.mobile.platform

import app.zerohead.mobile.crypto.AgreementKey
import io.ktor.client.HttpClient
import io.ktor.client.HttpClientConfig

/**
 * What the shared code needs from the phone. Each app makes one at start and hands it to
 * `ZeroheadApp`; the tests have one that keeps everything in memory.
 */
interface Platform {
    /** The Connect service. `https`, except for a debug build pointed at a local one. */
    val serviceUrl: String

    /** What the computer shows for this phone, such as "Pixel 9". */
    val deviceName: String

    val appVersion: String

    val deviceKeys: DeviceKeyStore

    val secrets: SecretStore

    fun httpClient(configure: HttpClientConfig<*>.() -> Unit): HttpClient
}

/**
 * The long-lived key that says which device this is. It is made in the phone's key hardware where
 * there is any and cannot be read out of it, also not by this app.
 */
interface DeviceKeyStore {
    suspend fun loadOrCreate(): AgreementKey

    /** Forgets the key. The next [loadOrCreate] makes another one, which is another device. */
    suspend fun delete()
}

/** Small values kept encrypted on this phone only: never in a backup and never on another phone. */
interface SecretStore {
    suspend fun get(name: String): String?

    /** `null` removes it. */
    suspend fun set(name: String, value: String?)

    suspend fun clear()
}

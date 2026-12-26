package com.relay.signage

import android.content.Context
import android.content.SharedPreferences
import java.security.SecureRandom

/** The Relay this device belongs to. `id` is the install's own, which outlasts a change of address. */
data class RelayServer(val name: String, val address: Address, val id: String)

/** What the app remembers. It is kept out of backups: a copy on another device would be the same device to Relay. */
class Settings(context: Context) {
    private val kept: SharedPreferences = context.getSharedPreferences("signage", Context.MODE_PRIVATE)

    /** This device's own secret, made once. */
    val key: String
        @Synchronized get() = kept.getString("key", null) ?: ByteArray(16).also { SecureRandom().nextBytes(it) }
            .joinToString("") { "%02x".format(it) }
            .also { kept.edit().putString("key", it).apply() }

    var relay: RelayServer?
        get() {
            val host = kept.getString("host", null) ?: return null
            return RelayServer(kept.getString("relay", null) ?: host, Address(host, kept.getInt("port", DEFAULT_PORT)), kept.getString("relay_id", null).orEmpty())
        }
        set(value) = kept.edit().apply {
            if (value == null) {
                listOf("host", "port", "relay", "relay_id", "path").forEach { remove(it) }
            } else {
                putString("host", value.address.host).putInt("port", value.address.port).putString("relay", value.name).putString("relay_id", value.id)
            }
        }.apply()

    /** The screen Relay last gave this device: shown at once at the next start, with or without Relay. */
    var path: String?
        get() = kept.getString("path", null)
        set(value) = kept.edit().putString("path", value).apply()

    var pin: String?
        get() = kept.getString("pin", null)
        set(value) = kept.edit().putString("pin", value).apply()

    var startAtPowerOn: Boolean
        get() = kept.getBoolean("start", false)
        set(value) = kept.edit().putBoolean("start", value).apply()
}

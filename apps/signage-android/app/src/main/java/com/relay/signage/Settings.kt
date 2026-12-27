package com.relay.signage

import android.content.Context
import android.content.SharedPreferences
import org.json.JSONObject

/** The Relay this device belongs to. `id` is the install's own, which outlasts a change of address; `viewer` its caption pages' port. */
data class RelayServer(val name: String, val address: Address, val id: String, val viewer: Int? = null)

/** What the app remembers. It is kept out of backups: a copy on another device would be the same device to Relay. */
class Settings(context: Context) {
    private val kept: SharedPreferences = context.getSharedPreferences("signage", Context.MODE_PRIVATE)

    /** This device's own secret, made once. */
    val key: String get() = secret("key")

    /** What Relay's Panels page knows a live display by. Relay shows that id to its operators, so it is not the key. */
    val panel: String get() = secret("panel")

    @Synchronized
    private fun secret(name: String) = kept.getString(name, null) ?: randomHex().also { kept.edit().putString(name, it).apply() }

    var relay: RelayServer?
        get() {
            val host = kept.getString("host", null) ?: return null
            return RelayServer(kept.getString("relay", null) ?: host, Address(host, kept.getInt("port", DEFAULT_PORT)), kept.getString("relay_id", null).orEmpty(),
                kept.getInt("viewer", 0).takeIf { it > 0 })
        }
        set(value) = kept.edit().apply {
            if (value == null) {
                listOf("host", "port", "relay", "relay_id", "viewer", "path", "live", "feeds", "feed_rev", "policy", "paging").forEach { remove(it) }
            } else {
                putString("host", value.address.host).putInt("port", value.address.port).putString("relay", value.name).putString("relay_id", value.id)
                putInt("viewer", value.viewer ?: 0)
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

    /** Whether a dedicated device was locked to the app and nobody has chosen to close it since (`Kiosk`). */
    var kiosk: Boolean
        get() = kept.getBoolean("kiosk", false)
        set(value) = kept.edit().putBoolean("kiosk", value).apply()

    /** Whether this device is a live display and not a signage screen. */
    var isLive: Boolean
        get() = kept.getBoolean("live", false)
        set(value) = kept.edit().putBoolean("live", value).apply()

    /** The feeds of a live display, as Relay writes them. */
    var feeds: String?
        get() = kept.getString("feeds", null)
        set(value) = kept.edit().putString("feeds", value).apply()

    /** The last choice made on Relay's Panels page that this device took. */
    var feedRev: Int
        get() = kept.getInt("feed_rev", 0)
        set(value) = kept.edit().putInt("feed_rev", value).apply()

    /** Relay's word on who may change a live display, kept so that a restart without Relay does not unlock it. */
    var policy: String?
        get() = kept.getString("policy", null)
        set(value) = kept.edit().putString("policy", value).apply()

    /** How large the words of a live display are; 1 is as made. */
    var scale: Double
        get() = kept.getFloat("scale", 1f).toDouble()
        set(value) = kept.edit().putFloat("scale", value.toFloat()).apply()

    /** Parent paging's secret and the certificate it is for. */
    var paging: PagingLink.Kept?
        get() = kept.getString("paging", null)?.let(Json::read)?.let { held ->
            held["key"].string?.let { PagingLink.Kept(it, held["certificate"].string, held["public_key"].string, held["paired"].isTrue) }
        }
        set(value) = kept.edit().putString("paging", value?.let {
            JSONObject().put("key", it.key).put("certificate", it.certificate).put("public_key", it.publicKey).put("paired", it.paired).toString()
        }).apply()
}

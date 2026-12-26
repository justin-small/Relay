package com.relay.signage

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Handler
import android.os.Looper
import android.util.Log

/**
 * Finds Relays on the network by the service they announce for caption panels (`native/relay-server/src/net/announce.rs`).
 * Its TXT entry `signage.screens` is the port screens are served on. Everything here runs on the main thread.
 */
class Finder(context: Context, private val found: (List<RelayServer>) -> Unit) {
    private val nsd = context.getSystemService(NsdManager::class.java)
    private val main = Handler(Looper.getMainLooper())
    private val relays = linkedMapOf<String, RelayServer>()
    private val waiting = ArrayDeque<NsdServiceInfo>()
    private var resolving = false
    private var listener: NsdManager.DiscoveryListener? = null

    fun start() {
        if (listener != null || nsd == null) return
        val mine = object : NsdManager.DiscoveryListener {
            // Each answer comes on a system thread and may arrive after stop().
            private fun ifCurrent(work: () -> Unit) = main.post { if (listener === this) work() }

            override fun onServiceFound(info: NsdServiceInfo) {
                ifCurrent {
                    waiting += info
                    resolveNext()
                }
            }

            override fun onServiceLost(info: NsdServiceInfo) {
                ifCurrent { if (relays.remove(info.serviceName) != null) tell() }
            }

            override fun onStartDiscoveryFailed(type: String, error: Int) {
                Log.w(TAG, "looking for Relay did not start: $error")
                ifCurrent { listener = null }
            }

            override fun onStopDiscoveryFailed(type: String, error: Int) = Unit
            override fun onDiscoveryStarted(type: String) = Unit
            override fun onDiscoveryStopped(type: String) = Unit
        }
        listener = mine
        nsd.discoverServices(SERVICE, NsdManager.PROTOCOL_DNS_SD, mine)
    }

    fun stop() {
        val mine = listener ?: return
        listener = null
        waiting.clear()
        relays.clear()
        resolving = false
        try {
            nsd?.stopServiceDiscovery(mine)
        } catch (_: IllegalArgumentException) {
            // It never got as far as starting.
        }
    }

    private fun tell() = found(relays.values.toList())

    /** One at a time: Android refuses a second question while one is open. */
    @Suppress("DEPRECATION") // its replacement needs Android 14
    private fun resolveNext() {
        if (resolving) return
        val info = waiting.removeFirstOrNull() ?: return
        val asked = listener
        resolving = true
        nsd?.resolveService(info, object : NsdManager.ResolveListener {
            override fun onResolveFailed(info: NsdServiceInfo, error: Int) = done(null)
            override fun onServiceResolved(info: NsdServiceInfo) = done(read(info))

            private fun done(relay: RelayServer?) {
                main.post {
                    if (listener !== asked) return@post
                    resolving = false
                    if (relay != null) {
                        relays[info.serviceName] = relay
                        tell()
                    }
                    resolveNext()
                }
            }
        })
    }

    @Suppress("DEPRECATION")
    private fun read(info: NsdServiceInfo): RelayServer? {
        val host = info.host?.hostAddress ?: return null
        fun said(key: String) = info.attributes[key]?.toString(Charsets.UTF_8).orEmpty()
        val port = said("signage.screens").toIntOrNull() ?: DEFAULT_PORT
        return RelayServer(said("name").ifEmpty { info.serviceName }, Address(host, port), said("id"), info.port.takeIf { it > 0 })
    }

    private companion object {
        const val TAG = "Finder"
        const val SERVICE = "_relay-captions._tcp"
    }
}

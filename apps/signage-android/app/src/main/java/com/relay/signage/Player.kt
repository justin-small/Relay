package com.relay.signage

import android.annotation.SuppressLint
import android.app.Activity
import android.graphics.Bitmap
import android.graphics.Color
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.ViewGroup
import android.webkit.ConsoleMessage
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.io.IOException
import java.util.concurrent.Executors
import java.util.concurrent.Future

/**
 * Shows a screen's own page from Relay in a WebView, so it plays exactly what a browser at that address would. What the page
 * asks Relay for is kept on the device as it passes, and answered from there while Relay is away.
 *
 * The WebView is given no bridge into the app: a playlist can hold any web page. With `keepsAll` off, uploaded files are played
 * from Relay and not kept.
 */
class Player(private val activity: Activity, private val cache: Cache, private val keepsAll: Boolean = true, private val failed: (Boolean) -> Unit) {
    val view = FrameLayout(activity).apply { setBackgroundColor(Color.BLACK) }
    private val main = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor()
    private var syncing: Future<*>? = null
    private var synced: Source.Screen? = null
    private var syncedAt = 0L
    private var web: WebView? = null

    /** The page to show; read by the WebView's own threads too. */
    @Volatile
    private var showing: Source? = null

    /** A page asks for several things in a row. When Relay misses one, the rest are not waited for as well. */
    @Volatile
    private var awayUntil = 0L

    private sealed interface Source {
        val url: String

        data class Screen(val address: Address, val path: String) : Source {
            override val url get() = address.base + path
        }

        data object Demo : Source {
            override val url = "https://demo.signage.invalid/index.html"
        }
    }

    fun show(address: Address, path: String) = open(Source.Screen(address, path))

    fun showDemo() = open(Source.Demo)

    private fun open(source: Source) {
        if (source == showing && web != null) return
        showing = source
        build()
        sync()
    }

    /** Someone may press a board's buttons. A playlist has nothing to press, and a web page in it must not be steered. */
    val takesInput: Boolean get() = web?.url?.let { Uri.parse(it).path }?.startsWith("/board/") == true

    fun stop() {
        showing = null
        main.removeCallbacksAndMessages(null)
        syncing?.cancel(true)
        drop()
    }

    fun close() {
        stop()
        worker.shutdownNow()
    }

    fun pause() {
        web?.onPause()
    }

    fun resume() {
        web?.onResume()
    }

    private fun drop() {
        val old = web ?: return
        web = null
        view.removeView(old)
        old.destroy()
    }

    @SuppressLint("SetJavaScriptEnabled") // the player is a script
    private fun build() {
        val source = showing ?: return
        main.removeCallbacksAndMessages(null)
        drop()
        val fresh = WebView(activity)
        fresh.setBackgroundColor(Color.BLACK)
        fresh.isVerticalScrollBarEnabled = false
        fresh.isHorizontalScrollBarEnabled = false
        fresh.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            mediaPlaybackRequiresUserGesture = false
            cacheMode = WebSettings.LOAD_DEFAULT
            allowFileAccess = false
            allowContentAccess = false
            // A page from the web may be HTTPS inside Relay's HTTP one, never the other way round.
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            setSupportMultipleWindows(false)
        }
        fresh.webViewClient = Client()
        fresh.webChromeClient = object : WebChromeClient() {
            // Android draws a grey play button until a video's first frame otherwise.
            override fun getDefaultVideoPoster(): Bitmap = Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888)

            // A frame that its site refuses is no onReceivedError: only the console tells, from the error page itself for
            // X-Frame-Options and from nowhere for frame-ancestors. Neither names the frame's whole address.
            override fun onConsoleMessage(message: ConsoleMessage): Boolean {
                val said = message.message()
                val ancestors = "frame-ancestors" in said && (said.startsWith("Refused to frame '") || said.startsWith("Framing '"))
                if (ancestors || message.sourceId().orEmpty().startsWith("chrome-error:")) frameFailed(fresh, null)
                return false
            }
        }
        view.addView(fresh, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        web = fresh
        fresh.loadUrl(source.url)
    }

    /**
     * Something in the page did not load, and a frame then shows Android's own error page. Only the player's script knows whether it is
     * an item's frame. Without an address, it is some frame that was refused.
     */
    private fun frameFailed(view: WebView, url: String?) {
        val said = url?.let { JSONObject.quote(it) } ?: "null"
        if (view === web) view.evaluateJavascript("window.signageFrameFailed && signageFrameFailed($said)", null)
    }

    private inner class Client : WebViewClient() {
        private var broken = false

        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            if (!request.isForMainFrame) return false
            // The player and a board send each other to another port of the same Relay. Nothing goes anywhere else.
            val screen = showing as? Source.Screen ?: return true
            return Uri.parse(screen.address.base).host != request.url.host
        }

        override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? = try {
            when (val source = showing) {
                is Source.Screen -> fromRelay(source, request)
                Source.Demo -> fromAssets(request.url)
                null -> null
            }
        } catch (e: IOException) {
            Log.w(TAG, "answering ${request.url.path} failed", e)
            null
        }

        override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
            broken = false
        }

        override fun onPageFinished(view: WebView, url: String) {
            if (view === web && !broken) failed(false)
        }

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
            if (!request.isForMainFrame) frameFailed(view, request.url.toString())
            pageFailed(view, request)
        }

        override fun onReceivedHttpError(view: WebView, request: WebResourceRequest, response: WebResourceResponse) = pageFailed(view, request)

        private fun pageFailed(view: WebView, request: WebResourceRequest) {
            if (!request.isForMainFrame || view !== web || broken) return
            broken = true
            failed(true)
            main.postDelayed({ if (view === web) build() }, RETRY_MS)
        }

        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            Log.w(TAG, "the page's process ended (crashed: ${detail.didCrash()}); opening it again")
            if (view === web) {
                drop()
                main.postDelayed({ if (web == null) build() }, CRASH_MS)
            }
            return true
        }
    }

    // ---------------------------------------------------------------- answers for the page, on the WebView's threads
    private fun fromRelay(screen: Source.Screen, request: WebResourceRequest): WebResourceResponse? {
        val url = request.url
        if (request.method != "GET" || "${url.scheme}://${url.encodedAuthority}" != screen.address.base) return null
        val path = url.path ?: return null
        return when {
            path.startsWith(MEDIA) -> cache.media(path.removePrefix(MEDIA))?.let { file ->
                partial(file, request.requestHeaders.entries.firstOrNull { it.key.equals("range", true) }?.value)
            }
            path == screen.path || path == SCRIPT || path.startsWith(STATE) -> through(screen, url, path)
            else -> null
        }
    }

    /** From Relay, kept as it passes; what was kept when Relay does not answer. */
    private fun through(screen: Source.Screen, url: Uri, path: String): WebResourceResponse? {
        val waited = SystemClock.elapsedRealtime() < awayUntil && cache.load(path) != null
        val fresh = try {
            if (waited) null else Http.get(url.toString()).takeIf { it.status == 200 }?.also { keep(path, it) }
        } catch (_: IOException) {
            awayUntil = SystemClock.elapsedRealtime() + AWAY_MS
            null
        }
        if (fresh != null) return answer(fresh.type, fresh.policy, fresh.body)
        // Relay says itself that the screen is gone; the hello decides what to show instead.
        val kept = cache.load(path) ?: return null
        Log.i(TAG, "playing $path of ${screen.address.host} from this device")
        val body = kept.savedAhead?.let { stateNow(kept.body.toString(Charsets.UTF_8), it, System.currentTimeMillis()).toByteArray() } ?: kept.body
        return answer(kept.type, kept.policy, body)
    }

    /** Written only when it changed: a TV's storage wears out, and this is asked for all day. */
    private fun keep(path: String, reply: Reply) {
        val before = cache.load(path)
        if (!path.startsWith(STATE)) {
            if (before == null || before.policy != reply.policy || !before.body.contentEquals(reply.body)) cache.save(path, reply.type, reply.policy, reply.body)
            return
        }
        val ahead = clockAhead(reply.text, System.currentTimeMillis())
        if (before == null || !sameState(before.body.toString(Charsets.UTF_8), before.savedAhead, reply.text, ahead)) {
            cache.save(path, reply.type, reply.policy, reply.body, ahead)
        }
    }

    private fun answer(type: String, policy: String?, body: ByteArray): WebResourceResponse {
        val headers = mutableMapOf("Cache-Control" to "no-store")
        policy?.let { headers["Content-Security-Policy"] = it }
        return WebResourceResponse(type.substringBefore(';').trim().ifEmpty { "text/plain" }, "utf-8", 200, "OK", headers, ByteArrayInputStream(body))
    }

    private fun partial(file: java.io.File, range: String?): WebResourceResponse {
        val size = file.length()
        val part = readRange(range, size)
        val send = part ?: (0..<size)
        val headers = mutableMapOf("Accept-Ranges" to "bytes", "Content-Length" to (send.last - send.first + 1).toString(), "Cache-Control" to "no-store")
        if (part != null) headers["Content-Range"] = "bytes ${part.first}-${part.last}/$size"
        val type = when (file.extension) {
            "jpg" -> "image/jpeg"
            "mp4" -> "video/mp4"
            "webm" -> "video/webm"
            else -> "image/${file.extension}"
        }
        return WebResourceResponse(type, null, if (part == null) 200 else 206, if (part == null) "OK" else "Partial Content", headers, PartOfFile(file, send))
    }

    private fun fromAssets(url: Uri): WebResourceResponse? {
        if (url.host != Uri.parse(Source.Demo.url).host) return null
        val name = url.lastPathSegment ?: return null
        val type = when (name.substringAfterLast('.')) {
            "html" -> "text/html"
            "js" -> "text/javascript"
            "svg" -> "image/svg+xml"
            else -> return null
        }
        return WebResourceResponse(type, "utf-8", activity.assets.open("demo/$name"))
    }

    // ---------------------------------------------------------------- keeping up with Relay
    /** Fetch what the screen plays, so it is all here before Relay goes away, and open the page again when Relay has a newer one. */
    fun sync() {
        val screen = showing as? Source.Screen ?: return
        val now = SystemClock.elapsedRealtime()
        if (syncing?.isDone == false || (screen == synced && now - syncedAt < SYNC_MS)) return
        synced = screen
        syncedAt = now
        syncing = worker.submit {
            try {
                val slug = screen.path.substringAfterLast('/')
                val state = Http.get("${screen.address.base}$STATE$slug").takeIf { it.status == 200 } ?: return@submit
                keep("$STATE$slug", state)
                val before = cache.load(screen.path)?.body
                val page = Http.get(screen.url).takeIf { it.status == 200 }
                if (page != null && before != null && !before.contentEquals(page.body)) {
                    keep(screen.path, page)
                    main.post { if (showing == screen) build() }
                }
                if (keepsAll) cache.fetch(screen.address.base, mediaIn(state.text)) { showing != screen || Thread.currentThread().isInterrupted }
            } catch (e: IOException) {
                Log.i(TAG, "not kept up to date this time: ${e.message}")
            }
        }
    }

    private companion object {
        const val TAG = "Player"
        const val MEDIA = "/signage/_/media/"
        const val STATE = "/signage/_/state/"
        const val SCRIPT = "/signage/_/player.js"
        const val AWAY_MS = 10_000L
        const val SYNC_MS = 60_000L
        const val RETRY_MS = 5_000L
        const val CRASH_MS = 1_000L    }
}

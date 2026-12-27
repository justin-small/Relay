package com.relay.signage

import android.annotation.SuppressLint
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.TextView
import android.widget.Toast
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.util.concurrent.Executors

/** The whole app: choose a Relay, show a code until someone adds the device there, then play the screen it is given. */
class MainActivity : Activity() {
    private lateinit var settings: Settings
    private lateinit var cache: Cache
    private lateinit var player: Player
    private lateinit var stage: FrameLayout
    private val main = Handler(Looper.getMainLooper())
    private val asking = Executors.newSingleThreadExecutor()

    /** The page over the player, if there is one, and what it says, so the same words are not drawn twice. */
    private var card: Card? = null
    private var cardIs: Any? = null
    private var demo = false
    private var started = false

    /** Set while this device is a live display and not a signage screen. Its view is there only while the app is on screen. */
    private var live: Live? = null
    private var liveView: LiveView? = null

    /** Raised whenever this device goes to another Relay: an answer to an older question is dropped. */
    private var round = 0
    private var misses = 0
    private var finder: Finder? = null
    private val sayHello = Runnable { hello() }

    private val isTv by lazy {
        packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK) || packageManager.hasSystemFeature("amazon.hardware.fire_tv")
    }

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        if (Build.VERSION.SDK_INT >= 28) {
            window.attributes = window.attributes.apply { layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES }
        }
        settings = Settings(this)
        cache = Cache(File(filesDir, "screen"))
        player = Player(this, cache, failed = ::playerFailed)
        stage = FrameLayout(this)
        stage.addView(player.view)
        setContentView(stage)
        begin()
    }

    override fun onStart() {
        super.onStart()
        started = true
        player.resume()
        startLive()
        if (settings.relay != null && !demo) hello()
        if (cardIs == FIND) look()
    }

    override fun onResume() {
        super.onResume()
        Kiosk.lock(this)
        // Back from the settings page that allows starting at power-on.
        if (cardIs == MENU) menu()
    }

    override fun onStop() {
        started = false
        main.removeCallbacks(sayHello)
        finder?.stop()
        finder = null
        player.pause()
        stopLive()
        super.onStop()
    }

    override fun onDestroy() {
        main.removeCallbacksAndMessages(null)
        asking.shutdownNow()
        player.close()
        dropLive()
        super.onDestroy()
    }

    override fun onWindowFocusChanged(focused: Boolean) {
        super.onWindowFocusChanged(focused)
        if (focused) fullScreen()
    }

    @Suppress("DEPRECATION") // the way to do it before Android 11
    private fun fullScreen() {
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false)
            window.insetsController?.apply {
                systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                hide(WindowInsets.Type.systemBars())
            }
        } else {
            window.decorView.systemUiVisibility = View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY or View.SYSTEM_UI_FLAG_FULLSCREEN or
                View.SYSTEM_UI_FLAG_HIDE_NAVIGATION or View.SYSTEM_UI_FLAG_LAYOUT_STABLE or
                View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN or View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
        }
    }

    /** Where the app is at a start: at its screen at once, with or without Relay, or at the first thing still to do. */
    private fun begin() {
        val relay = settings.relay
        val path = settings.path
        when {
            relay == null -> find()
            settings.isLive -> showLive(relay)
            path == null -> say(relay.address, R.string.connecting_title, getString(R.string.connecting_to, relay.name))
            else -> {
                hideCard()
                player.show(relay.address, path)
            }
        }
    }

    // ---------------------------------------------------------------- a live display
    private fun useLive() {
        round++
        main.removeCallbacks(sayHello)
        settings.isLive = true
        settings.path = null
        begin()
    }

    private fun endLive() {
        dropLive()
        settings.isLive = false
        // Out of the menu, which nothing else is shown over.
        hideCard()
        begin()
        hello()
    }

    private fun showLive(relay: RelayServer) {
        hideCard()
        player.stop()
        if (live?.relay?.address == relay.address) return
        dropLive()
        live = Live(this, settings, relay, deviceName(), about()) { lookForMoved(relay) }
        if (started) startLive()
    }

    private fun startLive() {
        val now = live ?: return
        if (liveView != null) return
        now.start()
        val view = LiveView(this, now, isTv, ::openMenu)
        // Under a card, if there is one.
        stage.addView(view, stage.indexOfChild(player.view) + 1)
        liveView = view
        if (card != null) view.visibility = View.INVISIBLE
    }

    private fun stopLive() {
        liveView?.let(stage::removeView)
        liveView = null
        live?.stop()
    }

    private fun dropLive() {
        stopLive()
        live?.close()
        live = null
    }

    // ---------------------------------------------------------------- pages
    private fun showCard(what: Any, fill: Card.() -> View?) {
        hideCard()
        val fresh = Card(this)
        val first = fresh.fill()
        stage.addView(fresh)
        // It goes on under the card, out of the remote's reach.
        liveView?.visibility = View.INVISIBLE
        card = fresh
        cardIs = what
        first?.requestFocus()
    }

    private fun hideCard() {
        val old = card ?: return
        // The keyboard would stay up with nothing to type into.
        if (currentFocus is EditText) getSystemService(InputMethodManager::class.java)?.hideSoftInputFromWindow(old.windowToken, 0)
        stage.removeView(old)
        card = null
        cardIs = null
        liveView?.let {
            it.visibility = View.VISIBLE
            if (isTv) it.focusFirst()
        }
        // Before Android 11 the keyboard brings the system bars back, and they stay once it has gone.
        main.postDelayed(::fullScreen, KEYBOARD_GONE_MS)
    }

    private fun find() {
        player.stop()
        list(emptyList())
        if (started) look()
    }

    private fun list(relays: List<RelayServer>) {
        // The list grows while someone moves through it: stay on the button they are on. The first Relay found is picked.
        val on = (currentFocus as? Button)?.text?.takeIf { cardIs == FIND && relays.size > 1 }
        showCard(FIND) {
            title(getString(R.string.find_title))
            note(getString(if (relays.isEmpty()) R.string.find_looking else R.string.find_help))
            if (relays.isEmpty()) note(getString(R.string.find_help))
            val all = relays.map { relay -> button("${relay.name}   ${relay.address.host}") { connect(relay) } } +
                button(getString(R.string.find_type)) { address() } +
                button(getString(R.string.find_demo)) { startDemo() }
            all.firstOrNull { it.text == on } ?: all.first()
        }
    }

    private fun look() {
        finder?.stop()
        finder = Finder(this) { relays -> if (cardIs == FIND) list(relays) }.also { it.start() }
    }

    private fun address() = showCard(ADDRESS) {
        title(getString(R.string.address_title))
        note(getString(R.string.address_help))
        val problem: TextView
        lateinit var go: () -> Unit
        val typed = field(getString(R.string.address_hint), digits = false, max = 300) { go() }
        problem = note("").apply { visibility = View.GONE }
        go = {
            val address = readAddress(typed.text.toString())
            if (address == null) {
                problem.setText(R.string.address_bad)
                problem.visibility = View.VISIBLE
            } else {
                connect(RelayServer(address.host, address, ""))
            }
        }
        button(getString(R.string.connect)) { go() }
        button(getString(R.string.back)) { find() }
        typed
    }

    private fun startDemo() {
        demo = true
        finder?.stop()
        finder = null
        hideCard()
        player.showDemo()
        hint()
    }

    private fun connect(relay: RelayServer) {
        finder?.stop()
        finder = null
        round++
        misses = 0
        settings.relay = relay
        begin()
        hello()
    }

    private fun leaveRelay() {
        round++
        demo = false
        main.removeCallbacks(sayHello)
        dropLive()
        settings.relay = null
        player.stop()
        cache.clear()
        livePages(this).clear()
        find()
    }

    /** Words over the player about how things stand with Relay. `state` names them: the same ones are left as they are. */
    private fun say(state: Any, title: Int, note: String, code: String? = null) {
        if (cardIs == state || menuOpen) return
        showCard(state) {
            title(getString(title))
            if (code != null) code(spaced(code))
            note(note)
            note(getString(R.string.live_offer))
            val first = button(getString(R.string.live_use)) { useLive() }
            button(getString(R.string.other_relay)) { leaveRelay() }
            first
        }
    }

    // ---------------------------------------------------------------- Relay
    /** Ask Relay what this device shows, now and every few seconds. */
    private fun hello() {
        main.removeCallbacks(sayHello)
        val relay = settings.relay ?: return
        if (demo || !started || settings.isLive) return
        val asked = round
        val about = about()
        asking.execute {
            val said = try {
                Http.post("${relay.address.base}/signage/_/device", about).let { readHello(it.status, it.text) }
            } catch (_: IOException) {
                Hello.Unreachable
            }
            main.post {
                if (asked != round || !started) return@post
                answered(relay, said)
                main.postDelayed(sayHello, if (settings.path == null) WAITING_MS else PLAYING_MS)
            }
        }
    }

    private fun answered(relay: RelayServer, said: Hello) {
        misses = if (said == Hello.Unreachable) misses + 1 else 0
        if (misses == 0) {
            if (cardIs != FIND) finder?.stop().also { finder = null }
        } else if (misses >= LOOK_AFTER) {
            lookForMoved(relay)
        }
        when (said) {
            is Hello.Waiting -> {
                // Relay does not know this device, or forgot it: whatever it showed is no longer its to show.
                forgetScreen()
                say(said, R.string.code_title, getString(R.string.code_help), said.code)
            }
            is Hello.Paired -> if (said.path == null) {
                forgetScreen()
                say(said, R.string.unassigned_title, getString(R.string.unassigned_help, said.name))
            } else {
                val first = settings.path == null
                settings.path = said.path
                if (!menuOpen && cardIs != PLAYER_FAILED) hideCard()
                player.show(relay.address, said.path)
                player.sync()
                if (first) hint()
            }
            // A screen that has something to play plays it, whatever is wrong with Relay.
            Hello.Unreachable -> if (settings.path == null) say(said, R.string.unreachable_title, getString(R.string.unreachable_help, relay.name))
            Hello.NoSignage -> if (settings.path == null) say(said, R.string.off_title, getString(R.string.off_help, relay.name))
            Hello.WrongName -> if (settings.path == null) say(said, R.string.off_title, getString(R.string.name_help, relay.address.host))
            Hello.Busy -> if (settings.path == null) say(said, R.string.connecting_title, getString(R.string.busy_help, relay.name))
        }
    }

    private fun forgetScreen() {
        if (settings.path == null) return
        settings.path = null
        player.stop()
    }

    /** Relay's computer may have been given another address: look for the same install elsewhere. */
    private fun lookForMoved(relay: RelayServer) {
        if (relay.id.isEmpty() || finder != null) return
        finder = Finder(this) { relays ->
            val moved = relays.firstOrNull { it.id == relay.id && it.address != relay.address }
            if (live?.link == Live.Link.OPEN) {
                // It answers again where it was.
                finder?.stop()
                finder = null
            } else if (moved != null && settings.relay?.id == relay.id) {
                connect(moved)
            }
        }.also { it.start() }
    }

    /** What Relay is told about this device. */
    private fun about() = JSONObject().put("key", settings.key).put("name", deviceName()).put("model", "${Build.MANUFACTURER} ${Build.MODEL}")
        .put("platform", (if (isTv) "Android TV " else "Android ") + Build.VERSION.RELEASE).put("version", BuildConfig.VERSION_NAME)

    private fun playerFailed(failing: Boolean) {
        if (menuOpen || demo) return
        if (!failing) {
            if (cardIs == PLAYER_FAILED) hideCard()
            return
        }
        val name = settings.relay?.name ?: return
        say(PLAYER_FAILED, R.string.unreachable_title, getString(R.string.unreachable_help, name))
    }

    private fun deviceName(): String =
        android.provider.Settings.Global.getString(contentResolver, android.provider.Settings.Global.DEVICE_NAME)?.takeIf { it.isNotBlank() } ?: Build.MODEL

    // ---------------------------------------------------------------- the menu
    private val menuOpen get() = cardIs == MENU || cardIs == PIN
    private val playing get() = card == null

    private fun hint() = Toast.makeText(this, if (isTv) R.string.menu_hint_tv else R.string.menu_hint_touch, Toast.LENGTH_LONG).show()

    private fun openMenu() {
        if (menuOpen) return
        // Whoever may not change a live display may not leave it either.
        live?.takeIf { it.isLocked }?.let {
            it.isChoosing = true
            return
        }
        if (settings.pin == null) menu() else askPin()
    }

    private fun closeMenu() {
        hideCard()
        if (demo) return
        // Whatever Relay said while the menu was up is asked again.
        begin()
        hello()
    }

    private fun menu(): Unit = showCard(MENU) {
        title(getString(R.string.menu_title))
        val relay = settings.relay
        note(when {
            demo -> getString(R.string.menu_about_demo, BuildConfig.VERSION_NAME)
            relay == null -> getString(R.string.menu_about_none, BuildConfig.VERSION_NAME)
            else -> getString(R.string.menu_about, relay.name, BuildConfig.VERSION_NAME)
        })
        val first = button(getString(R.string.menu_resume)) { closeMenu() }
        if (demo) {
            button(getString(R.string.menu_end_demo)) { leaveRelay() }
        } else {
            val on = settings.startAtPowerOn && Kiosk.mayStartItself(this@MainActivity)
            button(getString(if (on) R.string.menu_start_on else R.string.menu_start_off)) { startAtPowerOn(!on) }
            if (settings.pin == null) {
                button(getString(R.string.menu_pin_set)) { choosePin() }
            } else {
                button(getString(R.string.menu_pin_clear)) {
                    settings.pin = null
                    menu()
                }
            }
            if (relay != null) {
                if (settings.isLive) button(getString(R.string.live_end)) { endLive() } else button(getString(R.string.live_use)) { useLive() }
                button(getString(R.string.other_relay)) { leaveRelay() }
            }
        }
        button(getString(R.string.menu_close)) {
            Kiosk.unlock(this@MainActivity)
            finishAndRemoveTask()
        }
        first
    }

    private fun startAtPowerOn(on: Boolean) {
        settings.startAtPowerOn = on
        menu()
        if (!on || Kiosk.mayStartItself(this)) return
        val page = Intent(android.provider.Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.fromParts("package", packageName, null))
        val words = try {
            startActivity(page)
            R.string.start_allow
        } catch (_: ActivityNotFoundException) {
            R.string.start_no_settings
        }
        Toast.makeText(this, words, Toast.LENGTH_LONG).show()
    }

    private var wrong = 0
    private var waitUntil = 0L

    private fun askPin(): Unit = pinCard(R.string.pin_title, null, { closeMenu() }) { typed ->
        val now = SystemClock.elapsedRealtime()
        when {
            now < waitUntil -> R.string.pin_wait
            typed == settings.pin -> {
                wrong = 0
                menu()
                null
            }
            else -> {
                wrong++
                if (wrong % PIN_TRIES == 0) waitUntil = now + PIN_WAIT_MS
                R.string.pin_wrong
            }
        }
    }

    private fun choosePin(): Unit = pinCard(R.string.pin_new_title, R.string.pin_new_help, { menu() }) { typed ->
        if (isPin(typed)) {
            settings.pin = typed
            menu()
            null
        } else {
            R.string.pin_short
        }
    }

    /** A page asking for digits. `check` answers with what is wrong with them, or has shown another page. */
    private fun pinCard(title: Int, help: Int?, back: () -> Unit, check: (String) -> Int?) = showCard(PIN) {
        title(getString(title))
        help?.let { note(getString(it)) }
        lateinit var go: () -> Unit
        val typed = field("", digits = true, max = 8) { go() }
        typed.contentDescription = getString(title)
        val problem = note("").apply { visibility = View.GONE }
        go = {
            check(typed.text.toString())?.let {
                typed.setText("")
                problem.setText(it)
                problem.visibility = View.VISIBLE
            }
        }
        button(getString(R.string.ok)) { go() }
        button(getString(R.string.back)) { back() }
        typed
    }

    // ---------------------------------------------------------------- keys and touches
    private var held = false
    private val holdDone = Runnable {
        held = true
        if (passing) {
            // The finger was for the corner, not for what is under it.
            val now = SystemClock.uptimeMillis()
            val cancel = MotionEvent.obtain(now, now, MotionEvent.ACTION_CANCEL, 0f, 0f, 0)
            super.dispatchTouchEvent(cancel)
            cancel.recycle()
        }
        openMenu()
    }

    /** A finger went down on something that takes touches itself: a live display, or a page such as the one with the code. */
    private var passing = false

    @SuppressLint("GestureBackNavigation") // the manifest keeps Back a key, so that holding it can open the menu
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        val back = event.keyCode == KeyEvent.KEYCODE_BACK
        val shown = liveView
        if (playing) {
            if (shown != null) {
                live?.touched()
                if (event.keyCode == KeyEvent.KEYCODE_MENU || event.keyCode == KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE) {
                    if (event.action == KeyEvent.ACTION_UP) live?.isChoosing = true
                    return true
                }
                if (!back) return super.dispatchKeyEvent(event)
            }
            if (event.keyCode == KeyEvent.KEYCODE_MENU) {
                if (event.action == KeyEvent.ACTION_UP) openMenu()
                return true
            }
            if (!back) return if (player.takesInput) super.dispatchKeyEvent(event) else event.keyCode !in PASSED_ON || super.dispatchKeyEvent(event)
            if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0) {
                held = false
                main.postDelayed(holdDone, HOLD_MS)
            } else if (event.action == KeyEvent.ACTION_UP) {
                main.removeCallbacks(holdDone)
                if (!held) shown?.back() ?: hint()
                held = false
            }
            return true
        }
        if (back) {
            // The release of the press that opened the menu is not a press on the menu.
            if (event.action == KeyEvent.ACTION_UP && !held) goBack()
            if (event.action == KeyEvent.ACTION_UP) held = false
            return true
        }
        return super.dispatchKeyEvent(event)
    }

    private fun goBack() {
        when (cardIs) {
            ADDRESS -> find()
            MENU, PIN -> closeMenu()
            // A kiosk is left only from the menu, which may ask for its PIN.
            else -> if (Kiosk.isLocked(this)) openMenu() else moveTaskToBack(true)
        }
    }

    private var touchHeld = false

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        val corner = CORNER_DP * resources.displayMetrics.density
        val inside = event.x < corner && event.y < corner
        if (passing || (!touchHeld && !menuOpen && (!playing || liveView != null))) return passOn(event, inside)
        if (!playing && !touchHeld) return super.dispatchTouchEvent(event)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> if (inside) {
                touchHeld = true
                main.postDelayed(holdDone, HOLD_MS)
            } else if (!player.takesInput) {
                hint()
            }
            MotionEvent.ACTION_MOVE -> if (!inside) main.removeCallbacks(holdDone)
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                main.removeCallbacks(holdDone)
                if (touchHeld) {
                    touchHeld = false
                    held = false
                    return true
                }
            }
        }
        return touchHeld || !player.takesInput || super.dispatchTouchEvent(event)
    }

    /** Every touch reaches what is shown, until one has held the corner long enough to open the menu. */
    private fun passOn(event: MotionEvent, inside: Boolean): Boolean {
        val over = event.actionMasked == MotionEvent.ACTION_UP || event.actionMasked == MotionEvent.ACTION_CANCEL
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            passing = true
            held = false
            if (inside) main.postDelayed(holdDone, HOLD_MS)
        } else if (over || !inside) {
            main.removeCallbacks(holdDone)
        }
        val taken = held || super.dispatchTouchEvent(event)
        if (over) {
            passing = false
            held = false
        }
        return taken
    }

    private companion object {
        const val FIND = "find"
        const val ADDRESS = "address"
        const val MENU = "menu"
        const val PIN = "pin"
        const val PLAYER_FAILED = "player failed"
        const val WAITING_MS = 3_000L
        const val PLAYING_MS = 10_000L
        /** Hellos missed in a row before looking for Relay at another address. */
        const val LOOK_AFTER = 3
        const val HOLD_MS = 1_500L
        const val KEYBOARD_GONE_MS = 400L
        const val CORNER_DP = 96
        const val PIN_TRIES = 5
        const val PIN_WAIT_MS = 30_000L
        /** The device's own buttons still do what they say. */
        val PASSED_ON = setOf(
            KeyEvent.KEYCODE_VOLUME_UP, KeyEvent.KEYCODE_VOLUME_DOWN, KeyEvent.KEYCODE_VOLUME_MUTE,
            KeyEvent.KEYCODE_POWER, KeyEvent.KEYCODE_SLEEP, KeyEvent.KEYCODE_TV_INPUT,
        )
    }
}

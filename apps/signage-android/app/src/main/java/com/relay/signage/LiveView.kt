package com.relay.signage

import android.animation.ValueAnimator
import android.annotation.SuppressLint
import android.app.Activity
import android.app.AlertDialog
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.StateListDrawable
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.text.TextUtils
import android.util.TypedValue.COMPLEX_UNIT_PX
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.CheckBox
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.webkit.WebView
import android.widget.TextView
import java.io.File
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt

private fun rgb(hex: Int) = hex or (0xFF shl 24)

/** As words on a dark ground. */
private val Tone.ink get() = rgb(when (this) {
    Tone.PLAIN -> 0xFAFAFA
    Tone.QUIET -> 0xA1A1AA
    Tone.GOOD -> 0x4ADE80
    Tone.WARN -> 0xF5B342
    Tone.BAD -> 0xF87171
    Tone.INFO -> 0x93C5FD
})

/** As a ground under white words. */
private val Tone.ground get() = rgb(when (this) {
    Tone.PLAIN -> 0x09090B
    Tone.QUIET, Tone.INFO -> 0x3F3F46
    Tone.GOOD -> 0x15803D
    Tone.WARN -> 0x92400E
    Tone.BAD -> 0xC81E1E
})

private val GROUND = Tone.PLAIN.ground
private val PANEL = rgb(0x18181B)
private val EDGE = rgb(0x3F3F46)
private val MAIN = Tone.GOOD.ink
private val WORDS = Tone.PLAIN.ink

/** Whether black words are easier to read on it than white ones. */
private fun isLight(rgb: Int): Boolean {
    fun part(shift: Int) = ((rgb shr shift and 0xFF) / 255.0).pow(2.2)
    return 0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0) > 0.18
}

/** Sizes in pixels, all made from one: the size of plain words, larger where someone made them so. */
private class Sizes(context: Context, val isTv: Boolean) {
    private val metrics = context.resources.displayMetrics
    private val font = context.resources.configuration.fontScale
    val basis = (if (isTv) 15f else 17f) * metrics.density
    var scale = 1.0

    fun text(times: Double) = (basis * times * scale).toFloat() * font
    fun gap(times: Double) = (basis * times).roundToInt()
    fun dp(n: Int) = (n * metrics.density).roundToInt()

    /** A rounded ground whose edge says whether it is lit, and whether the remote is on it. */
    fun ground(fill: Int, lit: Boolean = false, edge: Boolean = true): Drawable {
        fun shape(color: Int, line: Int, width: Int) = GradientDrawable().apply {
            setColor(color)
            cornerRadius = dp(8).toFloat()
            if (width > 0) setStroke(width, line)
        }
        return StateListDrawable().apply {
            addState(intArrayOf(android.R.attr.state_focused), shape(fill, MAIN, dp(4)))
            addState(intArrayOf(android.R.attr.state_pressed), shape(EDGE, WORDS, dp(1)))
            addState(intArrayOf(), if (lit) shape(fill, WORDS, dp(2)) else shape(fill, EDGE, if (edge) dp(1) else 0))
        }
    }
}

private fun words(context: Context, bold: Boolean = false) = TextView(context).apply {
    setTextColor(WORDS)
    includeFontPadding = false
    if (bold) typeface = Typeface.DEFAULT_BOLD
}

/** Nothing is drawn again for words that are there already. */
private fun TextView.say(now: String, color: Int, size: Float) {
    if (text.toString() != now) text = now
    if (currentTextColor != color) setTextColor(color)
    if (textSize != size) setTextSize(COMPLEX_UNIT_PX, size)
    visibility = if (now.isEmpty()) View.GONE else View.VISIBLE
}

/** Everything a live display shows: its feeds, what is chosen, and what Relay has to say over them. */
@SuppressLint("ViewConstructor") // made here only, never from a layout file
class LiveView(private val activity: Activity, private val live: Live, private val isTv: Boolean, private val openMenu: () -> Unit) : FrameLayout(activity) {
    private val main = Handler(Looper.getMainLooper())
    private val sizes = Sizes(activity, isTv)
    private val tiles = Tiles(activity, sizes)
    private val scroll = object : ScrollView(activity) {
        override fun onMeasure(width: Int, height: Int) {
            tiles.room = MeasureSpec.getSize(height) - paddingTop - paddingBottom
            super.onMeasure(width, height)
        }
    }
    private val shown = linkedMapOf<String, Tile>()
    private val bar = LinearLayout(activity)
    private val barWords = words(activity)
    private var barUntil = 0.0
    private val notices = LinearLayout(activity)
    private var picker: Picker? = null

    /** The one feed that has the whole screen. */
    private var only: String? = null
    private var drawing = false

    /** Clocks and countdowns move between Relay's messages. */
    private val beat = object : Runnable {
        override fun run() {
            draw()
            main.postDelayed(this, 500)
        }
    }

    init {
        setBackgroundColor(Color.BLACK)
        scroll.isFocusable = false
        scroll.addView(tiles, LayoutParams(MATCH_PARENT, WRAP_CONTENT))
        addView(scroll, LayoutParams(MATCH_PARENT, MATCH_PARENT))
        makeBar()
        notices.orientation = LinearLayout.VERTICAL
        addView(notices, LayoutParams(MATCH_PARENT, WRAP_CONTENT, Gravity.TOP))
        // A TV may cut off its edges.
        if (isTv) inset(sizes.dp(32), sizes.dp(18), sizes.dp(32), sizes.dp(18))
        if (!isTv && Build.VERSION.SDK_INT >= 28) {
            setOnApplyWindowInsetsListener { _, insets ->
                insets.displayCutout.let { inset(it?.safeInsetLeft ?: 0, it?.safeInsetTop ?: 0, it?.safeInsetRight ?: 0, it?.safeInsetBottom ?: 0) }
                insets
            }
        }
        live.changed = ::drawSoon
    }

    private fun inset(left: Int, top: Int, right: Int, bottom: Int) {
        scroll.setPadding(left, top, right, bottom)
        notices.setPadding(left + sizes.dp(8), top, right + sizes.dp(8), 0)
        (bar.layoutParams as LayoutParams).setMargins(left + sizes.dp(8), 0, right + sizes.dp(8), bottom + sizes.dp(8))
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        requestApplyInsets()
        showBar()
        beat.run()
        if (isTv) focusFirst()
    }

    override fun onDetachedFromWindow() {
        main.removeCallbacksAndMessages(null)
        drawing = false
        shown.values.forEach(Tile::close)
        shown.clear()
        tiles.removeAllViews()
        super.onDetachedFromWindow()
    }

    /** Puts the remote on something, if it is on nothing. */
    fun focusFirst() = post { if (findFocus() == null) (picker?.first ?: tiles).requestFocus() }

    /** Several things may change at once: they are drawn once. */
    private fun drawSoon() {
        if (drawing || !isAttachedToWindow) return
        drawing = true
        main.post {
            drawing = false
            draw()
        }
    }

    private fun draw() {
        sizes.scale = live.scale
        choose()
        drawTiles()
        barWords.say(linkWords(), WORDS, sizes.basis * 0.8f)
        val now = clockNow()
        val reading = context.getSystemService(AccessibilityManager::class.java)?.isTouchExplorationEnabled == true
        bar.visibility = if (!isTv && picker == null && (now < barUntil || reading)) VISIBLE else GONE
        drawNotices(now)
    }

    private fun linkWords() = when (live.link) {
        Live.Link.OPEN -> if (live.name.isEmpty()) context.getString(R.string.live_open, live.relay.name) else context.getString(R.string.live_open_as, live.relay.name, live.name)
        Live.Link.SEARCHING -> context.getString(R.string.live_searching, live.relay.name)
        Live.Link.AWAY -> context.getString(R.string.unreachable_title)
        Live.Link.WRONG_NAME -> context.getString(R.string.live_wrong_name)
        Live.Link.FULL -> context.getString(R.string.live_full)
    }

    // ---------------------------------------------------------------- the feeds
    private fun drawTiles() {
        val feeds = live.feeds
        if (feeds.none { it.id == only }) only = null
        val wanted = feeds.map { it.id }
        if (shown.keys.toList() != wanted) {
            shown.keys.filter { it !in wanted }.forEach { shown.remove(it)?.close() }
            val kept = shown.toMap()
            val on = findFocus()
            shown.clear()
            tiles.removeAllViews()
            for (feed in feeds) shown[feed.id] = (kept[feed.id] ?: tile(feed)).also { tiles.addView(it) }
            if (on != null && isTv && picker == null) if (on.isAttachedToWindow) on.requestFocus() else focusFirst()
        }
        for (feed in feeds) {
            val tile = shown[feed.id] ?: continue
            val visible = only == null || only == feed.id
            tile.visibility = if (visible) VISIBLE else GONE
            tile.head.isAlone = feeds.size == 1
            tile.isFull = feeds.size == 1 || only == feed.id
            if (visible) tile.draw()
        }
    }

    private fun tile(feed: Feed): Tile {
        val head = Head(activity, sizes) {
            live.touched()
            only = if (only == null) feed.id else null
            // Feeds may be buttons all over: a name always brings up the bar.
            showBar()
            draw()
        }
        return when (feed.stream) {
            "video" -> VideoTile(activity, sizes, head, live, feed)
            "signage" -> SignageTile(activity, sizes, head, live, feed)
            "talk" -> TalkTile(activity, sizes, head, live, feed)
            else -> FaceTile(activity, sizes, head, live, feed)
        }
    }

    // ---------------------------------------------------------------- choosing
    private fun choose() {
        val old = picker
        if (!live.isChoosing) {
            if (old != null) {
                old.close()
                removeView(old.card)
                picker = null
                scroll.visibility = VISIBLE
                if (isTv) focusFirst()
            }
            return
        }
        scroll.visibility = GONE
        val now = old ?: Picker(activity, sizes, live, openMenu).also {
            picker = it
            // Under what Relay has to say.
            addView(it.card, indexOfChild(notices), LayoutParams(MATCH_PARENT, MATCH_PARENT))
        }
        now.draw(linkWords())
        if (old == null) focusFirst()
    }

    // ---------------------------------------------------------------- the bar a touch brings up
    private fun makeBar() {
        bar.gravity = Gravity.CENTER_VERTICAL
        bar.background = sizes.ground(PANEL)
        bar.setPadding(sizes.gap(1.0), sizes.gap(0.3), sizes.gap(0.3), sizes.gap(0.3))
        bar.addView(barWords, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f))
        val go = words(activity, bold = true)
        go.setText(R.string.live_feeds)
        go.setTextSize(COMPLEX_UNIT_PX, sizes.basis)
        go.setTextColor(MAIN)
        go.gravity = Gravity.CENTER
        go.background = sizes.ground(PANEL)
        go.minimumHeight = sizes.dp(48)
        go.setPadding(sizes.gap(1.2), 0, sizes.gap(1.2), 0)
        go.setOnClickListener { live.isChoosing = true }
        go.accessibilityDelegate = AsButton
        bar.addView(go)
        addView(bar, LayoutParams(MATCH_PARENT, WRAP_CONTENT, Gravity.BOTTOM))
    }

    private fun showBar() {
        barUntil = clockNow() + 6
        drawSoon()
    }

    override fun onInterceptTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            live.touched()
            // Not for a press: the bar would cover the buttons at the bottom just when someone is pressing them.
            if (!isPress(tiles, event.x.toInt(), event.y.toInt())) showBar()
        }
        return false
    }

    /** Whether something to press is at a place in the window, which this view fills. A signage page takes presses but is mostly a picture. */
    private fun isPress(view: View, x: Int, y: Int): Boolean {
        if (view is WebView || view.visibility != VISIBLE || !view.getGlobalVisibleRect(place) || !place.contains(x, y)) return false
        return view.isClickable || (view is ViewGroup && (0..<view.childCount).any { isPress(view.getChildAt(it), x, y) })
    }

    private val place = Rect()

    // ---------------------------------------------------------------- keys
    /** Back, short: out of whatever is on top. */
    fun back() {
        live.touched()
        val alert = live.notices.lastOrNull { !it.banner }
        when {
            alert != null -> live.close(alert)
            live.isChoosing && live.feeds.isEmpty() -> openMenu()
            live.isChoosing -> live.isChoosing = false
            only != null -> {
                only = null
                draw()
            }
            else -> live.isChoosing = true
        }
    }

    // ---------------------------------------------------------------- alerts and messages
    private var noticed: List<Notice> = emptyList()
    private var before: View? = null

    private fun colours(level: Notice.Level, now: Double): Pair<Int, Int> {
        // Without motion a notice keeps to its first colours.
        val flashed = ValueAnimator.areAnimatorsEnabled() && isFlashed(level, now)
        return when (level) {
            Notice.Level.INFO -> rgb(0x1F52C2) to Color.WHITE
            Notice.Level.ATTENTION -> if (flashed) rgb(0x1A1204) to rgb(0xF5B342) else rgb(0xF5B342) to rgb(0x111111)
            Notice.Level.URGENT -> if (flashed) Color.WHITE to rgb(0xB00000) else rgb(0xE00000) to Color.WHITE
        }
    }

    private fun drawNotices(now: Double) {
        val whole = live.notices.lastOrNull { !it.banner }
        val wanted = if (whole != null) listOf(whole) else live.notices
        if (wanted != noticed) {
            val had = noticed.any { !it.banner }
            noticed = wanted
            if (whole != null && !had) before = findFocus()
            notices.removeAllViews()
            notices.layoutParams = LayoutParams(MATCH_PARENT, if (whole != null) MATCH_PARENT else WRAP_CONTENT, Gravity.TOP)
            for (notice in wanted) notices.addView(noticeView(notice, whole != null), LinearLayout.LayoutParams(MATCH_PARENT, if (whole != null) MATCH_PARENT else WRAP_CONTENT).apply {
                bottomMargin = if (whole != null) 0 else sizes.dp(8)
            })
            // The remote stays on what covers the screen.
            for (under in listOfNotNull(scroll, picker?.card)) under.descendantFocusability = if (whole != null) FOCUS_BLOCK_DESCENDANTS else FOCUS_AFTER_DESCENDANTS
            if (whole != null) notices.getChildAt(0).requestFocus() else if (had) if (before?.isAttachedToWindow == true) before?.requestFocus() else if (isTv) focusFirst()
        }
        val pad = if (whole != null) 0 else sizes.dp(8)
        noticed.forEachIndexed { at, notice ->
            val view = notices.getChildAt(at) as LinearLayout
            val (ground, ink) = colours(notice.level, now)
            view.setBackgroundColor(ground)
            for (i in 0..<view.childCount) (view.getChildAt(i) as TextView).setTextColor(ink)
        }
        if (whole != null) notices.setBackgroundColor(colours(whole.level, now).first) else notices.background = null
        if (notices.paddingBottom != pad) notices.setPadding(notices.paddingLeft, notices.paddingTop, notices.paddingRight, pad)
    }

    private fun noticeView(notice: Notice, whole: Boolean) = LinearLayout(activity).apply {
        orientation = LinearLayout.VERTICAL
        gravity = Gravity.CENTER
        isFocusable = true
        setPadding(sizes.gap(1.0), sizes.gap(0.8), sizes.gap(1.0), sizes.gap(0.8))
        accessibilityLiveRegion = ACCESSIBILITY_LIVE_REGION_ASSERTIVE
        fun line(text: String, size: Double, bold: Boolean) = words(activity, bold).also {
            it.text = text
            it.gravity = Gravity.CENTER
            it.setTextSize(COMPLEX_UNIT_PX, (sizes.basis * size).toFloat())
            addView(it, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { topMargin = if (childCount > 0) sizes.gap(if (whole) 1.0 else 0.2) else 0 })
        }
        val text = line(notice.text, if (whole) 5.0 else 1.5, true)
        if (whole) {
            // Long words are made to fit.
            text.maxLines = 5
            text.setAutoSizeTextTypeUniformWithConfiguration(sizes.gap(1.4), sizes.gap(5.0), 2, COMPLEX_UNIT_PX)
            text.layoutParams = LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f)
            text.gravity = Gravity.CENTER_HORIZONTAL or Gravity.BOTTOM
            line(if (notice.from.isEmpty()) " " else context.getString(R.string.notice_from, notice.from), 1.6, false)
            line(context.getString(if (isTv) R.string.notice_seen_tv else R.string.notice_seen), 1.0, false).layoutParams =
                LinearLayout.LayoutParams(MATCH_PARENT, 0, 0.7f).apply { topMargin = sizes.gap(1.0) }
        } else if (notice.from.isNotEmpty()) {
            line(context.getString(R.string.notice_from, notice.from), 0.9, false)
        }
        contentDescription = listOf(notice.text, if (notice.from.isEmpty()) "" else context.getString(R.string.notice_from, notice.from)).filter { it.isNotEmpty() }.joinToString(". ")
        setOnClickListener { live.close(notice) }
    }
}

/** Words that are pressed are said to be a button. */
private object AsButton : View.AccessibilityDelegate() {
    override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(host, info)
        info.className = android.widget.Button::class.java.name
    }
}

// ---------------------------------------------------------------- where things go
/** The feeds, sharing the screen. */
@SuppressLint("ViewConstructor")
private class Tiles(context: Context, private val sizes: Sizes) : ViewGroup(context) {
    var room = 0
    private var columns = 1
    private var row = 0

    private fun seen() = (0..<childCount).map(::getChildAt).filter { it.visibility != GONE }

    override fun onMeasure(width: Int, height: Int) {
        val across = MeasureSpec.getSize(width)
        val gap = sizes.dp(8)
        val seen = seen()
        val (many, tall) = arrange(seen.size, across.toDouble(), room.toDouble(), sizes.dp(if (sizes.isTv) 280 else 300).toDouble(), sizes.dp(if (sizes.isTv) 190 else 220).toDouble())
        columns = many
        val rows = (seen.size + columns - 1) / columns
        row = if (rows * tall <= room + 1) (room - gap * (rows - 1)) / max(1, rows) else tall.toInt()
        val one = (across - gap * (columns - 1)) / columns
        for (child in seen) child.measure(MeasureSpec.makeMeasureSpec(one, MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(row, MeasureSpec.EXACTLY))
        setMeasuredDimension(across, rows * row + gap * max(0, rows - 1))
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        val gap = sizes.dp(8)
        val rtl = layoutDirection == LAYOUT_DIRECTION_RTL
        seen().forEachIndexed { at, child ->
            val column = (at % columns).let { if (rtl) columns - 1 - it else it }
            val x = column * (child.measuredWidth + gap)
            val y = at / columns * (row + gap)
            child.layout(x, y, x + child.measuredWidth, y + row)
        }
    }
}

/** Equal columns, as many as fit; each row as tall as its tallest. */
@SuppressLint("ViewConstructor")
private class Grid(context: Context, private val least: () -> Int, private val gap: Int) : ViewGroup(context) {
    private var columns = 1
    private var tops = listOf<Int>()

    override fun onMeasure(width: Int, height: Int) {
        val across = MeasureSpec.getSize(width)
        columns = ((across + gap) / (least() + gap)).coerceIn(1, max(1, childCount))
        val one = MeasureSpec.makeMeasureSpec((across - gap * (columns - 1)) / columns, MeasureSpec.EXACTLY)
        var y = 0
        tops = (0..<childCount).chunked(columns).map { row ->
            for (at in row) getChildAt(at).measure(one, MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED))
            val tall = row.maxOf { getChildAt(it).measuredHeight }
            for (at in row) getChildAt(at).measure(one, MeasureSpec.makeMeasureSpec(tall, MeasureSpec.EXACTLY))
            y.also { y += tall + gap }
        }
        setMeasuredDimension(across, max(0, y - gap))
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        val rtl = layoutDirection == LAYOUT_DIRECTION_RTL
        for (at in 0..<childCount) {
            val child = getChildAt(at)
            val x = (at % columns).let { if (rtl) columns - 1 - it else it } * (child.measuredWidth + gap)
            val y = tops[at / columns]
            child.layout(x, y, x + child.measuredWidth, y + child.measuredHeight)
        }
    }
}

/** Something that scrolls inside its tile, by a finger or a remote. The remote passes it by when all of it is in sight. */
private open class Reach(context: Context) : ScrollView(context) {
    init {
        isNestedScrollingEnabled = true
        isFillViewport = true
        foreground = StateListDrawable().apply {
            addState(intArrayOf(android.R.attr.state_focused), GradientDrawable().apply { setStroke((3 * resources.displayMetrics.density).roundToInt(), MAIN) })
        }
        defaultFocusHighlightEnabled = false
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        super.onLayout(changed, left, top, right, bottom)
        if (!isFocused) isFocusable = canScrollVertically(1) || canScrollVertically(-1)
    }
}

// ---------------------------------------------------------------- one feed
/** A feed's name, and what is to be known about it. Pressing it gives the feed the whole screen, or gives it back. */
@SuppressLint("ViewConstructor")
private class Head(context: Context, private val sizes: Sizes, grow: () -> Unit) : LinearLayout(context) {
    private val name = words(context, bold = true)
    private val about = words(context)

    /** The only feed there is has the whole screen already. */
    var isAlone = false
        set(value) {
            if (field == value) return
            field = value
            isClickable = !value
        }

    init {
        gravity = Gravity.CENTER_VERTICAL
        isFocusable = true
        background = sizes.ground(Color.TRANSPARENT, edge = false)
        setPadding(sizes.gap(0.8), sizes.gap(0.45), sizes.gap(0.8), sizes.gap(0.45))
        name.maxLines = 1
        name.ellipsize = TextUtils.TruncateAt.END
        about.maxLines = 2
        about.ellipsize = TextUtils.TruncateAt.END
        addView(name)
        addView(about)
        setOnClickListener { if (!isAlone) grow() }
        accessibilityDelegate = AsButton
    }

    /** The name and the note on one line where both fit, and one above the other where they do not. */
    override fun onMeasure(width: Int, height: Int) {
        val room = MeasureSpec.getSize(width) - paddingLeft - paddingRight - sizes.gap(0.8)
        val needs = name.paint.measureText(name.text.toString()) + about.paint.measureText(about.text.toString())
        val one = about.visibility == GONE || needs <= room
        orientation = if (one) HORIZONTAL else VERTICAL
        (name.layoutParams as LayoutParams).let {
            it.width = if (one) 0 else MATCH_PARENT
            it.weight = if (one) 1f else 0f
        }
        about.layoutParams.width = if (one) WRAP_CONTENT else MATCH_PARENT
        super.onMeasure(width, height)
    }

    fun draw(title: String, note: String = "", tone: Tone = Tone.QUIET) {
        name.say(title.ifEmpty { " " }, WORDS, sizes.text(0.95))
        about.say(note, tone.ink, sizes.text(0.85))
    }
}

@SuppressLint("ViewConstructor")
private abstract class Tile(context: Context, protected val sizes: Sizes, val head: Head) : LinearLayout(context) {
    var isFull = false

    init {
        orientation = VERTICAL
        setBackgroundColor(GROUND)
        addView(head, LayoutParams(MATCH_PARENT, WRAP_CONTENT))
    }

    protected fun <T : View> body(view: T): T = view.also { addView(it, LayoutParams(MATCH_PARENT, 0, 1f)) }

    protected fun sorry() = words(context).apply {
        gravity = Gravity.CENTER
        setPadding(sizes.gap(1.0), sizes.gap(1.0), sizes.gap(1.0), sizes.gap(1.0))
    }

    abstract fun draw()
    open fun close() = Unit
}

/** A row or a square: something with a name, and perhaps a press. */
@SuppressLint("ViewConstructor")
private class CellView(context: Context, private val sizes: Sizes, private val isRow: Boolean, private val tap: (Cell) -> Unit) : LinearLayout(context) {
    private val left = LinearLayout(context)
    private val title = words(context, bold = true)
    private val sub = words(context)
    private val value = words(context)
    private val more = words(context)
    private var look: Any? = null
    private var isOpen = false
    var cell = Cell("", "")
        private set

    init {
        orientation = if (isRow) HORIZONTAL else VERTICAL
        gravity = Gravity.CENTER_VERTICAL
        value.fontFeatureSettings = "tnum"
        left.orientation = VERTICAL
        for (line in listOf(title, sub, more)) left.addView(line, LayoutParams(MATCH_PARENT, WRAP_CONTENT))
        if (isRow) {
            addView(left, LayoutParams(0, WRAP_CONTENT, 1f))
            addView(value, LayoutParams(WRAP_CONTENT, WRAP_CONTENT).apply { marginStart = sizes.gap(0.7) })
            minimumHeight = sizes.gap(2.2)
            setPadding(sizes.gap(0.6), sizes.gap(0.35), sizes.gap(0.6), sizes.gap(0.35))
        } else {
            addView(value, LayoutParams(MATCH_PARENT, WRAP_CONTENT))
            addView(left, LayoutParams(MATCH_PARENT, WRAP_CONTENT))
            minimumHeight = sizes.gap(4.4)
            setPadding(sizes.gap(0.6), sizes.gap(0.6), sizes.gap(0.6), sizes.gap(0.6))
        }
    }

    fun draw(now: Cell) {
        cell = now
        val fill = now.fill?.let(::rgb) ?: if (!now.lit) PANEL else if (isRow) rgb(0x14532D) else now.tone.ground
        val dark = !isRow && now.fill?.let(::isLight) == true
        val ink = if (dark) Color.BLACK else WORDS
        title.say(now.title, if (isRow && now.tone == Tone.QUIET) Tone.QUIET.ink else ink, sizes.text(1.0))
        sub.say(now.sub, if (isRow && now.tone == Tone.PLAIN) Tone.QUIET.ink else if (now.fill != null) ink else now.tone.ink, sizes.text(if (isRow) 0.85 else 0.8))
        value.say(now.value, if (!isRow) ink else if (now.act != null) MAIN else now.tone.ink, sizes.text(if (isRow) 1.0 else 0.75))
        if (now.more.isEmpty()) isOpen = false
        more.say(if (now.more.isEmpty()) "" else if (isOpen) now.more else context.getString(R.string.live_notes), if (isOpen) WORDS else Tone.INFO.ink, sizes.text(if (isOpen) 0.9 else 0.75))
        val pressed = now.act != null || now.more.isNotEmpty()
        val next = Triple(fill, now.lit, pressed)
        if (look != next) {
            look = next
            background = sizes.ground(fill, now.lit && pressed, edge = pressed)
            isFocusable = pressed
            accessibilityDelegate = if (pressed) AsButton else null
            if (pressed) setOnClickListener { press() } else {
                setOnClickListener(null)
                isClickable = false
            }
        }
    }

    private fun press() {
        if (cell.act != null) return tap(cell)
        isOpen = !isOpen
        draw(cell)
    }
}

/** One line, as large as its place lets it be. */
@SuppressLint("ViewConstructor", "AppCompatCustomView") // no AndroidX in this app
private class Big(context: Context) : TextView(context) {
    var most = 0f
    private val ruler = Paint()

    init {
        typeface = Typeface.DEFAULT_BOLD
        fontFeatureSettings = "tnum"
        gravity = Gravity.CENTER
        maxLines = 1
        includeFontPadding = false
    }

    override fun onMeasure(width: Int, height: Int) {
        ruler.set(paint)
        ruler.textSize = 100f
        val wide = ruler.measureText(text.toString()).coerceAtLeast(150f)
        val size = min(most, MeasureSpec.getSize(width) * 0.96f / wide * 100).coerceAtLeast(12f)
        if (size != textSize) setTextSize(COMPLEX_UNIT_PX, size)
        super.onMeasure(width, height)
    }
}

/** From 0 to 1, side by side. */
private class BarsView(context: Context) : View(context) {
    private val paint = Paint().apply { color = MAIN }
    var bars: List<Double> = emptyList()
        set(value) {
            if (field == value) return
            field = value
            invalidate()
        }

    init {
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
    }

    override fun onDraw(canvas: Canvas) {
        val wide = width.toFloat() / max(1, bars.size)
        bars.forEachIndexed { at, bar -> canvas.drawRect(at * wide, height * (1 - bar.toFloat()) - 2, (at + 1) * wide - 2, height.toFloat(), paint) }
    }
}

/** Draws a face. Everything it knows about a feed is in the face. */
@SuppressLint("ViewConstructor")
private class FaceTile(context: Context, sizes: Sizes, head: Head, private val live: Live, private val feed: Feed) : Tile(context, sizes, head) {
    private val above = LinearLayout(context)
    private val reach = Reach(context)
    private val column = LinearLayout(context)
    private val actions = LinearLayout(context)
    private var captions: CaptionsView? = null
    private var parts = listOf<View>()
    private var shape: Any? = null
    private var drawn: Any? = null
    private var kept: String? = null
    private var face = Face("")

    init {
        for (box in listOf(above, column)) box.orientation = VERTICAL
        above.setPadding(sizes.gap(0.6), 0, sizes.gap(0.6), 0)
        column.gravity = Gravity.CENTER
        column.setPadding(sizes.gap(0.6), sizes.gap(0.3), sizes.gap(0.6), sizes.gap(0.6))
        addView(above, LayoutParams(MATCH_PARENT, WRAP_CONTENT))
        reach.addView(column, FrameLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
        body(reach)
        actions.setPadding(sizes.gap(0.3), 0, sizes.gap(0.3), sizes.gap(0.6))
        addView(actions, LayoutParams(MATCH_PARENT, WRAP_CONTENT))
    }

    /** How large the words may be follows from the room there is. */
    override fun onMeasure(width: Int, height: Int) {
        val tall = MeasureSpec.getSize(height)
        val wide = MeasureSpec.getSize(width)
        val room = tall - sizes.gap(2.6) - if (face.actions.isEmpty()) 0 else sizes.gap(3.4)
        val bigs = face.parts.count { it is Part.Big }
        val texts = face.parts.count { it is Part.Text }
        val listed = face.parts.any { it is Part.Rows || it is Part.Tiles }
        val most = if (listed) room * 0.3 else (room - texts * sizes.text(1.9)) / max(1, bigs) * 0.72
        for (part in parts) {
            if (part is Big) part.most = max(sizes.text(1.4).toDouble(), most).toFloat()
            if (part is BarsView) part.layoutParams.height = (room * 0.3).toInt()
            if (part.tag == WORDS_TAG) (part as TextView).setAutoSizeTextTypeUniformWithConfiguration(
                sizes.gap(0.8), max(sizes.gap(0.8) + 1, (min(wide / 14.0, room / 5.0) * live.scale).toInt()), 1, COMPLEX_UNIT_PX)
        }
        captions?.size = (min(max(sizes.basis * 1.2, wide / 22.0), tall / 5.0) * live.scale).toFloat()
        super.onMeasure(width, height)
    }

    override fun draw() {
        val now = live.face(feed)
        val same = listOf(now, live.scale, isFull)
        if (same == drawn) return
        drawn = same
        face = now
        head.draw(now.title, now.note, if (now.flood == null) now.noteTone else Tone.PLAIN)
        setBackgroundColor((now.flood ?: Tone.PLAIN).ground)
        val said = now.captions
        if (said != null) {
            val view = captions ?: CaptionsView(context, sizes).also {
                captions = it
                body(it)
            }
            view.draw(said, now.rightToLeft, isFull)
        }
        captions?.visibility = if (said != null) VISIBLE else GONE
        reach.visibility = if (said == null) VISIBLE else GONE
        drawParts(now)
        drawActions(now.actions)
        requestLayout()
    }

    private fun drawParts(now: Face) {
        // The same kinds of things: what they say changes in place, so the remote and the scrolling stay where they are.
        val next = listOf(now.current != null) + now.parts.map { part ->
            when (part) {
                is Part.Rows -> "rows" to part.cells.map { it.id }
                is Part.Tiles -> "tiles" to part.cells.map { it.id }
                else -> part::class
            }
        }
        if (next != shape) build(now, next)
        now.parts.forEachIndexed { at, part -> bind(parts[at], part, now) }
        if (now.current != kept) {
            kept = now.current
            reach.post { row(now.current)?.let { reach.smoothScrollTo(0, max(0, top(it) - (reach.height - it.height) / 2)) } }
        }
    }

    private fun cells() = parts.filterIsInstance<ViewGroup>().flatMap { box -> (0..<box.childCount).map(box::getChildAt) }.filterIsInstance<CellView>()

    private fun row(id: String?) = cells().firstOrNull { it.cell.id == id }

    private fun top(view: View): Int {
        var y = 0
        var at: View = view
        while (at !== column) {
            y += at.top
            at = at.parent as? View ?: return y
        }
        return y
    }

    private fun build(now: Face, next: Any) {
        shape = next
        kept = null
        val on = (findFocus() as? CellView)?.cell?.id
        above.removeAllViews()
        column.removeAllViews()
        parts = now.parts.map { part ->
            when (part) {
                is Part.Big -> Big(context)
                is Part.Words -> words(context, bold = true).apply {
                    gravity = Gravity.CENTER
                    tag = WORDS_TAG
                }
                is Part.Text -> words(context).apply { gravity = Gravity.CENTER }
                is Part.Bars -> BarsView(context)
                is Part.Rows -> LinearLayout(context).apply { orientation = VERTICAL }.also { box ->
                    for (cell in part.cells) box.addView(CellView(context, sizes, true, ::tap), LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { bottomMargin = sizes.gap(0.3) })
                }
                is Part.Tiles -> Grid(context, { (sizes.gap(8.0) * max(0.8, live.scale)).toInt() }, sizes.gap(0.5)).also { box ->
                    for (cell in part.cells) box.addView(CellView(context, sizes, false, ::tap))
                }
            }
        }
        parts.forEachIndexed { at, view ->
            // A list that moves by itself must not take the time left with it.
            val into = if (now.current != null && now.parts[at] is Part.Big) above else column
            val height = if (now.parts[at] is Part.Words) 0 else WRAP_CONTENT
            into.addView(view, LayoutParams(MATCH_PARENT, height, if (height == 0) 1f else 0f).apply { bottomMargin = sizes.gap(0.4) })
        }
        // A list starts at the top, anything else is in the middle.
        column.gravity = if (now.parts.any { it is Part.Rows || it is Part.Tiles }) Gravity.TOP else Gravity.CENTER
        if (on != null) reach.post { row(on)?.requestFocus() ?: head.requestFocus() }
    }

    private fun bind(view: View, part: Part, now: Face) {
        when (part) {
            is Part.Big -> (view as Big).let {
                if (it.text.toString() != part.text) it.text = part.text
                it.setTextColor(if (now.flood == null) part.tone.ink else Color.WHITE)
            }
            is Part.Words -> (view as TextView).let {
                if (it.text.toString() != part.text) it.text = part.text
                it.setTextColor(part.tone.ink)
            }
            is Part.Text -> (view as TextView).say(part.text, part.tone.ink, sizes.text(1.1))
            is Part.Bars -> (view as BarsView).bars = part.bars
            is Part.Rows -> part.cells.forEachIndexed { at, cell -> ((view as ViewGroup).getChildAt(at) as CellView).draw(cell) }
            is Part.Tiles -> part.cells.forEachIndexed { at, cell -> ((view as ViewGroup).getChildAt(at) as CellView).draw(cell) }
        }
    }

    private fun drawActions(now: List<Cell>) {
        actions.visibility = if (now.isEmpty()) GONE else VISIBLE
        if (now.map { it.id } != (0..<actions.childCount).map { actions.getChildAt(it).tag }) {
            val on = actions.findFocus() != null
            actions.removeAllViews()
            for (cell in now) {
                val button = words(context, bold = true)
                button.tag = cell.id
                button.gravity = Gravity.CENTER
                button.maxLines = 1
                button.isFocusable = true
                button.minHeight = max(sizes.dp(48), sizes.gap(2.6))
                button.background = sizes.ground(if (cell.lit) rgb(0x166534) else PANEL, cell.lit)
                button.accessibilityDelegate = AsButton
                actions.addView(button, LayoutParams(0, WRAP_CONTENT, 1f).apply { setMargins(sizes.gap(0.3), 0, sizes.gap(0.3), 0) })
            }
            if (on) actions.getChildAt(0)?.requestFocus()
        }
        now.forEachIndexed { at, cell ->
            val button = actions.getChildAt(at) as TextView
            button.say(cell.title, WORDS, sizes.text(1.0))
            button.setOnClickListener { tap(cell) }
        }
    }

    /** A press that others see or feel is asked about first. */
    private fun tap(cell: Cell) {
        val act = cell.act ?: return
        val ask = when (act) {
            is Act.Service -> act.ask
            is Act.Page -> context.getString(R.string.live_page_ask, cell.title)
            is Act.Arrived -> context.getString(R.string.live_arrived_ask, cell.title)
            else -> null
        } ?: return live.press(act, feed)
        AlertDialog.Builder(context).setMessage(ask).setPositiveButton(R.string.yes) { _, _ -> live.press(act, feed) }.setNegativeButton(R.string.no, null).show()
    }

    private companion object {
        const val WORDS_TAG = "words"
    }
}

/** What is being said, the newest at the bottom. It stays there until someone scrolls back. */
@SuppressLint("ViewConstructor")
private class CaptionsView(context: Context, private val sizes: Sizes) : Reach(context) {
    private val column = LinearLayout(context)
    private val done = words(context)
    private val open = words(context)
    private var lines: List<Captions.Line>? = null
    private var sticks = true
    private var laying = false

    var size = 0f
        set(value) {
            if (field == value) return
            field = value
            for (view in listOf(done, open)) {
                view.setTextSize(COMPLEX_UNIT_PX, value)
                view.setLineSpacing(value * 0.12f, 1f)
            }
        }

    init {
        column.orientation = LinearLayout.VERTICAL
        column.gravity = Gravity.BOTTOM
        column.setPadding(sizes.gap(0.8), 0, sizes.gap(0.8), sizes.gap(0.5))
        done.setTextColor(rgb(0xD6D6D8))
        for (view in listOf(done, open)) {
            view.typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            column.addView(view, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
        }
        addView(column, LayoutParams(MATCH_PARENT, WRAP_CONTENT))
    }

    fun draw(now: Captions, rightToLeft: Boolean, isFull: Boolean) {
        val shown = if (isFull) now.lines else now.lines.takeLast(40)
        val empty = shown.isEmpty() && now.open.isEmpty()
        if (shown != lines) {
            lines = shown
            done.text = shown.joinToString("\n") { it.text }
        }
        done.visibility = if (shown.isEmpty()) GONE else VISIBLE
        val last = if (empty) context.getString(R.string.live_nothing_said) else now.open
        if (open.text.toString() != last) open.text = last
        open.visibility = if (last.isEmpty()) GONE else VISIBLE
        open.setTextColor(if (empty) Tone.QUIET.ink else WORDS)
        open.gravity = if (empty) Gravity.CENTER else Gravity.START
        column.gravity = if (empty) Gravity.CENTER else Gravity.BOTTOM
        val side = if (rightToLeft && !empty) LAYOUT_DIRECTION_RTL else LAYOUT_DIRECTION_LTR
        if (column.layoutDirection != side) {
            column.layoutDirection = side
            for (view in listOf(done, open)) view.textDirection = if (side == LAYOUT_DIRECTION_RTL) TEXT_DIRECTION_RTL else TEXT_DIRECTION_FIRST_STRONG
        }
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        laying = true
        super.onLayout(changed, left, top, right, bottom)
        if (sticks) scrollTo(0, max(0, column.height - height))
        laying = false
    }

    override fun onScrollChanged(left: Int, top: Int, oldLeft: Int, oldTop: Int) {
        super.onScrollChanged(left, top, oldLeft, oldTop)
        if (!laying) sticks = !canScrollVertically(1)
    }
}

// ---------------------------------------------------------------- pictures
/** A camera, in its own shape. */
@SuppressLint("ViewConstructor")
private class VideoTile(context: Context, sizes: Sizes, head: Head, private val live: Live, private val feed: Feed) : Tile(context, sizes, head) {
    private val main = Handler(Looper.getMainLooper())
    private val frame = body(FrameLayout(context))
    private val picture = ImageView(context)
    private val note = sorry()
    private val newest = AtomicReference<ByteArray?>()
    private var flow: Flow? = null
    private var from: String? = null
    private var wait = 1L
    private var why = R.string.connecting_to_relay

    init {
        frame.setBackgroundColor(Color.BLACK)
        picture.scaleType = ImageView.ScaleType.FIT_CENTER
        frame.addView(picture, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        frame.addView(note, FrameLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT, Gravity.CENTER))
        note.setBackgroundColor(Color.argb(153, 0, 0, 0))
    }

    override fun draw() {
        val name = title(feed, live.offers)
        head.draw(name)
        picture.contentDescription = name
        note.say(if (why == 0) "" else context.getString(why), WORDS, sizes.basis * 1.1f)
        val port = live.relay.viewer ?: return
        val url = "${Address(live.relay.address.host, port).base}/panel-video/${safe(feed.raw["video"].id)}?whole=1"
        if (url != from) follow(url)
    }

    private fun follow(url: String) {
        flow?.stop()
        main.removeCallbacksAndMessages(null)
        from = url
        newest.set(null)
        val reader = PictureReader()
        var failed = R.string.unreachable_title
        fun here(work: () -> Unit) = main.post { if (from == url) work() }
        flow = Flow(live.pool, url, 15_000, { status -> if (status != 200) failed = R.string.live_no_video }, { data, n ->
            // Only the newest picture counts: a slow device skips some, it does not fall behind.
            reader.read(data, n).lastOrNull()?.let { if (newest.getAndSet(it) == null) live.pool.execute { decode(url) } }
        }) {
            here {
                why = failed
                draw()
                main.postDelayed({ follow(url) }, wait * 1000)
                wait = min(wait * 2, 15)
            }
        }.also { it.start() }
    }

    private fun decode(url: String) {
        val jpeg = newest.get() ?: return
        val fresh: Bitmap? = BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size)
        main.post {
            if (from != url) return@post
            if (fresh != null) {
                picture.setImageBitmap(fresh)
                why = 0
                wait = 1
                note.visibility = GONE
            }
            // A newer one came while this one was made ready.
            if (!newest.compareAndSet(jpeg, null)) live.pool.execute { decode(url) }
        }
    }

    override fun close() {
        from = null
        flow?.stop()
        main.removeCallbacksAndMessages(null)
    }
}

/** The pages of screens shown among other feeds. One for all of them: each keeps its own page, and they share the script. */
private var pages: Cache? = null

fun livePages(activity: Activity) = pages ?: Cache(File(activity.cacheDir, "live")).also { pages = it }

/** Another signage screen, played live by this app's own player. */
@SuppressLint("ViewConstructor")
private class SignageTile(private val activity: Activity, sizes: Sizes, head: Head, private val live: Live, private val feed: Feed) : Tile(activity, sizes, head) {
    // Nothing here is for a finger or the remote: a touch goes to the tile, not into a playlist's web page.
    private val frame = body(object : FrameLayout(activity) {
        override fun onInterceptTouchEvent(event: MotionEvent) = true
    })
    private val note = sorry()
    private var player: Player? = null

    init {
        frame.descendantFocusability = FOCUS_BLOCK_DESCENDANTS
        frame.addView(note, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
    }

    override fun draw() {
        val heard = live.message(feed)
        val said = heard.message
        head.draw(said["name"].text.ifEmpty { title(feed, live.offers) })
        val path = said["path"].string?.takeIf(::isScreenPath)
        val port = said["port"].int
        if (path != null && port != null) {
            val now = player ?: Player(activity, livePages(activity), keepsAll = false) {}.also {
                player = it
                frame.addView(it.view, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
            }
            now.show(Address(live.relay.address.host, port), path)
            now.sync()
            note.visibility = GONE
            return
        }
        drop()
        note.say(context.getString(when {
            heard.link == Heard.Link.REFUSED -> R.string.live_signage_off
            said["state"].text == "gone" -> R.string.live_screen_gone
            heard.link == Heard.Link.LOST -> R.string.unreachable_title
            else -> R.string.connecting_to_relay
        }), Tone.QUIET.ink, sizes.basis * 1.1f)
    }

    private fun drop() {
        val old = player ?: return
        player = null
        old.close()
        frame.removeView(old.view)
    }

    override fun close() = drop()
}

// ---------------------------------------------------------------- talking
@SuppressLint("ViewConstructor")
private class TalkTile(context: Context, sizes: Sizes, head: Head, private val live: Live, private val feed: Feed) : Tile(context, sizes, head) {
    private val talks = live.canTalk && feed.raw["lane"].text != "intercom"
    private val button = if (talks) body(HoldButton(context, { live.hold(feed) }, { live.letGo() })) else null
    private val note = sorry()

    init {
        if (talks) {
            (button?.layoutParams as? LayoutParams)?.setMargins(sizes.gap(0.6), sizes.gap(0.3), sizes.gap(0.6), 0)
            addView(note, LayoutParams(MATCH_PARENT, WRAP_CONTENT))
        } else {
            body(note)
        }
    }

    override fun draw() {
        head.draw(title(feed, live.offers))
        val talking = live.talking?.takeIf { it.feed == feed.id }
        if (button == null) {
            val why = if (feed.raw["lane"].text == "intercom") R.string.live_no_intercom else R.string.live_no_microphone
            return note.say(context.getString(why), Tone.QUIET.ink, sizes.basis * 1.1f)
        }
        val held = talking?.held == true
        button.isHeld = held
        button.say(context.getString(if (held) R.string.live_let_go else R.string.live_hold), WORDS, sizes.text(1.4))
        if (button.tag != held) {
            button.tag = held
            button.background = sizes.ground(if (held) Tone.BAD.ground else PANEL, held)
        }
        note.say(talking?.words?.ifEmpty { " " } ?: " ", WORDS, sizes.text(1.0))
    }

    override fun close() = live.letGo()
}

/** Talks for as long as it is held, by a finger or the remote. A screen reader cannot hold: one press starts, the next ends. */
@SuppressLint("ViewConstructor", "AppCompatCustomView")
private class HoldButton(context: Context, private val hold: () -> Unit, private val letGo: () -> Unit) : TextView(context) {
    var isHeld = false

    init {
        gravity = Gravity.CENTER
        typeface = Typeface.DEFAULT_BOLD
        isFocusable = true
        isClickable = true
        accessibilityDelegate = AsButton
    }

    override fun performClick(): Boolean {
        super.performClick()
        if (isHeld) letGo() else hold()
        return true
    }

    @SuppressLint("ClickableViewAccessibility") // a finger holds; performClick is for a screen reader
    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                parent.requestDisallowInterceptTouchEvent(true)
                hold()
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> letGo()
        }
        return true
    }

    private fun isPress(key: Int) = key == KeyEvent.KEYCODE_DPAD_CENTER || key == KeyEvent.KEYCODE_ENTER || key == KeyEvent.KEYCODE_NUMPAD_ENTER || key == KeyEvent.KEYCODE_SPACE

    override fun onKeyDown(key: Int, event: KeyEvent): Boolean {
        if (!isPress(key)) return super.onKeyDown(key, event)
        if (event.repeatCount == 0) hold()
        return true
    }

    override fun onKeyUp(key: Int, event: KeyEvent): Boolean {
        if (!isPress(key)) return super.onKeyUp(key, event)
        letGo()
        return true
    }
}

// ---------------------------------------------------------------- choosing
/** What this display shows, to tick. Built again only when Relay offers something else. */
private class Picker(private val activity: Activity, private val sizes: Sizes, private val live: Live, private val openMenu: () -> Unit) {
    val card = Card(activity)
    var first: View? = null
        private set
    private var built: Any? = null
    private var about: TextView? = null
    private var problem: TextView? = null
    private var percent: TextView? = null
    private val boxes = mutableMapOf<String, CheckBox>()

    fun draw(link: String) {
        val groups = if (live.isLocked) emptyList() else choices(live.offers, live.allowed, live.canTalk).let { all ->
            val offered = all.flatMap { it.feeds }.map { it.id }.toSet()
            // Still ticked, but no longer offered: a language that is not live, a camera that is off.
            val others = (live.feeds + shownBefore).distinctBy { it.id }.filter { it.id !in offered }
            shownBefore = others
            if (others.isEmpty()) all else all + Choices(activity.getString(R.string.live_not_offered), others)
        }
        val now = listOf(live.isLocked, live.hasLockPin, live.feeds.isEmpty(), groups.map { group -> group.title to group.feeds.map { it.id to title(it, live.offers) } })
        if (now != built) {
            built = now
            build(groups)
        }
        about?.say(link, if (live.link == Live.Link.OPEN) Tone.QUIET.ink else Tone.WARN.ink, about?.textSize ?: 0f)
        problem?.let {
            it.text = live.problem?.let(activity::getString).orEmpty()
            it.visibility = if (it.text.isEmpty()) View.GONE else View.VISIBLE
        }
        percent?.text = activity.getString(R.string.live_percent, (live.scale * 100).roundToInt())
        for ((id, box) in boxes) live.feeds.any { it.id == id }.let { if (box.isChecked != it) box.isChecked = it }
    }

    private var shownBefore = listOf<Feed>()

    private fun build(groups: List<Choices>) {
        val on = card.findFocus()?.tag
        val at = card.scrollY
        close()
        card.empty()
        boxes.clear()
        problem = null
        percent = null
        first = null
        card.title(activity.getString(R.string.live_title))
        about = card.note("")
        if (live.isLocked) locked() else ticks(groups)
        if (live.feeds.isNotEmpty()) card.button(activity.getString(R.string.live_done)) { live.isChoosing = false }.also {
            it.tag = "done"
            if (live.isLocked && !live.hasLockPin) first = it
        }
        // Whoever may not change this display may not leave it either.
        if (!live.isLocked) card.button(activity.getString(R.string.live_menu)) { openMenu() }.tag = "menu"
        card.post {
            card.scrollTo(0, at)
            if (on != null) (card.findViewWithTag<View>(on) ?: first)?.requestFocus()
        }
    }

    private fun locked() {
        if (!live.hasLockPin) {
            card.note(activity.getString(R.string.live_locked))
            return
        }
        card.note(activity.getString(R.string.live_locked_pin))
        lateinit var typed: EditText
        val go = {
            val pin = typed.text.toString()
            typed.setText("")
            live.unlock(pin)
        }
        typed = card.field(activity.getString(R.string.live_pin), digits = true, max = 8) { go() }
        typed.tag = "pin"
        first = typed
        problem = card.note("")
        card.button(activity.getString(R.string.live_unlock)) { go() }.tag = "unlock"
    }

    /** The keyboard would stay up with nothing to type into. */
    fun close() {
        if (card.findFocus() is EditText) activity.getSystemService(android.view.inputmethod.InputMethodManager::class.java)?.hideSoftInputFromWindow(card.windowToken, 0)
    }

    private fun grid(least: Double) = Grid(activity, { sizes.gap(least) }, sizes.gap(0.6)).also { card.wide(it) }

    private fun ticks(groups: List<Choices>) {
        card.note(activity.getString(R.string.live_choose))
        for (group in groups) {
            card.heading(group.title)
            val grid = grid(14.0)
            for (feed in group.feeds) grid.addView(tick(feed).also { if (first == null) first = it })
        }
        card.heading(activity.getString(R.string.live_size))
        val size = grid(6.0)
        fun step(words: Int, by: Double) = card.plain(activity.getString(words)) {
            live.touched()
            live.scale += by
        }.also { it.tag = words }
        size.addView(step(R.string.live_smaller, -0.1))
        size.addView(words(activity, bold = true).also {
            it.gravity = Gravity.CENTER
            it.setTextSize(COMPLEX_UNIT_PX, sizes.basis)
            percent = it
        })
        size.addView(step(R.string.live_larger, 0.1))
    }

    private fun tick(feed: Feed) = CheckBox(activity).apply {
        tag = feed.id
        text = title(feed, live.offers)
        setTextSize(COMPLEX_UNIT_PX, sizes.basis)
        setTextColor(activity.getColorStateList(R.color.button_text))
        setBackgroundResource(R.drawable.button)
        buttonTintList = ColorStateList(
            arrayOf(intArrayOf(android.R.attr.state_focused), intArrayOf(android.R.attr.state_checked), intArrayOf()),
            intArrayOf(activity.getColor(R.color.on_primary), MAIN, Tone.QUIET.ink),
        )
        minHeight = sizes.dp(52)
        setPadding(sizes.gap(0.4), 0, sizes.gap(0.6), 0)
        isChecked = live.isShown(feed)
        setOnClickListener {
            live.touched()
            live.toggle(feed)
        }
        boxes[feed.id] = this
    }
}

package com.relay.signage

import android.content.Context
import android.graphics.Typeface
import android.os.Build
import android.text.InputFilter
import android.text.InputType
import android.util.TypedValue.COMPLEX_UNIT_SP
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView

/** One page of words and buttons, used for everything but the player. It works with a remote, a keyboard and a finger. */
class Card(context: Context) : ScrollView(context) {
    private val column = LinearLayout(context)
    private val narrow = resources.configuration.screenWidthDp < 600

    init {
        isFillViewport = true
        // Android would draw the whole page grey while nothing on it is chosen.
        defaultFocusHighlightEnabled = false
        setBackgroundColor(context.getColor(R.color.background))
        column.orientation = LinearLayout.VERTICAL
        column.gravity = Gravity.CENTER_VERTICAL
        // Inside the edge a TV may cut off, and clear of a phone's camera.
        column.setPadding(dp(if (narrow) 24 else 72), dp(48), dp(if (narrow) 24 else 72), dp(48))
        addView(column, LayoutParams(MATCH_PARENT, WRAP_CONTENT))
    }

    private fun dp(n: Int) = (n * resources.displayMetrics.density).toInt()

    private fun <T : View> add(view: T, width: Int, above: Int): T {
        val at = LinearLayout.LayoutParams(width, WRAP_CONTENT)
        at.topMargin = dp(above)
        column.addView(view, at)
        return view
    }

    private fun words(text: CharSequence, size: Float, color: Int, above: Int): TextView {
        val out = TextView(context)
        out.text = text
        out.setTextSize(COMPLEX_UNIT_SP, size)
        out.setTextColor(context.getColor(color))
        return add(out, MATCH_PARENT, above)
    }

    fun title(text: CharSequence): TextView = words(text, if (narrow) 28f else 34f, R.color.text, 0).apply {
        typeface = Typeface.DEFAULT_BOLD
        if (Build.VERSION.SDK_INT >= 28) isAccessibilityHeading = true
    }

    fun note(text: CharSequence): TextView = words(text, 18f, R.color.muted, 12).apply { maxWidth = dp(640) }

    /** The code to enter in Relay, as large as fits. */
    fun code(text: String): TextView = words(text, 96f, R.color.primary, 24).apply {
        typeface = Typeface.create(Typeface.MONOSPACE, Typeface.BOLD)
        maxLines = 1
        setAutoSizeTextTypeUniformWithConfiguration(32, 120, 2, COMPLEX_UNIT_SP)
        layoutParams.height = dp(if (narrow) 96 else 150)
        // Read out letter by letter.
        contentDescription = text.replace(" ", "").toList().joinToString(" ")
    }

    fun heading(text: CharSequence): TextView = words(text, 18f, R.color.text, 24).apply {
        typeface = Typeface.DEFAULT_BOLD
        if (Build.VERSION.SDK_INT >= 28) isAccessibilityHeading = true
    }

    /** Anything else, as wide as the page. */
    fun wide(view: View) = add(view, MATCH_PARENT, 12)

    fun empty() = column.removeAllViews()

    fun button(text: CharSequence, pressed: () -> Unit): Button = add(plain(text, pressed), if (narrow) MATCH_PARENT else dp(440), 12)

    /** A button for somewhere else on the page. */
    fun plain(text: CharSequence, pressed: () -> Unit): Button {
        val out = Button(context)
        out.text = text
        out.isAllCaps = false
        out.setTextSize(COMPLEX_UNIT_SP, 18f)
        out.setTextColor(context.getColorStateList(R.color.button_text))
        out.setBackgroundResource(R.drawable.button)
        out.stateListAnimator = null
        out.gravity = Gravity.START or Gravity.CENTER_VERTICAL
        out.setPadding(dp(20), dp(12), dp(20), dp(12))
        out.minHeight = dp(56)
        out.setOnClickListener { pressed() }
        return out
    }

    fun field(label: CharSequence, digits: Boolean, max: Int, entered: () -> Unit): EditText {
        val out = EditText(context)
        out.hint = label
        out.setTextSize(COMPLEX_UNIT_SP, 22f)
        out.setTextColor(context.getColor(R.color.text))
        out.setHintTextColor(context.getColor(R.color.muted))
        out.setBackgroundResource(R.drawable.field)
        out.setPadding(dp(20), dp(12), dp(20), dp(12))
        out.minHeight = dp(56)
        out.filters = arrayOf(InputFilter.LengthFilter(max))
        out.inputType = if (digits) InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_VARIATION_PASSWORD
        else InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
        out.imeOptions = EditorInfo.IME_ACTION_DONE or EditorInfo.IME_FLAG_NO_EXTRACT_UI
        out.setOnEditorActionListener { _, action, event ->
            if (action == EditorInfo.IME_ACTION_DONE || event?.action == android.view.KeyEvent.ACTION_DOWN) entered()
            true
        }
        return add(out, if (narrow) MATCH_PARENT else dp(440), 24)
    }
}

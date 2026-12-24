package com.relay.crew.wear

import org.json.JSONObject

/** How long one telling of "on air" is believed. The phone renews it well within this. */
const val BELIEVED_MS = 10_000L

data class Page(val token: String, val message: String, val sender: String)

/** What the phone last told the watch (apps/mobile/src/state/watchLink.ts). */
data class CrewState(
  val signedIn: Boolean,
  val pages: List<Page>,
  val camera: Int?,
  val onAir: Boolean,
  val stale: Boolean,
  val talk: String,
  val talking: Boolean,
  val latched: Boolean,
  /** The phone's clock; the watch keeps the same time. */
  val at: Long,
) {
  val until get() = at + BELIEVED_MS

  companion object {
    fun read(json: String?): CrewState? = runCatching {
      val o = JSONObject(json ?: return null)
      val pages = o.getJSONArray("pages")
      CrewState(
        signedIn = o.getBoolean("signedIn"),
        pages = (0 until pages.length()).map { pages.getJSONObject(it).run { Page(getString("token"), getString("message"), optString("sender")) } },
        camera = if (o.isNull("camera")) null else o.getInt("camera"),
        onAir = o.getBoolean("onAir"),
        stale = o.getBoolean("stale"),
        talk = o.getString("talk"),
        talking = o.getBoolean("talking"),
        latched = o.getBoolean("latched"),
        at = o.getLong("at"),
      )
    }.getOrNull()
  }
}

/** What the camera's lamp may claim at a given moment. */
enum class Lamp(val word: String, val short: String) {
  NONE("Tally", "—"),
  ON_AIR("ON AIR", "LIVE"),
  OFF("Off", "Off"),
  UNKNOWN("No tally", "—");

  companion object {
    fun of(state: CrewState?, now: Long): Lamp = when {
      state == null || !state.signedIn || state.camera == null -> NONE
      state.onAir -> if (now < state.until) ON_AIR else UNKNOWN
      state.stale -> UNKNOWN
      else -> OFF
    }
  }
}

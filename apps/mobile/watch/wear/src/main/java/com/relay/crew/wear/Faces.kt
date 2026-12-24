package com.relay.crew.wear

import androidx.wear.protolayout.ActionBuilders
import androidx.wear.protolayout.ColorBuilders.argb
import androidx.wear.protolayout.DimensionBuilders.expand
import androidx.wear.protolayout.DimensionBuilders.sp
import androidx.wear.protolayout.LayoutElementBuilders
import androidx.wear.protolayout.ModifiersBuilders
import androidx.wear.protolayout.ResourceBuilders
import androidx.wear.protolayout.TimelineBuilders
import androidx.wear.tiles.RequestBuilders
import androidx.wear.tiles.TileBuilders
import androidx.wear.tiles.TileService
import androidx.wear.watchface.complications.data.ComplicationData
import androidx.wear.watchface.complications.data.ComplicationType
import androidx.wear.watchface.complications.data.PlainComplicationText
import androidx.wear.watchface.complications.data.ShortTextComplicationData
import androidx.wear.watchface.complications.datasource.ComplicationDataTimeline
import androidx.wear.watchface.complications.datasource.ComplicationRequest
import androidx.wear.watchface.complications.datasource.SuspendingTimelineComplicationDataSourceService
import androidx.wear.watchface.complications.datasource.TimeInterval
import androidx.wear.watchface.complications.datasource.TimelineEntry
import com.google.common.util.concurrent.Futures
import java.time.Instant

// The tile and the complication. Both are given an end to "ON AIR", so one nothing renews stops being claimed.

class TallyTile : TileService() {
  override fun onTileRequest(request: RequestBuilders.TileRequest) = Futures.immediateFuture(tile())

  override fun onTileResourcesRequest(request: RequestBuilders.ResourcesRequest) =
    Futures.immediateFuture(ResourceBuilders.Resources.Builder().setVersion("1").build())

  private fun tile(): TileBuilders.Tile {
    val state = Phone.kept(this)
    val now = System.currentTimeMillis()
    val timeline = TimelineBuilders.Timeline.Builder()
    val live = state != null && Lamp.of(state, now) == Lamp.ON_AIR
    if (live) {
      // An entry with a validity wins over the one without, which takes over when it ends.
      timeline.addTimelineEntry(
        TimelineBuilders.TimelineEntry.Builder()
          .setValidity(TimelineBuilders.TimeInterval.Builder().setStartMillis(0).setEndMillis(state!!.until).build())
          .setLayout(layout(Lamp.ON_AIR, state.camera))
          .build(),
      )
    }
    timeline.addTimelineEntry(TimelineBuilders.TimelineEntry.Builder().setLayout(layout(Lamp.of(state, if (live) state!!.until else now), state?.camera)).build())
    return TileBuilders.Tile.Builder().setResourcesVersion("1").setTileTimeline(timeline.build()).build()
  }

  private fun layout(lamp: Lamp, camera: Int?): LayoutElementBuilders.Layout {
    fun words(text: String, size: Float) = LayoutElementBuilders.Text.Builder()
      .setText(text)
      .setFontStyle(LayoutElementBuilders.FontStyle.Builder().setSize(sp(size)).setColor(argb(0xFFFFFFFF.toInt())).build())
      .build()
    val column = LayoutElementBuilders.Column.Builder().addContent(words(lamp.word, 30f))
    camera?.let { column.addContent(words("Camera $it", 16f)) }
    val open = ModifiersBuilders.Clickable.Builder()
      .setId("open")
      .setOnClick(
        ActionBuilders.LaunchAction.Builder()
          .setAndroidActivity(ActionBuilders.AndroidActivity.Builder().setPackageName(packageName).setClassName(MainActivity::class.java.name).build())
          .build(),
      )
      .build()
    val background = ModifiersBuilders.Background.Builder().setColor(argb((if (lamp == Lamp.ON_AIR) 0xFFD70015 else 0xFF000000).toInt())).build()
    val box = LayoutElementBuilders.Box.Builder()
      .setWidth(expand())
      .setHeight(expand())
      .setModifiers(ModifiersBuilders.Modifiers.Builder().setBackground(background).setClickable(open).build())
      .addContent(column.build())
      .build()
    return LayoutElementBuilders.Layout.Builder().setRoot(box).build()
  }
}

class TallyComplication : SuspendingTimelineComplicationDataSourceService() {
  private fun face(lamp: Lamp, camera: Int?): ComplicationData {
    val spoken = PlainComplicationText.Builder(camera?.let { "Camera $it: ${lamp.word}" } ?: lamp.word).build()
    val data = ShortTextComplicationData.Builder(PlainComplicationText.Builder(lamp.short).build(), spoken)
    camera?.let { data.setTitle(PlainComplicationText.Builder("Cam $it").build()) }
    return data.build()
  }

  override fun getPreviewData(type: ComplicationType) = if (type == ComplicationType.SHORT_TEXT) face(Lamp.OFF, 1) else null

  override suspend fun onComplicationRequest(request: ComplicationRequest): ComplicationDataTimeline? {
    if (request.complicationType != ComplicationType.SHORT_TEXT) return null
    val state = Phone.kept(this)
    val now = System.currentTimeMillis()
    if (state == null || Lamp.of(state, now) != Lamp.ON_AIR) return ComplicationDataTimeline(face(Lamp.of(state, now), state?.camera), emptyList())
    val live = TimelineEntry(TimeInterval(Instant.ofEpochMilli(now - 1000), Instant.ofEpochMilli(state.until)), face(Lamp.ON_AIR, state.camera))
    return ComplicationDataTimeline(face(Lamp.UNKNOWN, state.camera), listOf(live))
  }
}

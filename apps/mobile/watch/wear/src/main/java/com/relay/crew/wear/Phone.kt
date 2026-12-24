package com.relay.crew.wear

import android.content.Context
import android.os.VibrationEffect
import android.os.Vibrator
import androidx.wear.tiles.TileService
import androidx.wear.watchface.complications.datasource.ComplicationDataSourceUpdateRequester
import android.content.ComponentName
import com.google.android.gms.wearable.DataEvent
import com.google.android.gms.wearable.DataEventBuffer
import com.google.android.gms.wearable.DataItem
import com.google.android.gms.wearable.DataMapItem
import com.google.android.gms.wearable.Wearable
import com.google.android.gms.wearable.WearableListenerService
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONObject

/** The line to the phone, which does everything: the watch holds no sign-in and no microphone. */
object Phone {
  val state = MutableStateFlow<CrewState?>(null)

  fun kept(context: Context): CrewState? = CrewState.read(context.getSharedPreferences("relay", Context.MODE_PRIVATE).getString("state", null))

  fun load(context: Context) {
    state.value = kept(context)
    Wearable.getDataClient(context).dataItems.addOnSuccessListener { items ->
      items.forEach { take(context, it) }
      items.release()
    }
    send(context, JSONObject().put("type", "sync"))
  }

  @Synchronized
  fun take(context: Context, item: DataItem) {
    if (item.uri.path != "/relay/state") return
    val json = DataMapItem.fromDataItem(item).dataMap.getString("json") ?: return
    val next = CrewState.read(json) ?: return
    val old = state.value ?: kept(context)
    if (old != null && next.at < old.at) return
    context.getSharedPreferences("relay", Context.MODE_PRIVATE).edit().putString("state", json).apply()
    state.value = next

    // A renewal is not going live again; one after the last was no longer believed is.
    val wentLive = next.onAir && !(old != null && old.onAir && next.at < old.until)
    val newPage = next.pages.any { page -> old?.pages?.none { it.token == page.token } != false }
    if (wentLive || newPage) {
      val shape = if (wentLive) longArrayOf(0, 400) else longArrayOf(0, 250, 150, 250)
      context.getSystemService(Vibrator::class.java)?.vibrate(VibrationEffect.createWaveform(shape, -1))
    }
    if (old?.onAir != next.onAir || old.camera != next.camera || old.stale != next.stale || next.onAir) {
      TileService.getUpdater(context).requestUpdate(TallyTile::class.java)
      ComplicationDataSourceUpdateRequester.create(context, ComponentName(context, TallyComplication::class.java)).requestUpdateAll()
    }
  }

  /** To every phone in reach. `lost` runs when there is none. Talk is never kept for later. */
  fun send(context: Context, command: JSONObject, reached: (Boolean) -> Unit = {}) {
    val bytes = command.toString().toByteArray()
    Wearable.getNodeClient(context).connectedNodes.addOnCompleteListener { task ->
      val nodes = if (task.isSuccessful) task.result else emptyList()
      reached(nodes.isNotEmpty())
      nodes.forEach { Wearable.getMessageClient(context).sendMessage(it.id, "/relay/command", bytes) }
    }
  }
}

class StateListener : WearableListenerService() {
  override fun onDataChanged(events: DataEventBuffer) {
    events.filter { it.type == DataEvent.TYPE_CHANGED }.forEach { Phone.take(this, it.dataItem) }
  }
}

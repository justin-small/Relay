package com.relay.watch

import com.google.android.gms.wearable.MessageClient
import com.google.android.gms.wearable.PutDataMapRequest
import com.google.android.gms.wearable.Wearable
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

class RelayWatchModule : Module() {
  private val commands = MessageClient.OnMessageReceivedListener { message ->
    if (message.path == "/relay/command" && message.data.size <= 1024) {
      sendEvent("onCommand", mapOf("json" to String(message.data, Charsets.UTF_8)))
    }
  }

  override fun definition() = ModuleDefinition {
    Name("RelayWatch")
    Events("onCommand")

    OnCreate { appContext.reactContext?.let { Wearable.getMessageClient(it).addListener(commands) } }
    OnDestroy { appContext.reactContext?.let { Wearable.getMessageClient(it).removeListener(commands) } }

    // Every send is urgent to the Data Layer: a watch that is told late may show the wrong tally.
    AsyncFunction("send") { json: String, _: Boolean ->
      appContext.reactContext?.let {
        val request = PutDataMapRequest.create("/relay/state").apply { dataMap.putString("json", json) }
        // Fails on a phone without Google's wearable service, which has no watch to tell.
        Wearable.getDataClient(it).putDataItem(request.asPutDataRequest().setUrgent())
      }
      Unit
    }
  }
}

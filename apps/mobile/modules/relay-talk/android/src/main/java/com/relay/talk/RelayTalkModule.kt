package com.relay.talk

import android.content.Intent
import androidx.core.content.ContextCompat
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

class RelayTalkModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("RelayTalk")
    Events("onButton")

    OnCreate { TalkService.onButton = { down -> sendEvent("onButton", mapOf("down" to down)) } }
    OnDestroy {
      TalkService.onButton = null
      appContext.reactContext?.let { it.stopService(Intent(it, TalkService::class.java)) }
    }

    AsyncFunction("start") { buttons: Boolean ->
      appContext.reactContext?.let {
        ContextCompat.startForegroundService(it, Intent(it, TalkService::class.java).putExtra(TalkService.BUTTONS, buttons))
      }
      Unit
    }

    AsyncFunction("stop") {
      appContext.reactContext?.let { it.stopService(Intent(it, TalkService::class.java)) }
      Unit
    }
  }
}

package com.relay.talk

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.Build
import android.view.KeyEvent
import androidx.core.content.ContextCompat
import com.facebook.react.HeadlessJsTaskService
import com.facebook.react.bridge.Arguments
import com.facebook.react.jstasks.HeadlessJsTaskConfig

private const val CHANNEL = "intercom"
private const val NOTIFICATION = 4101

/** What rugged phones' push-to-talk keys broadcast. Any app can send these, so listening is the person's choice. */
private val PTT_DOWN = listOf("android.intent.action.PTT.down", "com.sonim.intent.action.PTT_KEY_DOWN", "com.kodiak.intent.action.PTT_KEY_DOWN")
private val PTT_UP = listOf("android.intent.action.PTT.up", "com.sonim.intent.action.PTT_KEY_UP", "com.kodiak.intent.action.PTT_KEY_UP")

/**
 * Runs while the phone is on the intercom. The foreground notification keeps the microphone and the sockets with the
 * screen locked, and the headless task keeps JavaScript's timers (talk beats, pings, reconnects) running.
 */
class TalkService : HeadlessJsTaskService() {
  private var session: MediaSession? = null
  private var keys: BroadcastReceiver? = null
  private var started = false

  override fun getTaskConfig(intent: Intent?) = HeadlessJsTaskConfig("RelayTalk", Arguments.createMap(), 0, true)

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    // Restarted by the system with no app behind it: there is no intercom to keep.
    if (intent == null) {
      stopSelf()
      return START_NOT_STICKY
    }
    try {
      foreground()
    } catch (_: SecurityException) {
      // The microphone permission was withdrawn: the intercom still works while the app is in front.
      stopSelf()
      return START_NOT_STICKY
    }
    listen(intent.getBooleanExtra(BUTTONS, false))
    if (!started) {
      started = true
      acquireWakeLockNow(this)
      super.onStartCommand(intent, flags, startId)
    }
    return START_NOT_STICKY
  }

  private fun foreground() {
    val manager = getSystemService(NotificationManager::class.java)
    val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      manager.createNotificationChannel(NotificationChannel(CHANNEL, "Intercom", NotificationManager.IMPORTANCE_LOW))
      Notification.Builder(this, CHANNEL)
    } else {
      @Suppress("DEPRECATION")
      Notification.Builder(this)
    }
    packageManager.getLaunchIntentForPackage(packageName)?.let {
      builder.setContentIntent(PendingIntent.getActivity(this, 0, it, PendingIntent.FLAG_IMMUTABLE))
    }
    val notification = builder
      .setContentTitle("On the intercom")
      .setContentText("Open Relay Crew to talk or to leave.")
      .setSmallIcon(applicationInfo.icon)
      .setOngoing(true)
      .build()
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
      startForeground(NOTIFICATION, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE or ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
    } else {
      startForeground(NOTIFICATION, notification)
    }
  }

  private fun listen(buttons: Boolean) {
    silence()
    if (!buttons) return
    session = MediaSession(this, "RelayTalk").apply {
      setCallback(object : MediaSession.Callback() {
        override fun onMediaButtonEvent(intent: Intent): Boolean {
          @Suppress("DEPRECATION")
          val event = intent.getParcelableExtra<KeyEvent>(Intent.EXTRA_KEY_EVENT) ?: return false
          val ours = event.keyCode == KeyEvent.KEYCODE_HEADSETHOOK || event.keyCode == KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE ||
            event.keyCode == KeyEvent.KEYCODE_MEDIA_PLAY || event.keyCode == KeyEvent.KEYCODE_MEDIA_PAUSE
          if (!ours) return false
          if (event.repeatCount == 0) onButton?.invoke(event.action == KeyEvent.ACTION_DOWN)
          return true
        }
      })
      setPlaybackState(
        PlaybackState.Builder()
          .setActions(PlaybackState.ACTION_PLAY_PAUSE)
          .setState(PlaybackState.STATE_PLAYING, PlaybackState.PLAYBACK_POSITION_UNKNOWN, 1f)
          .build(),
      )
      isActive = true
    }
    val receiver = object : BroadcastReceiver() {
      override fun onReceive(context: Context, intent: Intent) {
        onButton?.invoke(intent.action in PTT_DOWN)
      }
    }
    val filter = IntentFilter().apply { (PTT_DOWN + PTT_UP).forEach { addAction(it) } }
    ContextCompat.registerReceiver(this, receiver, filter, ContextCompat.RECEIVER_EXPORTED)
    keys = receiver
  }

  private fun silence() {
    session?.release()
    session = null
    keys?.let { unregisterReceiver(it) }
    keys = null
  }

  override fun onDestroy() {
    silence()
    super.onDestroy()
  }

  companion object {
    const val BUTTONS = "buttons"
    @Volatile var onButton: ((Boolean) -> Unit)? = null
  }
}

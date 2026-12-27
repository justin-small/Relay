package com.relay.crew.wear

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.wear.compose.material3.Button
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.Text
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

class MainActivity : ComponentActivity() {
  override fun onCreate(saved: Bundle?) {
    super.onCreate(saved)
    setContent { MaterialTheme { Crew() } }
  }

  override fun onResume() {
    super.onResume()
    Phone.load(this)
  }
}

@Composable
private fun Crew() {
  val state by Phone.state.collectAsState()
  val context = LocalContext.current
  val page = state?.pages?.firstOrNull()
  Column(
    Modifier.fillMaxSize().background(Color.Black).verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 36.dp),
    // Centred while it fits: the top and bottom of a round screen are too narrow for words.
    verticalArrangement = Arrangement.Center,
    horizontalAlignment = Alignment.CenterHorizontally,
  ) {
    when {
      state?.signedIn != true -> Text("Open Relay Crew on your phone and sign in.", textAlign = TextAlign.Center)
      page != null -> {
        var unreached by remember(page.token) { mutableStateOf(false) }
        if (page.sender.isNotEmpty()) Text(page.sender, style = MaterialTheme.typography.labelSmall)
        Text(page.message, textAlign = TextAlign.Center)
        Button(onClick = { Phone.send(context, JSONObject().put("type", "confirm").put("token", page.token)) { unreached = !it } }) { Text("Got it") }
        if (unreached) Text("Phone not connected", style = MaterialTheme.typography.labelSmall)
      }
      else -> {
        if (state?.camera != null) Tally(state)
        Talk(state!!)
      }
    }
  }
}

@Composable
private fun Tally(state: CrewState?) {
  val now by produceState(System.currentTimeMillis(), state) {
    while (true) {
      value = System.currentTimeMillis()
      delay(1000)
    }
  }
  val lamp = Lamp.of(state, maxOf(now, state?.at ?: 0))
  Column(
    Modifier.fillMaxWidth().background(if (lamp == Lamp.ON_AIR) Color(0xFFD70015) else Color(0xFF26262A), RoundedCornerShape(16.dp)).padding(8.dp),
    horizontalAlignment = Alignment.CenterHorizontally,
  ) {
    Text(lamp.word, style = MaterialTheme.typography.titleLarge)
    state?.camera?.let { Text("Camera $it", style = MaterialTheme.typography.labelSmall) }
  }
}

/** Hold to talk, or tap to latch and tap again to stop: the phone decides which, as it does for a headset button. */
@Composable
private fun Talk(state: CrewState) {
  val context = LocalContext.current
  val scope = rememberCoroutineScope()
  val ready by rememberUpdatedState(state.talk == "online")
  var reached by remember { mutableStateOf(true) }
  val say = { down: Boolean -> Phone.send(context, JSONObject().put("type", "talk").put("down", down)) { reached = it } }
  val words = when {
    !reached -> "Phone not connected"
    !ready -> "Join on phone"
    state.latched -> "Latched"
    state.talking -> "Talking"
    else -> "Talk"
  }
  Box(
    Modifier.padding(top = 8.dp).fillMaxWidth().heightIn(min = 60.dp)
      .background(if (state.talking) Color(0xFF1E7B34) else Color(0xFF0A5AC2).copy(alpha = if (ready) 1f else 0.3f), RoundedCornerShape(30.dp))
      .pointerInput(Unit) {
        detectTapGestures(onPress = {
          if (!ready) return@detectTapGestures
          say(true)
          val beat = scope.launch {
            while (true) {
              delay(1000)
              say(true)
            }
          }
          try {
            tryAwaitRelease()
          } finally {
            // Also when the screen goes, taking the gesture with it.
            beat.cancel()
            say(false)
          }
        })
      }
      // A screen reader cannot hold: a double tap latches, and another stops.
      .semantics {
        role = Role.Button
        onClick {
          if (ready) {
            say(true)
            say(false)
          }
          true
        }
      },
    contentAlignment = Alignment.Center,
  ) { Text(words, textAlign = TextAlign.Center) }
}

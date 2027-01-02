# Checking cameras, NDI and Blackmagic {#video-checks}

"Relay can see the camera" and "the picture works" are different things. This
chapter helps you check each step on its own, with your own equipment, before
a service depends on it.

Do these checks with the cameras and screens off air.

## Set up each camera: one row, six checks {#video-matrix}

Copy this table. Fill in one row for each camera. Write "yes" only for what you
saw yourself.

| Camera | Found | First picture | Browser | Watched for 10 minutes | Move and presets | Tally |
|---|---|---|---|---|---|---|
| | | | | | | |

1. **Found.** Open **Cameras**. Under **Or find an ONVIF camera**, press **Search
   the network**. ONVIF is a common standard for network cameras. A camera in
   the list only means that it answered. Press **Add** next to it, or type its
   **Video address** yourself.
2. **First picture.** Press **Watch**. The page says **Connecting** and then
   **Playing**. You should see a moving picture within a few seconds. Wave at
   the camera to be sure that it is live.
3. **Browser.** Repeat step 2 on each computer, tablet and browser that your
   team will use. Relay sends the camera's video on as it is, so one browser may
   play it when another cannot.
4. **Watched for 10 minutes.** Leave the picture open. It should not freeze or
   stop.
5. **Move and presets.** If the camera can move, hold **Left** and let go. It
   should move and then stop. Try **Right**, **Up**, **Down**, **Zoom in** and
   **Zoom out**, then one preset.
6. **Tally.** Tally shows which camera is on air. Put the camera on Program at
   the switcher. If the camera is in a multiview or on a board, it should get a
   red border there. (The **Cameras** page itself draws no border.) Then try to move the
   camera: Relay should do what you chose under **While on Program**.

::: warning
If Relay says that it "does not know whether that camera is on Program", it
still moves the camera. Check the **Switcher input** number for that camera,
and that the switcher is connected, before you trust the block.
:::

### Which video a camera may send

Relay does not convert video. The camera must send a kind that both Relay and
the browser can play. H.264 works in every current browser. H.265 (also called
HEVC) is newer, and many browsers cannot play it.

| Video address starts with | H.264 | H.265 |
|---|---|---|
| `rtsp` | Yes | Only if the browser can play it |
| `rtmp` | Yes | No |
| `srt` | Yes | No |
| `rtp` | Yes | No. Relay says so after about 10 seconds |
| `udp` (a transport stream) | Yes | No. Relay says so within a few seconds |
| `whep` | Yes | No |

When the video is the wrong kind, Relay says "This camera offers no H.264 video.
Set its stream to H.264." When only the browser is the problem, it says "This
browser cannot play this camera's video. Set the camera to H.264."

Try these in order:

1. On the camera's own web page, set the main stream to **H.264**.
2. If the main stream must stay H.265, use the **substream**. This is a second,
   smaller picture that most cameras can send at the same time. Set the
   substream to H.264. Find its address in the camera's manual.
3. In Relay, press **Edit** on the camera, change the **Video address** to the
   substream's address and press **Save changes**.
4. Press **Watch**. The page should say **Playing**.

::: tip
If neither step works for a camera, write down its make, model and
firmware, and tell us. Converting video would take a lot of work from the
Relay computer, so we want to know whether anyone needs it.
:::

### An SRT camera with a passphrase

Enter the camera's passphrase as the **Password** in Relay. Relay then refuses a
camera that sends without encryption.

SRT can encrypt in two ways, AES-CTR and AES-GCM. Relay uses AES-CTR, the usual
one. If the camera is set to AES-GCM, add `?cryptomode=2` to the end of the
**Video address**, for example `srt://192.168.1.20:9000?cryptomode=2`. If the two
do not match, Relay says "The camera refused the connection."

## NDI: four separate checks {#ndi-checks}

NDI is a way to send video over a normal network. Check these in order. Stop at
the first one that fails: the later ones cannot work.

1. **The NDI runtime is installed.** The runtime is free software from ndi.video
   that Relay needs. Open **NDI**. If you see "The NDI runtime is not
   installed", install it and restart Relay.
2. **The source is found.** Open **Coming in**. Your source should be in the
   table. If it is not, press **Look again**. **Offline** means that Relay knew the
   source before but cannot find it now.
3. **A picture arrives.** Press **Watch** next to the source. A new window should
   show a moving picture. A source in the list has only announced its name.
   It has not sent a picture yet.
4. **The picture is steady.** Open **Analysis**, choose the source and press
   **Analyse**. After a short time it should say **Healthy**.

### Found, but no picture

This is a common fault, so practise it once. Ask someone to turn a source's
output off but leave its device on, if it can do that.

- The viewer window shows "Waiting for the source..." and no picture. It keeps
  trying by itself.
- In a multiview, that box shows that there is no signal. The other boxes keep
  working.
- The module can still say **Sources found**. That is true: it says nothing about
  pictures.

If you see this in a real service:

1. Check that the device is really sending video.
2. Check the network path. The name and the picture travel in different ways, so
   a firewall or a separate network can pass one and stop the other.
3. Try the same source in another NDI program on the Relay computer. If that
   program has no picture either, the fault is not in Relay.

### Who may change a screen

An Admin or Owner is needed to change what an NDI output shows. This is on
purpose: one press can change every TV in the building. It covers:

- choosing a new source for a feed under **Going out**;
- **Take** on a preset, which changes several feeds at once;
- the same actions from an automation rule, a board or the Command Center.

Viewers and Operators can still watch sources. On **Going out**, the buttons are
dimmed for them. If an operator must change screens during a service, plan who
the Admin on duty is.

There is no question before **Take**. To check a preset safely:

1. Off air, stand where you can see the TVs.
2. Under **Going out**, press **Save current as a preset** first. That gives you a
   way back.
3. Press **Take** on the preset you are testing. Look at every TV.
4. Press **Take** on the preset you saved in step 2.

Relay shows what it asked for. It cannot see a TV, so a person must look.

## Blackmagic: what Relay can control {#blackmagic-control-list}

The **Blackmagic** page can draw almost any Blackmagic product in your rack. It
can control only three kinds. Everything else is there to help you plan and
find things.

| Device | Relay can do | Relay can only show |
|---|---|---|
| **ATEM** switcher | Choose Program and Preview, **Cut**, **Auto**, **Fade to black**, downstream keys (**On air**, **Off air** and auto), run a macro, **Stop macro** | Model, input names, which inputs are on air (tally), macro names |
| **HyperDeck** recorder | **Record**, **Stop**, **Play** | Clip, timecode, video format, disk slots and time left |
| **Videohub** router | Send an input to an output, use a preset. Admins can also lock and unlock outputs, save and delete presets and change labels | Which locks another control surface holds |
| Cameras, converters, encoders and other products | Nothing | A drawing, its cables and your notes |

Relay does not control these ATEM functions, even though the switcher has them:
streaming, recording, audio, media, upstream keys, transition settings and
camera settings. Use the switcher or ATEM Software Control for them.

An ATEM Constellation has a Videohub inside it. Add it as a second device if you
want to route it from Relay.

### Check each device and its firmware

Firmware is the software inside a device. The same model can behave differently
with different firmware, so record it for each one.

| Device | Model | Firmware | Checked on | Control works | Local control works |
|---|---|---|---|---|---|
| | | | | | |

1. Open **Blackmagic**. The device should say **Connected**.
2. Read the firmware version in Blackmagic's own setup program. In Relay, the
   "Protocol" number under the device's **Settings** is not the firmware version.
3. For an ATEM, look for "This switcher runs firmware older than 8.0.1." If you
   see it, plan an update. Never update in the week of an important event.
4. Off air, try one control of each kind from the table above. Look at the
   device, not only at Relay.
5. Unplug the network cable of the device. Relay should no longer say
   **Connected**. Now do the same action at the device, or with
   Blackmagic's own program on another computer. This is your fallback.
6. Plug the cable back in and wait for **Connected**.

What Relay knows after a press is different for each device:

- **ATEM:** Relay knows that it sent the command. Look at Program to see
  that it happened.
- **HyperDeck:** Relay waits for an answer. "The HyperDeck did not answer, so
  Relay cannot say it was done" means that you must look at the recorder
  before you press again. If "Remote control is turned off", press the remote
  button on the HyperDeck.
- **Videohub:** Relay waits for an answer. A locked output stays as it is, and
  Relay says so.

::: warning
**Record** and **Stop** on a HyperDeck act at once, with no question.
:::

### Lost control is not a lost stream

If Relay loses an ATEM, the ATEM keeps working. It still sends its picture, and
if it is streaming, it goes on streaming. In the same way, Relay can show
**Connected** while the stream has failed.

| What you see | Check this | Then |
|---|---|---|
| Relay has lost the switcher | Is the picture on the room screens still right? | Carry on at the front panel or ATEM Software Control. Repair Relay's link later |
| Viewers say the stream has stopped | The stream itself, on a phone that is not on the building's Wi-Fi | Go to the streaming device. Reconnecting Relay will not help |
| Both | The network | Start with the network switch that both use |

Relay also turns that switcher's tally lights off when it loses the link, so that
no light shows an old state. Tell camera operators that a dark light can
mean "not known".

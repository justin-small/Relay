# Setting up a caption panel {#panels}

This chapter takes you from a panel in its box to captions on the screen. Set
aside about 30 minutes for the first panel. The second one takes five.

## What you need

- **A supported panel.** The only one is the **Elecrow CrowPanel Advance
  7.0 inch**, model DIS02170A, hardware version 1.2 or later. It has an
  800 by 480 touch screen. Other screens and other sizes do not work.
- **Relay, installed and started**, on the same network (**LAN**) as the
  panel. See Part 1.
- **The Wi-Fi name and password** of that network. The panel joins Wi-Fi by
  itself. It does not need a cable.
- **A computer with a USB cable and Python**, for the first flash only.
- **An operator account** with the Admin role. See Part 1.

::: note
A panel needs a Wi-Fi network that is **not** a guest network. Guest networks
often block devices from finding each other, and the panel cannot find Relay.
If you have to use one, type Relay's address into the panel's setup page, as
described below.
:::

::: tip
A TV, tablet or phone can do a panel's job too, with the Relay Signage app.
See [To make a TV, tablet or phone a live display](#live-display).
:::

## What a panel shows

A panel shows **finished lines** only. A line appears when the speaker
finishes it, not word by word. The newest line is at the bottom. A panel
keeps the last 200 lines.

- It shows the **transcription** (what was said), or **one translation**, or
  two of these side by side.
- If someone drags the captions back to read an earlier line, the panel stops
  following. A **Jump to live** button appears. Tap it to catch up. If nobody
  touches the screen for a minute, it jumps to live by itself.
- The text size is fixed. It is made to be read from a few metres away.

### Which languages a panel can show

A panel can show **languages written in the Latin alphabet**: English,
Spanish, Portuguese, French, German, Italian, Indonesian, Vietnamese and
similar.

It cannot show Russian, Chinese, Japanese, Korean, Hindi, Arabic, Nepali,
Telugu or other languages with their own letters. The panel's text is drawn
with a single small font that holds only Latin letters. A language it cannot
draw would appear as empty boxes. So the panel **hides** those languages from
its menu, and the operator panel refuses to set one on it. They still work on
phones and on the viewer pages.

A transcription is hidden too if the language being spoken is not written in
Latin letters.

## Step 1: Flash the panel

**First, install the USB driver if your computer does not see the panel.** The
panel talks to your computer through a CH340 chip. Linux and recent versions
of macOS often include a driver for it. If the panel does not appear in the
port list, install one:

- **macOS:** [download the CH340 driver for Mac](https://sparks.gogo.co.nz/assets/_site_/downloads/CH341SER_MAC_V1_8.zip)
- **Windows:** [download the CH34x driver for Windows](https://sparks.gogo.co.nz/assets/_site_/downloads/CH34x_Install_Windows_v4_0.zip)

Unzip the download, run the installer, then unplug the panel and plug it in
again. On a Mac you may need to allow the driver in **System Settings >
Privacy & Security**, and restart.

You do this once for each new panel. Relay's releases include a file called
`relay-display.bin`. Download it from the same release page as Relay itself.

**From the operator panel (Chrome or Edge).** Open **Panels**, then **Flash a
panel** (`/admin/flash`).

1. Upload `relay-display.bin` there. Relay keeps it for the next panel too.
2. Plug the panel into the computer with a USB cable that carries data.
3. Click **Choose the panel's port and flash**, and pick the panel's port in
   the browser's list.

The page checks the file and the board before it writes anything, asks before
writing a board that runs something else, and shows the progress (about two
minutes). When it says the firmware is written, press **RESET** on the panel to
start it. It never erases the panel's Wi-Fi or settings.

**From a terminal, in any browser or none.**

1. Plug the panel into your computer with a USB cable.
2. Install the flashing tool: `python3 -m pip install esptool`.
3. Run this, in the folder that holds the file:

   ```
   python3 -m esptool --chip esp32s3 -b 460800 write_flash \
     --flash_mode dio --flash_size keep --flash_freq 80m 0x0 relay-display.bin
   ```

4. The tool shows a progress bar and ends with `Hard resetting`.

   If it says it cannot connect, hold the **BOOT** button on the back of the
   panel while you plug the cable in, then try again.

You should see the panel light up and show the setup screen from the next
step.

::: tip
The file does not hold your Wi-Fi password or any address. The same file goes
on every panel. You give each panel its Wi-Fi on its own screen.
:::

## Step 2: Join the panel to Wi-Fi

A new panel has no Wi-Fi yet, so it makes its own small network for setup.

1. Look at the panel's screen. It shows a network name that starts with
   `Relay-Panel-`, a password, and a **QR code**.
2. On your phone, scan the QR code. Your phone joins the panel's network.
   You can type the name and password instead.
3. Open `http://192.168.4.1/` in the phone's browser. Your phone may open it
   by itself.
4. Choose your venue's Wi-Fi name and type its password.
5. Leave **Relay address** empty. The panel finds Relay by itself. Fill it in
   only if the panel cannot find Relay (see the troubleshooting table below).
6. Save.

The panel tries the network. When it works, the panel shows the address it
got, and a minute later it closes its setup network. Within a few seconds it
shows captions, or a message saying **Relay not running** if capture is not
started.

## Step 3: Name the panel and choose its feed

The panel appears in Relay by itself. You do not add it.

1. Open the operator panel and sign in. See [Opening the operator
   panel](#operator-access).
2. Open **Panels**. Each panel is a row. A new one is called **Panel**
   followed by a few letters, and says **Online**.

Here is the page with three panels:

![The Panels page with three panels online.](images/admin-panels.png){width=100%}

1. **Set up a new panel over USB.** Opens the flasher from Step 1.
2. **Name.** Click it to open the panel's settings.
3. **Showing.** What the panel shows now.
4. **Firmware.** The panel's software version.
5. **Status.** **Online**, or **Offline** if Relay has not heard from the
   panel for 90 seconds.
6. **Panel firmware.** Where you upload updates (Step 4).

Click a panel's name. Its settings open at the side.

![A panel's settings.](images/admin-panel-settings.png){width=60%}

1. **Name.** Type where the panel is, for example `Lobby`.
2. **Feed.** Choose **Transcription**, a language, the **Planning Center**
   service, **Alert buttons** (see [Alerts](#alerts)), or ProPresenter's
   **Lyrics** or **Timers** (see [ProPresenter](#propresenter-panels)), or
   **Status** (see [The status view](#status-view)), or **Clock** (see [The
   clock view](#clock-view)), or **Buttons** (see [The buttons
   view](#buttons-view)), or **Tally** (see [The tally view](#tally-view)), or
   **Parent paging** (see [Parent paging from a room](#paging-panel)). Choose
   **Two (split)** under **Number of feeds** to show two side by side.
3. **Screen rotation.** **0°**, **90°**, **180°** or **270°**, for a panel
   mounted upright or upside down. A change restarts the panel, which takes
   about half a minute.
4. **At the screen.** Tick **Lock** so nobody at the panel can change its
   feeds or turn it. The menu still opens, and says it is locked. Give it a
   **PIN** of 4 to 8 digits to let someone unlock it at the screen: it locks
   again after the minutes you choose with no touch. Without a PIN, only you
   can unlock it, from here. Tick **Go back to the feeds set here** and choose
   the minutes, and a panel someone changed at its screen returns to your
   feeds (one or two) after that long with no touch.
5. **Device.** The panel's board, software, address and Wi-Fi strength.
   **Reboot** restarts it. **Update** and **Update now** appear here when a
   newer version is available.
6. **Save**, **Cancel**, or **Forget** to remove the panel from the list.

The panel changes at once. **Showing** tells you what the panel shows now.

::: note
Anyone can also change what a panel shows from the panel's own screen: tap the
menu button at the top right. It can turn the picture too. **The newest change
wins.** If you set a feed in the operator panel and a person then changes it at
the screen, their choice stays until you set another. The panel's settings say
**Feed changed at the screen** or **from admin** so you can tell. To stop
changes at the screen, lock the panel; to have it drift back to your choice,
set it to go back after a while (step 4).
:::

::: note
The PIN reaches the panel over the network without encryption, like the
Planning Center key. It keeps people at the screen out, not someone reading
the network. Five wrong tries make the panel wait a minute.
:::

If a language you chose stops being live, the panel shows the transcription
with an amber strip saying so, and returns to your language by itself when it
comes back.

## Step 4: Update a panel

New panel software comes with new Relay releases. A release includes
`relay-display-app.bin`. It is signed, which means it carries a mark that only
the Relay team can make.

1. Download `relay-display-app.bin` from the release.
2. In **Panels**, under **Panel firmware**, choose the file and
   click **Upload**.
3. Each panel with older software shows **Update available** and the version.
4. Open a panel's settings and click **Update**. It installs at a quiet moment: when captions are
   not running, no service is live in Planning Center, no new caption line has come in and nobody has touched the
   panel for two minutes. Or click **Update now** to
   restart it at once. Captions stop for about half a minute. **Update all
   online panels** does every panel that is on.
5. The panel's settings show each step: **Downloading**, **Downloaded and verified**,
   **Restarting into the new version**, and then **Updated**.

You should see the **Firmware** line in its settings show the new version.

::: warning
A panel only installs an update that is signed with the Relay release key. It
checks this itself, so nobody on your network can push other software to it.
An update that does not work is undone by the panel: if the new version cannot
reach Relay within ten minutes, the panel goes back to the old one and the
panel's settings say **Rolled back**.
:::

## The status view {#status-view}

The **Status** feed is for the sound desk and the booth. It shows, at a
glance:

- **Livestream**: a red **ON AIR** band with how long it has been live, or
  **OFF AIR**. It says **NOT WATCHED** while Relay is monitoring no livestream:
  switch a livestream module (such as OBS) on, on the **Modules** page, and set
  it up.
- **Captions**: running or stopped, and for how long.
- **Input**: OK, silent, clipping or lost, with the level in dB.
- **Languages**: the translations that are live.
- **Watching**: how many people have Relay's caption pages open.
- One row for each livestream source, with its health and, where the
  service gives one, its viewer count.

If the panel stops hearing from Relay, the values turn grey.

The same view is a web page: open `http://<Relay's address>/status` on any
screen in the building. It needs no sign-in, so it shows no addresses, keys
or error messages. The reasons stay on the module's admin page.

## The clock view {#clock-view}

The **Clock** feed is for a stage, a green room or the booth. It shows up to
three things:

- **The time of day**, in the time zone set in Relay.
- **A speaker timer**: the time left on the Planning Center item that is live.
  It turns amber, then red, and counts on past zero when the item runs over. It
  appears only while the Planning Center module is on and a service is being run
  in Services LIVE. A panel set to one service type follows that one.
- **A countdown to the next service**, from the schedules picked to start and
  stop captions. A schedule that follows Planning Center counts to the service
  time itself. A service more than 10 hours off is shown as hours or days.

To choose when the speaker timer turns amber and red, open the panel's settings
and fill in **Timers**. The usual values are 2:00 and 0:30. The same two values
also apply to ProPresenter timers on that panel.

The panel counts by itself between updates. If it stops hearing from Relay, the
time of day keeps running and the other two turn grey.

## The buttons view {#buttons-view}

The **Buttons** feed shows your own buttons, which press Bitfocus Companion or
call a webhook.

1. On the **Modules** page, switch **Panel buttons** on.
2. On the **Panel buttons** page, add the buttons and save.
3. In a panel's settings, set its **Feed** to **Buttons**, tick **This panel may
   press buttons** and save.

Tap a button on the panel. It says **Done**, or why it did not work.

### Lighting cues

With the **Lighting** module on, each of its cue pages is a Buttons feed too:
choose **Lighting: _page name_** as the panel's feed, and tick **This panel may
press buttons**. A button has a white border while its cue is on,
where the lighting program says so. A panel shows the first 24 cues of a page.

::: warning
The panel's permission travels over your network without encryption. Do not put
anything dangerous on a button.
:::

## The tally view {#tally-view}

The **Tally** feed is for a camera operator. It needs a switcher module (such as
Blackmagic) switched on. Choose **Tally: _camera name_** as the panel's feed. The whole screen
is red and says **ON AIR** while that camera is in the program, green and says
**PREVIEW** while it is next, and dark with **STANDBY** otherwise. It turns grey
if the panel cannot tell, so grey never means it is safe.

## Parent paging from a room {#paging-panel}

A panel in a kids room can page parents, like the room's web page. This needs
the 10.1 inch panel, and the **Parent paging** module set up with its rooms.

1. Set the panel's feed to **Parent paging**. The panel shows a code.
2. In Relay, open **Parent paging**, then **Room panels**. Check that the code
   there is the same as on the panel, choose the room and click **Pair**.
3. On the panel, tap a child, then confirm. **Paged now** lists the pages that
   are up, each with a **Parent arrived** button.

The panel talks to Relay over HTTPS and remembers Relay's certificate. The
screen in the service and the ProPresenter operator still only get the security
code.

::: warning
If the two codes differ, do not pair the panel: something on the network is
between it and Relay. Relay's certificate changes about once a year, and when
the computer gets a new name or address. The panel then stops and asks you to
pair it again.
:::

::: warning
The panel shows children's names. Mount it where parents and visitors cannot
read it.
:::

## The 10.1 inch panel {#panel-10}

The views below are only on the **Guition JC8012P4A1C 10.1 inch** panel. The
7 inch panel keeps what it has and gets no new views.

The 10.1 inch panel has its own software files. In Steps 1 and 4, use these
instead:

- `relay-display-guition-jc8012p4a1c.bin` to set up a new panel
- `relay-display-app-guition-jc8012p4a1c.bin` to update a panel

The 10.1 inch panel also sounds a tone when an alert flashes on it, and when a
new page appears while it shows **Parent paging**. While you hold a talk button
it stays quiet. To change how loud it is, or turn it off, set **Panel speaker**
in the settings on the panel's own screen.

### Several panes

The 10.1 inch panel can show up to four things at once.

1. Open the panel's settings in **Panels**.
2. Under **Number of feeds**, choose **Layout**.
3. Add feeds, then drag them and their edges. Each pane is at least a third of
   the width and half of the height.
4. Click **Save**. The panel changes at once, with no restart.

On a panel mounted upright, left and right become top and bottom. At the screen,
each pane has its own choice in the menu; **One feed** or **Two feeds** leaves
the layout.

### Stage timer {#stage-timer-panel}

Switch **Stage timer** on in **Modules**, then set a panel's feed to **Stage
timer**. It counts down (or up) as the operator runs it, turns amber and red,
and shows the message sent to the stage.

A screen with a web browser can show it too: on the Stage timer page, press
**Copy display link** and open that address on the screen. It needs no sign-in.

To run the clock, type the **Minutes** (0 to 600) or a time to **count to**,
press **Set countdown**, then **Start**. This needs the Operator role or higher.

With **Planning Center** on, tick **Follow Planning Center LIVE** on the Stage
timer page and the clock shows the time left on the item that is live. Running
the clock yourself turns following off.

### Sound desk {#desk-panel}

With **Audio Mixers** on, a panel can show:

- **Micboard**: a tile for each mic, green when open, red when muted and grey
  when Relay cannot tell.
- **_Desk name_ wall 1, 2, …**: sixteen channel strips of one desk, with names,
  levels and mutes.

The **Status** view also lists the current scene's mics. Anyone on your network
can read these views, including the names of the people on the mics. They do not
answer through remote access.

On a 10-inch panel, a desk's wall can also become a mixer:

1. Set the desk's wall as the panel's only feed and tap **Pair this panel**. The
   panel shows a code.
2. In Relay, open **Audio Mixers**, then **Panels**. Check that the code is the
   same.
3. Choose what the panel may do and pair it. You need to be allowed to manage
   Audio Mixers.

To change something on the desk, hold **Hold to mix** first. It locks again after
60 seconds without a touch. To take the mixer away from a panel, unpair it on the
same page.

### Recording and scenes

The **Status** view shows how long REAPER has been recording. With the **OBS**
module on, each page of OBS scenes is a **Buttons** feed: allow the panel to
press buttons, and a tap switches the scene.

### Push to talk {#panel-talk}

A panel can say something into a **Talkback** lane: the words appear in that
lane's text under the panel's name. Turn the **Talkback** module on, tick
**This panel may talk** in the panel's settings and save, then set one of its feeds to
**Talk: *lane name***. Hold the button while you speak and let go when you are
done. The button is red while the panel is heard. One press lasts up to 30
seconds.

The voice crosses your network unencrypted, the same as the panel's button
presses. Relay keeps the text, not the audio. A panel cannot talk through remote
access.

## Recovering a panel

Use the **BOOT** button on the back of the panel.

| What to do | What happens |
|---|---|
| Hold **BOOT** for **5 seconds** | The panel opens its setup network again, as in Step 2. Use this when the Wi-Fi name or password changed. Its settings are kept until a new network works. |
| Hold **BOOT** for **15 seconds** | **Factory reset.** Everything is erased, including the panel's identity. It restarts blank and Relay sees a new, unnamed panel. |

After a factory reset, remove the old entry with **Forget** in the panel's
settings.

On the **10.1 inch** panel the button you can reach is not **BOOT**. When it
cannot join its Wi-Fi, the screen that says so has a **Wi-Fi setup** button:
tap it twice. A locked panel shows no button; unlock it from the operator panel,
or open setup over USB by typing `recover`.

## Troubleshooting

| What you see | What to do |
|---|---|
| The panel says **Relay not running** | Relay is not started, or capture is stopped, or the panel cannot find it. Check the Relay computer first. |
| The panel is on Wi-Fi but never appears in **Panels** | It cannot find Relay. Guest networks and some routers block this. Hold **BOOT** for 5 seconds, then type Relay's address in **Relay address**, for example `http://192.168.1.50`. Use `http://`, not `https://`. |
| The panel says **Offline** | Relay has not heard from the panel for 90 seconds. Check its power and Wi-Fi. |
| A language you want is not in the panel's menu | It is not written in Latin letters. See the list above. |
| Two Relays on one network | A panel stays with the first one it found. To move it, type the other Relay's address on its setup page, or factory-reset it. |
| **Update failed** | The panel's settings say why. Check that the file is `relay-display-app.bin` from a Relay release, then try again. |
| **Forget** brings the panel straight back | Expected, if the panel is still on. It returns unnamed. |

## Where panels use the network

You only need this if your network has firewall rules. Panels never sign in
to the operator panel. They use Relay's **viewer port** (80, plain HTTP). The
operator panel stays on port 443; a panel set to **Parent paging** uses it too.
Relay announces itself on the network with mDNS (UDP port 5353) so panels can
find it.

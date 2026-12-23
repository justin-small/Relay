# Sound level, spectrum and the stream mix {#sound}

Relay can show how loud the room is, which pitches are loud, and how loud the
livestream mix is. It saves the numbers for each service so you can look at
them afterwards. Everything here is on the **Audio** page of the admin panel,
under the tasks **Meters**, **Stream mix** and **Sound log**.

All of it is optional. It never slows the captions: if the analysis falls
behind, Relay skips some of the sound it was going to measure and the
captions carry on.

::: warning
This has been tried with test tones only. Nobody has yet checked it with a real
measurement microphone against a reference sound meter. Until you have done
that for your room, treat the numbers as a guide.
:::

## What you need

- A **measurement microphone** in the room, patched to a lane on the audio
  bus. A microphone made for measuring is best.
- A **calibrator** (a small device that plays a tone of a known level, often
  94 dB) if you want true sound levels.

A feed from the sound desk measures the **mix**, not the room. The meter says
so when you pick that, and it never calls the number SPL.

## Add a meter

1. Open **Audio**, then **Meters**.
2. Click **Add a meter**.
3. Give it a name, such as `Front of house`, and type the **Lane** the
   microphone is patched to.
4. Next to **Input is**, choose **A measurement mic in the room** or **The
   desk's mix (not room SPL)**.
5. Tick **On**, then click **Save meters**.

You should see **Measuring** next to the card, a reading, and the spectrum
moving when there is sound. If it says **No signal on lane**, check the
patch on the **Audio bus** page.

Each meter reads from its lane at 48 kHz, so the spectrum goes up to the top of
what people hear. It shows **A** and **C** weighted levels, each **fast** and
**slow**, a one-minute average, and 31 third-octave bands. The spectrogram under
the spectrum shows how the sound has changed, newest on the right. **Average the
spectrum over** smooths the bars.

## Calibrate

Until you calibrate, the levels are **relative** and the card says so. It does
not use the words SPL or Leq.

1. Put the calibrator on the microphone and switch it on.
2. Type the level it plays next to **Calibrator reads (dB)**.
3. Click **Set calibration from the tone now playing**.
4. Take the calibrator off and click **Save meters**.

The card now says **dB SPL**. Calibrate again if you change the microphone, its
gain or the lane. Saving a meter on another lane marks it as not calibrated,
unless you typed a new calibration figure at the same time.

## Warn and limit

**Warn at** turns the bars orange. **Limit at** turns them red. The same limit
is used by the sound log below.

## Show it on a screen or panel

- On a **board**, add the **Sound level** or **Spectrum** widget and pick the
  meter. The spectrum can be shown as bars or as a spectrogram.
- On the 10.1" panel, use the **Sound** view. It shows A, C and the
  average over a 31-band spectrum.
- Other tools can read the same values from the status stream when they
  ask for sound (add `sound=1` to the status stream address).

## Other sound tools

If you already run **Open Sound Meter** or a **ProdMesh RTA**, switch on their
modules. Their readings then show up as sources you can pick in the same
widgets. Relay does not run ProdMesh itself; it connects to one you run.

## The stream mix report

This checks the livestream's loudness, not the room's.

1. Open **Audio**, then **Stream mix**.
2. Patch the stream mix's left and right to two lanes from the same device.
3. Type those lanes in **Left lane** and **Right lane**.
4. Set your targets: **Target (LUFS)**, **Within (LU)**, **Peak limit (dBFS)**
   and **Silence below (dBFS)**.
5. Tick **Record the stream mix**, then click **Save**.

While the mix carries sound, Relay saves one row a second for each captions
session: loudness, peak, how well left and right agree, and octave bands. Pick
a **Session** and click **Show report** to see the verdict and a graph.
**Download CSV** gives you the rows.

Tick **This is a rehearsal** before a rehearsal. Those rows are saved but kept
out of the figures unless you tick **Include rehearsal**.

## The sound log and alerts

1. Open **Audio**, then **Sound log**.
2. Tick **Save the sound level** to keep each meter's level once a second for
   every service, together with the plan item that was live.
3. To be warned, tick one or more of:
   - **Alert when a room meter is over its limit** (pick **Weighting** A or C),
   - **Alert when the stream is quieter than** a level in LUFS,
   - **Alert when the stream clips**.
4. Set **After (seconds)** (how long it must last) and the **Alert button**
   that flashes.
5. Click **Save**.

The two stream alerts need **Record the stream mix** turned on. While captions
are running, a stream with no sound at all counts as quieter than your level.

The log saves a second only while a meter hears something, and keeps at most
six hours for one service.

An alert is raised once, then not again for a minute. It clears after five
seconds of being back in range.

Pick a **Service** and click **Show report** for the graph and the totals.
Levels are averaged as energy, not as plain decibel numbers, so a short loud
moment is not hidden. **Recent services** compares the last services side by
side. Sound heard while captions were not running is listed under **Service**
by its day, but is left out of **Recent services**. Two downloads are offered:

- **Download every second** is one row per second per meter.
- **Download by plan item** gives each plan item's average, loudest level and
  time over the limit. Use it to see which part of the service was loudest.

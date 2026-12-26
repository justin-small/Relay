# Checking playback, recording and lighting {#playback-lighting-checks}

This chapter gives you practice runs for Ableton Live, the music players,
REAPER, the lights and the power sequencer. Do them at a rehearsal, with no
one in the room who could be surprised by sound, darkness or a power change.

Each check answers one question: if this link breaks during a service, how will
you know, and what will you do instead?

::: warning
When a button press gets no answer, the action may still have happened. Look at
the real equipment before you press again.
:::

## Ableton Live: which versions work {#ableton-versions}

Relay talks to Live through two pieces on the Live computer. The first is the
[Relay Helper](#helpers), a small program that connects to Relay. The second is
the **Relay script**, a small add-on that runs inside Live.

The Relay script has been proved on one version only: **Live 12.4.16 Suite on a
Mac with Apple silicon**. Other versions, other editions and Windows have not
been tested. Ableton does not publish the part of Live that the script uses, so
an update to Live can break it. For that reason:

1. Open **Ableton Live** in the operator panel. The line at the top shows the
   version that is running, for example "Live 12.4.16".
2. Write that version down with the date of your rehearsal.
3. After any update to Live, do the checks below again before a service.

## Ableton Live: lose the helper, then lose the script {#ableton-loss}

These two failures look alike from the stage, but you repair them differently.
Practise them one at a time.

### The helper stops

1. Open a Set with a few markers (Live calls them locators). Start playing.
   The **Ableton Live** page should show **answering** and **playing**.
2. On the Live computer, stop the Relay Helper. Live keeps playing: it does not
   need Relay.
3. Look at the page. It should show **no helper**, and the text "No Relay
   Helper with Ableton Live is connected."
4. Run the set from the Live computer. This is your fallback.
5. Start the helper again. The page should return to **answering** without
   anything being restarted in Live.

### The Relay script is not loaded

1. Stop playback. In Live, open **Settings**, then **Tempo & MIDI**. Under
   **Control Surface**, note where the Relay script is chosen, then choose
   **None**.
2. Look at the page. It should show **open, no script**. The helper is still
   connected, and it can see that Live is open.
3. Choose the Relay script again under **Control Surface**. If it is not in the
   list, or its files have changed, quit Live and open it again. Live only
   looks for scripts when it starts.
4. The page should show **answering**.
5. Move the playhead past a marker. **Section:** on the page should name the
   section you can see in Live.

| The page shows | What is wrong | What to do |
|---|---|---|
| **no helper** | The helper is stopped, or its computer is off the network | Start the helper |
| **not open** | The helper is there, but Live is closed | Open Live |
| **open, no script** | Live is open without the Relay script | Choose the script in Live's settings |
| **answering** | Nothing | |

## Ableton Live: jump once {#ableton-jump}

Relay sends one jump for each press of **Jump**. It never tries again by
itself. Live decides when the jump happens. If the Set is playing, Live waits
for the next point allowed by its own launch quantization setting, such as the
next bar.

1. Set the global quantization in Live to **1 Bar**. Start playing.
2. On the page, open **Markers** and press **Jump** on a marker once. Do not
   press again.
3. Watch Live. It should jump one time, at the start of the next bar.
4. Look at the page. The marker should show **now**, and **Section:** should
   name it.

::: warning
Relay says the jump was sent. It does not say that Live has arrived. If the page
shows an error, look at Live before you press again: a busy Live can
still carry out the first jump a moment later. A second press could then jump
twice.
:::

If the page says "no such cue", the marker was moved or renamed in Live after
the page was drawn. Wait two seconds for the list to refresh, then press the
marker again.

## Music players: use one Mac {#music-one-mac}

The **Music players** page controls Spotify and Apple Music on a Mac that runs
the Relay Helper. Music control is off until you turn it on at that Mac.

1. Choose the one Mac that plays music in the room.
2. On that Mac, open **Terminal** and type `relay-helper music on`, then press
   `Return`.
3. If macOS asks whether the helper may control Spotify or Music, allow it.
4. Open **Music players** in Relay. The page should say **on** and the name of
   that Mac.
5. Press **Pause**, then **Play**. The music in the room should follow.

::: warning
Turn music on at one Mac only. When two helpers offer it, Relay controls the
one that has been connected longest. If that one drops, the other takes over
without asking. Type `relay-helper music off` on any other Mac.
:::

To find out whether your team can tell which Mac is being controlled:

1. At a rehearsal, turn music on at two test Macs.
2. Without explaining, ask an operator to open **Music players** and point at
   the Mac that will play. The page names it after **on**.
3. Stop the helper on that Mac. Ask again. The name should have changed.
4. Ask the same question at a caption panel that has music buttons. The panel
   does not show the name.
5. Write down what each person said. Then turn music off on the second Mac.

**If the link breaks**, the page says that no helper with music control is
connected, and panels say "No music computer connected". The music keeps
playing. Use the Spotify or Music app on the Mac itself.

## REAPER: stop, then check the files {#reaper-stop-check}

REAPER is a recording program. Relay can start it and stop it. Relay cannot see
the files, so "stopped" and "the recording is safe" are two separate checks.

REAPER can be set to ask what to do with new files each time it stops. While
that question is on its screen, REAPER has not finished. Practise that case:

1. On the recording computer, open REAPER's settings and find **Recording**.
   Turn on the prompt to save, delete or rename files on stop.
2. In Relay, open **REAPER** and press **Record**. The page should show **REC**
   with a running time.
3. Record at least a minute of real sound. Press **Stop** once.
4. Go to the recording computer. REAPER should be showing its question.
5. Leave the question open for a little over 30 seconds. If REAPER is not
   confirming the stop, Relay shows "REAPER has not confirmed the stop." and
   says what to do. Relay does not send the stop again.
6. Answer the question in REAPER and keep the files.
7. Relay should show **Stopped**.
8. Turn the prompt off again, so that a real service cannot be held up by it.

Now check the recording. Do this on the recording computer every time, before
you hand the files over:

1. Check that the time in REAPER is no longer moving.
2. Open the project's recording folder. There should be a file for each track
   you armed, with today's date and a size that is not zero.
3. Play a few seconds from the start, the middle and the end.
4. Save the project.
5. Only now copy the files or shut the computer down.

::: warning
Do not close REAPER or switch off its computer because Relay shows **Stopped**.
Relay reports what REAPER's transport is doing, never whether a file is usable.
:::

## Lights: does the program answer? {#lighting-answers}

Some lighting programs answer Relay. Others only listen. This changes what the
**Lighting** page can tell you.

| Program | Answers? | What Relay can tell you |
|---|---|---|
| **QLC+ (web API)** | Yes | Whether it is connected, and its cues |
| **ShowXpress / TheLightingController (Live API)** | Yes | Whether it is connected, and its cues |
| **Chroma-Q Vista (OSC)** | No | Only that a message was sent |
| **Lightkey (OSC, macOS)** | No | Only that a message was sent |

For a program that does not answer, the page says "This program cannot answer,
so Relay only sends to it." Its cues never show as lit. A message
that was sent is not proof that it arrived.

Check each program at your site:

1. Ask the lighting operator before you start. Have someone stand where they
   can see the stage.
2. Open **Lighting**, then **Program**. Press **Test connection**.
3. For a program that answers, the page should say that it is connected.
4. For Vista or Lightkey, go to the lighting computer and look for the test
   message there. Relay's text tells you where to look.
5. Open **Fire cues**. Press one harmless cue, once.
6. Ask the person at the stage what changed. Write down the cue and the answer.
7. Close the lighting program, then press the same cue. For a program that
   answers, Relay should show an error. For Vista or Lightkey, Relay may show
   nothing at all.
8. Open the lighting program again. Relay does not send the missed cue later.
   The operator decides which cue is right now.

::: note
QLC+ must be in operate mode. In design mode it ignores a press, and
Relay cannot see that.
:::

### Before you press a cue again

Relay sends each press once. If you are not sure that it worked:

1. Look at the stage, or ask someone who can see it.
2. Look at the lighting program. Is the cue running?
3. Think about what a second press does. Many cues switch between on and off,
   so a second press can undo the first.
4. If the stage did not change and the cue is not running, press once more.
5. If that fails too, run the cue from the lighting program.

## Lights: take over, then give back {#dmx-takeover-check}

DMX is the signal that sets the level of each light. The **DMX network** page
can send it over the network and take the lights over from the
lighting desk. Practise this on a separate test rig first: one network
gateway (the box that turns network data into DMX) and one or two lights that
are not in use. Do not use the main rig until the test rig has passed.

1. Set up the test desk so that the lights are at a level you can recognise.
2. Open **DMX network**. Choose the **Protocol** and the **Universe** of the test
   rig, then press **Watch this universe**. A universe is one group of up to 512
   DMX channels. It should show **Receiving**, with a row of bars for the levels.
3. Under **Snapshots**, type a **Name** and press **Capture what is on now**. The
   snapshot appears in the list. Press **Use as house lights** next to it.
4. Change the desk to a different level. Press **House lights**, read the
   question and confirm.
5. The lights should change to the look you saved. The page should say "Relay is
   sending" and its name.
6. Press **Blackout** and confirm. The lights should go out.

::: warning
If the lights do not go out on Art-Net, the gateway may be combining Relay with
the desk and taking the highest level. Set the gateway to "latest takes
precedence" (LTP), or use sACN, where Relay's priority decides. Do not rely on
**Blackout** until you have seen it work.
:::

### Give the lights back to the desk

Do these in order. The desk must be ready before Relay lets go.

1. At the desk, bring up the look that the room should have.
2. In **DMX network**, check that the universe says **Receiving**. Check that the
   levels are the desk's: move one fader and watch the bars change. While Relay
   is sending, the bars still show what comes in from the desk, not what Relay
   sends.
3. Press **Release to the console**.
4. The page should say "The console has the lights." Look at the real lights as
   well. That sentence means only that Relay has stopped sending.

Relay never releases the lights by itself while it is running, and it never
brings a look back by itself after a restart.

### Write down what your equipment does

When Relay stops sending, the gateway and the lights decide what happens. It
depends on their own settings, so Relay cannot tell you. Test it:

| Test | What the gateway does | What the lights do |
|---|---|---|
| Release, with the desk sending | | |
| Release, with the desk off | | |
| Pull the network cable from the gateway while Relay is sending | | |
| Pull the DMX cable from the first light | | |
| Stop the **DMX network** module while Relay is sending | | |

Common answers are "holds the last level", "goes dark" and "goes to a saved
look". Fill in what you see, not what the manual says. Put the
cables back after each test and wait for **Receiving**.

## Power: a walk-through that switches nothing {#power-walkthrough}

A power sequencer switches equipment on and off in a safe order. The **Power**
page controls Furman sequencers. Relay does not know what is plugged into an
outlet, so your labels matter more than the screen.

Ask a person who does not normally run the system to do this. They must not
press **On**, **Off**, **Sequence on**, **Sequence off** or **All off**.

1. Open **Power**. Point at the row for each unit, such as **Furman primary**,
   and then at the real unit in the rack.
2. Read the label on each cable at the back. For **DELAY 1**, **DELAY 2** and
   **DELAY 3** on each unit, say what would lose power.
3. Find the approved order for switching on and off. It should be written at
   the rack. Read it aloud. Usually amplifiers are last on and first off.
4. Say who may approve a power change during a service.
5. Find the power switch and the key switch on the unit. Say how to switch the
   system on by hand, with no Relay.

If a label is missing or two people disagree, stop there. Fix the labels
before anyone switches power from Relay.

### When the page and the rack do not agree

| What you see | What it means | What to do |
|---|---|---|
| **not answering** | Relay has lost the link. The outlets stay as they were. The page keeps showing the last state it knew, which may be old | Look at the lights on the unit. Check the cable, the serial server and DIP switch 8 |
| **key switch:** | Someone has set the key on the front panel away from REMOTE | Find that person first. Turn the key to REMOTE only if they agree |
| **forced off** | The unit's force-off input is active. Something outside Relay, such as a fire panel, may be holding it off | Do not work around it. Find out what is holding it |
| **protection fault:** | The unit has protected itself | Leave it off and call your technician |

When the link returns, Relay only starts asking for the state again. It does
not repeat an old command. Still go to the rack and compare each outlet with
the page before anyone presses a button.

::: warning
If Relay says "The sequencer did not confirm it in time", the outlet
may have switched. Look at the rack before you press again.
:::

## Who decides {#playback-lighting-authority}

Relay does not replay a cue, bring back a lighting look, or switch power off and
on again to repair a fault. After any failure, a person looks at the real
equipment and chooses the next step. Keep it that way in your own procedures
too: do not write an automation rule that repeats a lighting or power command
when it fails.

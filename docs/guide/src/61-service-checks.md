# Service, paging and audience checks {#service-checks}

These checks cover the plan and slides, paging a parent, the captions link for
people outside the building, and the wireless mics.

Do them with nobody in the room, or before doors open. Use made-up names and
codes. Never page a real family as a test.

Before you start, write down who does each job:

| Job | Name | How to reach them without Relay |
|----------------------------------|----------------------------|--------------------------------------|
| Runs Services LIVE | | |
| Runs ProPresenter | | |
| Front of house sound | | |
| Backstage mics | | |
| Kids room lead | | |
| Checks the public captions link | | |

## Service planning {#planning-rehearsal}

This check uses **Planning Center**, the **crew page**, **ProPresenter** and
**Song key out**. Skip the parts you do not use.

### Last-minute changes to the team

Relay reads the plan from Planning Center. It does not tell anyone when a
person declines, and it does not look for a replacement. Planning Center does
those jobs, so check its settings there.

1. In Planning Center, check who is told when someone declines, and whether
   your teams may arrange their own replacements. Write down the person who is
   told.
2. In a **test plan**, swap one person for another.
3. Wait. Near a service Relay reads the plan again about every 30 seconds.
   At other times it can take five minutes.
4. Ask the new person to sign in and open the crew page. They should see their
   position and call time. Their Relay account must be linked to their Planning
   Center person. The person who was taken out should no longer see them.
5. Check anything that follows the position: the mic card on **Wireless mics**
   and the names on the rundown.

### Old or current information on a phone {#crew-old-data}

A phone that cannot reach Relay may show less, or may show the last thing it
read. Turn off Wi-Fi on one phone and look:

| Where | What it shows without Relay |
|---|---|
| Crew page in a browser, opened or reloaded | "You're off the church Wi-Fi", the time it was saved, and only that person's position, call time and service time. No plan, team list or checklist. |
| Relay crew app | The last day, plan and checklists it read, with "Relay could not be reached. Check that this device is on the church Wi-Fi." The app does not say how old they are. |

::: warning
In the crew app, that message means **the plan below it may be old**. Do not act
on a change until the message has gone.
:::

Agree on one fallback before the service. We suggest one printed plan with the
team list, kept at the booth. Write the time it was printed on it. Collect it
and destroy it afterwards, because it holds names.

### Who moves Services LIVE {#who-moves-live}

**Services LIVE** is the part of Planning Center that shows which item is
running. One person controls it at a time. Relay acts as the person whose
Planning Center token was saved in it, so that person's name is the one shown.

Do this before anyone taps **Next** on a panel:

1. Name one controller for this service. Tell everyone else not to press.
2. In Relay, open **Planning Center**, then **Service**. While the service is
   running it says "LIVE", the item, and "run by" with a name. That person has
   control.
3. If it should be Relay, press **Take control**. If someone holds it already,
   Relay asks "Take control from *their name*?". Speak to that person first.
4. Press **Next**, then **Previous**. The item should move in Planning Center
   and on the panel.
5. Now rehearse the fallback. Press **Release** in Relay. The controller opens
   Services LIVE in Planning Center on their own device, takes control there
   and moves one item.

Relay never takes control by itself, even when **ProPresenter drives Services
LIVE** is ticked. If nobody holds control, nothing moves, and **Recent moves**
says so.

### The exact arrangement

An **arrangement** is the order of a song's parts, such as verse, chorus, verse.
The same song can have several.

1. Open **ProPresenter control**, then **Playlist**. Press **Check this
   playlist**. Nothing should say "NOT FOUND". "Could not check" means that
   ProPresenter was slow: press it again.
2. For every song, press **Slides**. Compare the order with the chart the band
   has. **Matched**, in the next step, means the right song. It
   does not prove the right arrangement, so a person must look.
3. On the **ProPresenter** page, under **Planning Center link**, press **Match the plan now**. For a row that
   says **No match** or **Several fit**, press **Pair** and choose the
   presentation yourself.
4. Open the **Check** tab and press **Run the check**. Read every **Fail**.

### Slide-note tags at show speed {#tags-at-speed}

A **tag** is a command typed in a slide's notes. See
[Slide-note tags](#propresenter-tags).

Walk through the notes at the speed you will use on the day. Include one place
where you move quickly through several slides, and one where two slides in a
row have the same tag. Watch the tag panel on the **ProPresenter** page.

| What happened | What you see |
|---|---|
| Applied | A line in **What ran**, with the time and the result. |
| Rejected | A red line in **What ran** with the reason. A tag Relay cannot read is a **Warning** while the slide is up. |
| Skipped | **No line at all.** |

A tag is skipped on purpose in two cases. The slide left the screen before it
had been up for about a second and a half, or the slide has the same tags as the
one before it. If you expected a line and there is none, check those two first.

**What ran** shows only the last eight lines, so look as you go.

### The song key after the link drops {#song-key-drop}

**Song key out** sends the key of the current song to the vocal effects. If the
**rtpMIDI** link (MIDI sent over the network) is down when a song starts, that
key is lost. Relay does not send it later, because by then it could be the wrong
song.

1. Put a song up. The key should change **on the receiver**.
2. Unplug the receiver's network cable. Wait until **Song key out** says
   "rtpMIDI: waiting for it" or "not reachable".
3. Put up a song in another key. The page should say "Not sent: rtpMIDI is
   down." after the key.
4. Plug the cable back in and wait for "rtpMIDI: connected". The receiver
   should still show the old key.
5. Look at which song is up **now**. Type its key in the box and press **Send
   key**.
6. Read the key on the receiver. That is the only proof.

::: warning
Relay can need up to about 45 seconds to notice a pulled cable. Until then the
page still says "connected" and a key can be lost with no message. After any
network trouble, check the receiver.
:::

::: note
**Send key** with an empty box sends the last key again. That is not always the
current song's key. If the page says that the current song has no key, or that
its key is "not one Relay reads", the last key belongs to an earlier song.
Typing the key is safer. It goes to every output that is set.
:::

### Planning sheet

| Check | Result | Checked by |
|--------------------------------------------------|-------------------------|-------------------------|
| We know who is told when someone declines | | |
| A swap reached the new person's phone after ... minutes | | |
| Printed plan is at the booth, printed at ... | | |
| LIVE controller today | | |
| Controller moved an item in Services without Relay | | |
| Every song's slide order matches the chart | | |
| Applied, rejected and skipped tags were recognised | | |
| Key confirmed on the receiver after a resend | | |

## Paging a parent {#parent-paging-check}

A kids worker presses a child's name, and the child's **security code** goes to
a ProPresenter message. The child's name is never shown to the room.

### Choose how it works

Open **Parent paging** and look at **When a kids worker pages a parent**.

**Start with "Wait here until the operator presses Show".** This is the setting
Relay comes with. The others are for later, when both teams know the job.

| Setting | Who puts the code on screen | Who takes it down |
|---|---|---|
| Wait here until the operator presses Show | Booth, with **Show** | **Parent arrived**, **Clear**, or the time limit |
| Put the code in the message; the operator shows it from ProPresenter | Booth, in ProPresenter | Booth, in ProPresenter. Relay only empties the code. |
| Show it on screen straight away | Nobody. It goes up at once. | **Parent arrived**, **Clear**, or the time limit |

The time limit starts when ProPresenter takes the code. A page that still waits
for the booth has no time limit.

### What the words mean

| Kids room sees | Booth sees | Meaning |
|---|---|---|
| Waiting for the booth | Waiting for you | Nothing is on screen. The booth must press **Show**. |
| Not on screen yet | Not on screen yet | Relay has not been able to give it to ProPresenter. It tries again every few seconds. |
| On screen | On screen | ProPresenter **accepted** it. |
| Sent to ProPresenter | In the ProPresenter message | The code is in the message. The booth must still show it. |

::: warning
"On screen" does not mean that anyone saw it. A screen may be off, or another
picture may cover the message. The booth looks at the **real screen** and says
"I can see it". Nobody can know that the parent saw it until the parent comes.
:::

### What a kids worker does

1. Press **Page parent**, check the code, then press **Page** and the code.
2. Look at the word under **Paged now**.
3. If it still says "Waiting for the booth" or "Not on screen yet" after one
   minute, call the booth. Do not page again: a second press makes no second
   page.
4. If the parent has not come after the time you agreed, use the fallback below.
5. When the parent comes, press **Parent arrived**.

**Agree the fallback now.** Fill this in and put it in every kids room:

| What we agreed | Write it here |
|--------------------------------------------------|--------------------------------------------------|
| Call the booth on (radio channel or phone) | |
| No answer from the booth: call | |
| Person who walks in to find the parent | |
| We stop waiting for the screen after ... minutes | |

Say only the code on the radio, never the child's name.

### Rehearse it

Use a test event in Planning Center Check-Ins with made-up children. Someone
stands where the congregation sits and reads the screen aloud.

1. **A normal page.** Page, then **Show**. The code appears once. No name
   appears anywhere in the main room.
2. **The parent comes.** Press **Parent arrived**. The code leaves the screen.
3. **Two rooms, one code.** Page a brother and a sister. The code appears once.
   It goes when both rooms press **Parent arrived**.
4. **ProPresenter cannot be reached.** Close ProPresenter, then page and press
   **Show**. Both sides say "Not on screen yet", with "Could not reach
   ProPresenter.". Practise the call to the booth. Open ProPresenter again: the
   code goes up by itself. If the parent already came, press **Parent
   arrived** *before* you open it.
5. **ProPresenter refuses.** Change **ProPresenter message** to a name that does
   not exist, and page. The page gives a reason. Put the name back.
6. **The time limit.** Set **Take a page down after** to 1 minute and show a
   page. After a minute the code is gone. Put the old number back.

### If Relay stops while a code is up {#paging-restart}

If you quit Relay normally, it first tries to take the code down. If the
computer crashes or loses power, it cannot. **The code stays on screen, and
Relay does not know about it after a restart.** The **Parent paging** page is
empty, and no old page comes back.

Rehearse it once, on a test computer or with nobody in the room. With a code
up, end Relay from the computer's task list. Start it again, then:

1. In **ProPresenter control**, press **Messages** in the clear bar at the
   bottom. You can also hide the message in ProPresenter itself.
2. Look at the real screen. The code is gone.
3. If you show messages from ProPresenter yourself, also open the message
   and empty the code. The old code is still in its text. If you show the
   message again without this, you show the old family's code.
4. Call each kids room. Ask who is **still** waiting for a parent.
5. Kids workers page those children again. Do not page anyone else.

Relay does not clear or repeat an old code by itself. It cannot tell whether the
booth showed that message on purpose, or whether the parent has already come.
Showing a page again after the parent has come would send them back for nothing.

### Paging sheet

| Check | Result | Checked by |
|--------------------------------------------------|-------------------------|-------------------------|
| Setting we use | | |
| Person who looks at the real screen | | |
| Normal page: one code, no name | | |
| Page pending: kids room called the booth after ... | | |
| Parent arrived: code left the screen | | |
| Time limit: code left the screen | | |
| Relay ended: booth cleaned up in ... minutes | | |
| Fallback card is in every kids room | | |

## The captions link from outside {#outside-link-check}

This check shows that people **outside** the building get the captions. It covers
the audience pages only. Setting up the link is in [Letting people watch from
anywhere](#remote-access).

You need two phones and one person to speak:

- **Phone A** uses mobile data. Turn its **Wi-Fi off**. This is the only way to
  test the public link.
- **Phone B** is on the venue's Wi-Fi and uses the room's own link from
  **Viewer links**.

Ten minutes before doors:

1. Start captions as you will for the service. Rehearsal mode cannot be used
   here, because it plays the same words every time.
2. On phone A, scan the QR code people will really use: on the slide, in the
   church app or in the livestream description.
3. Open the page you tell people to use and choose the language. Do the same on
   phone B.
4. Someone says a **new** sentence into the pulpit mic, such as "Today's test
   word is pineapple, and it is ten to nine". Use a new word each week, so that
   nobody mistakes old captions for new ones.
5. The sentence should appear on both phones, in the chosen language.

| Phone A | Phone B | What it means |
|---|---|---|
| Works | Works | Ready. |
| Fails | Works | The public link. Look at **Remote access**. |
| Works | Fails | The venue's Wi-Fi, or the room's link. |
| Fails | Fails | Captions themselves. Look at capture first, not at the link. |

A green dot on the page is good, but it is not enough. Only the new sentence
proves that captions arrive.

### Rehearse losing the link

1. With both phones working, disconnect the **internet** from the Relay
   computer. Keep it on the venue's network. If your captions use the internet,
   they stop on both phones too. That is expected.
2. **Remote access** should say "Lost the connection to Cloudflare. Trying
   again...". This can take a little while.
3. **Do not press Release this address, and do not enroll again.** The address
   is still yours.
4. Tell people in the room to use the room's link.
5. Connect the internet again and wait. Relay tries by itself, at most a minute
   apart.
6. When the page says **Connected**, the person with phone A does steps 2 to 5
   of the first list again. Only then say that the link is back.

### Outside link sheet

Do not write down who was watching. No names or phone numbers are needed.

| Check | Result | Time |
|--------------------------------------------------|-------------------------|-------------------------|
| Person who checks the public link | | |
| Page and language | | |
| New sentence on mobile data | | |
| New sentence on the venue's Wi-Fi | | |
| Link back after an interruption, checked on mobile data | | |

## Wireless mic pack check: a paper trial {#mic-pack-trial}

Relay shows battery, signal and warnings for wireless mics. It does **not** know
whether anyone has *heard* a mic. This trial finds out whether a list of
"heard" marks would help your team. Use paper for **four services**.

### The rules

- **Unchecked** is where every mic starts, at every service.
- **Heard** means a person listened to **speech** from that mic at front of
  house, on this service, with this pack on this person. A battery reading, a
  strong signal or a moving meter is never "heard".
- **Recheck** means it was heard, and then something changed.
- Go back to **Unchecked** when the person, the pack or the position changes, and
  when a new service starts.
- Nobody unmutes a mic because of this sheet. Front of house decides when.

### The sheet

Backstage fills in one copy and front of house fills in another. Do not
compare them until the end. Include packs with no network, such as in-ear packs.

| Position | Pack | Networked or manual | Unchecked, heard or recheck | Heard by | Time |
|---|---|---|---|---|---|
| | | | | | |
| | | | | | |
| | | | | | |

### Before doors

1. Open **RF monitor**. Press **Sweep the band**, and compare it with the venue
   baseline you saved in the empty room.
2. Press **Check before service**. It looks for a radio signal from each mic. It
   does not listen for speech.
3. Each person speaks a sentence. Front of house listens to one mic at a time
   and marks **Heard**.
4. Compare your two sheets with each other, with the **Mics** cards in Relay,
   with the crew checklist, and with the maker's own software or the receiver's
   screen.

### Two faults to act out

1. **A receiver nobody checked.** Leave one receiver out on purpose. Does the
   sheet show it before the service?
2. **A silent headset with a good signal.** Mute the headset or unplug it from
   the pack, and leave the pack on. The signal stays good. Did someone notice
   that there was no speech?

### Who watches during a sweep

A sweep takes about ten seconds and pauses the live meters. **RF monitor gives
no dropout alarm for a mic during that time.** Automatic scans for unknown
signals pause them too. So:

- Sweep before doors, not during the service.
- During the service, set **Scan for unknown carriers every** to 0, or accept a
  short gap each time and write that down.
- During a sweep, one named person watches the receivers: the **Wireless mics**
  page, or the receiver's own screen. Those readings come from the receivers
  and do not stop. Manual packs have no readings at all.

Write down who that was, and whether anything was missed.

### Decide after four services

| Service | Mics on the sheet | Problems the sheet found first | Problems the sheet missed | Work done twice | Minutes it took |
|---|---|---|---|---|---|
| 1 | | | | | |
| 2 | | | | | |
| 3 | | | | | |
| 4 | | | | | |

**Until then, do not ask for this in Relay.** Ask for it only if the paper found
at least one real problem that the cards, the crew checklist and the maker's
software had not shown, and both people kept filling it in. If the paper was a
copy of a list you already have, stop, and use the crew checklist.

Also write down whether anything went wrong during a sweep. If it did, note
whether a clearer message would have been enough, or whether you need a second
radio that keeps listening.

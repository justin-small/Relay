# Checking your signals: sound meters, camera numbers and the patch list {#signal-checks}

Relay shows signals that come from other products: a sound level, a tally light,
a patch list. This chapter tells you how to see that each one is right, and what
Relay cannot know.

::: warning
The sound meter steps were tested with the real programs (Open Sound Meter 1.5.2
and ProdMesh Remote RTA 0.8.0), on the same computer as Relay. Everything else
here was tested with made-up gear inside a computer. Try it all at a rehearsal
first.
:::

## Is the sound meter really receiving? {#meter-receiving}

**Open Sound Meter** and **ProdMesh RTA** send Relay a sound level over the
network. Something arriving is not the same as a level arriving, so Relay
tells you which it is. Open the module's page in the admin panel, or click
**Test connection** on its card on the **Modules** page.

| The page says | What it means | What to do |
|---|---|---|
| **listening** or **connected, waiting** | Nothing has arrived yet. | Check the other program is sending, and the address and port. |
| **cannot read it** | Something arrives, but Relay finds no sound level in it. | Look at the samples on the page. Check that nothing else sends to that port. |
| **no level** (ProdMesh only) | Messages arrive with other information, but no level or spectrum. | Check the analyser is measuring, and that it is in **Acoustic** mode. |
| **receiving** | Levels arrive now. | Nothing. |
| **readings lost** | Levels came before, and have stopped for more than five seconds. The page says how old the last one is. | Check the analyser and its microphone or input. |

A very quiet room still counts as **receiving**. Relay never treats a low level
as a missing one.

ProdMesh has two modes. **Acoustic** measures the room. **Program** measures a
mix, and its levels are not room levels. In Program mode Relay shows ProdMesh's
loudness on the module's page, and sends no level to boards.

None of this raises an alert, and none of it changes your calibration. For a
fault in the sound itself, use the analyser's own screen: it knows more than it
sends to Relay.

### Connect the program {#meter-connect}

For **Open Sound Meter**:

1. In Open Sound Meter, click the network icon at the bottom right. Click
   **Server**. Do this each time you open the program: it does not remember.
2. In Relay, open the **Open Sound Meter** page. Type `239.255.42.42` as the
   **Multicast address** and `49007` as the **Port**. Click **Save**.
3. Calibrate the microphone in Open Sound Meter. Until you do, the level in both
   programs can be far too high.

Use one measurement in Open Sound Meter. With two, Relay shows whichever spoke
last.

For **ProdMesh RTA**:

1. In ProdMesh, open **Settings**, then **API & Streaming**. Tick **Serve levels
   to other machines**.
2. In Relay, open the **ProdMesh RTA** page. Type the **Address** as
   `ws://192.168.1.60:8517/api/stream`, with your ProdMesh computer's own
   address. Click **Save**.

### Try it before you rely on it

1. Start the analyser. The page should say **receiving**.
2. Make the room quiet. The page should still say **receiving**.
3. Stop the analyser's measurement, but leave the program open. After five
   seconds the page should say **readings lost**.
4. Start it again. The page should go back to **receiving**.

## Camera numbers from Tally Arbiter {#camera-numbers}

**Tally Arbiter** is a program that tells tally lights which camera is on air.
It has a list of **devices**, one for each camera. Relay numbers cameras by
their place in that list: the first is camera 1, the second is camera 2.

So a number can move. If somebody adds a device at the top of the list, camera 1
becomes camera 2. A phone that was opened for camera 1 now shows a different
camera's tally.

These use Relay's camera numbers:

- a phone or tablet opened as a tally light for one camera;
- a camera an operator has chosen in the crew app or on the operator page;
- a caption panel that shows tally;
- the check that stops Relay moving a camera that is on program;
- the NDI tally list.

### Pin a number to one device

Pin a number when a phone or screen stays with one camera. You need permission
to change the Tally Arbiter settings.

1. Open **Tally Arbiter** in the admin panel. It should say **connected**.
2. Under **Pinned numbers**, type the **Camera number**.
3. Choose the **Device**. If two devices have the same name, use the **ID**
   (the code Tally Arbiter gives each device) to tell them apart.
4. Click **Pin number**. The number should appear in the list, marked
   **pinned**.
5. Put that camera on program. Its light, and no other, should come on.

A pinned number shows its own device or nothing. If the device is removed from
Tally Arbiter, the page says **unavailable** and screens show no camera for that
number. Relay never gives the number to another camera by itself, even one with
the same name.

To give the number to another device, pin it again. To let it follow the list
again, click **Unpin**.

::: note
- Numbers you do not pin still follow the list. If camera 2 is pinned, the
  second device in the list has no number of its own while it is not the pinned
  one. Pin it to a free number if you need it.
- A pinned camera can appear twice: once under its pinned number and once under
  its place in the list.
- Deleting a device in Tally Arbiter and making it again can give it a new ID.
  Pin the number again after that.
- Pinning holds the numbers from Tally Arbiter only. If ATEM or OBS also sends
  tally to Relay, its camera 1 and Tally Arbiter's camera 1 share a number.
- The phone app shows **Off** for a camera that is not there. Look at the
  **Tally Arbiter** page if a phone stays off.
:::

### Without Relay: connect the light to Tally Arbiter

A light that must work when Relay is off should listen to Tally Arbiter itself.
Its own web page and listener programs choose a camera by **DeviceId**, the same
ID as above, not by a number. Follow Tally Arbiter's guide to
[listener clients](https://github.com/josephdadams/TallyArbiter/blob/main/docs/docs/usage/sections/listener-clients.md).
Check the light after you add, remove or recreate a device.

## The patch list {#patch-list-checks}

The **Signal map** page compares your patch list with what Dante is doing now.
It needs the **Dante** module on. It only shows you things: it never changes a
patch, on the desk or on Dante.

### Two channels with one name {#ambiguous-names}

If two Dante devices each have a channel called `Kick`, Relay cannot tell which
one your list means. The line says **more than one match**, and the top of the
page counts it as **ambiguous**, not as received. Under it you see each match:
its device, address, switch port and who receives it.

1. Find the device you mean, by its address or switch port.
2. In the patch list, write the name as `Kick@StageBox-1`: the channel, then
   `@`, then the device.
3. Click **Save patch list**. The line should show one channel again.

If one of the two is an old box, take it off the network. A box marked **not
found by the last look** may already be gone. It leaves the list when
Relay misses it a second time.

### A list from a show file gets old {#re-export}

A list read from a desk's **show file** is the desk as it was then. The desk does
not tell Relay when someone patches it again. The page says which file the list
came from and when Relay read it. That is not when the desk saved the file.

After you change the patch on the desk:

1. Save the show on the desk and export it again.
2. In Relay, open **Audio Mixers** and read the new file under **I/O patch from a
   show file**. This works for Allen & Heath Avantis and dLive desks.
3. Open **Signal map**. It should say that a newer show has been read.
4. Click **Use this patch**. The file name and time should change.

::: warning
**Use this patch** replaces the whole list, with any line you typed yourself,
such as `Kick@StageBox-1`. Copy those lines first.
:::

### If you replace a box

- Give the new box the old one's Dante name, and check its channel names too:
  Relay matches by name.
- Keep only one of them on the network. Two with the same channel names are
  **ambiguous**.
- On the **Discovery** page, *Matched by name at a new address* means Relay
  could not read the box's **hardware address** (the fixed number that tells
  one box from another). It may be the old box or a new one. Look at the label
  on the box.
- Two boxes of the same kind and name, with no readable hardware address, can
  show as one box with two addresses.
- If the switch port is empty, Relay does not know it, or two boxes were listed
  at the same address. Follow the cable.

### Before you trust a Dante route {#dante-route-checks}

**Received** means a Dante receiver is set to the channel and says it found it.
It does not prove that sound is passing. Check the rest in **Dante Controller**:

1. In the routing view, hold the mouse over the mark where the two channels
   meet. The **tooltip** (the small box that opens) says what state the
   subscription is in and why.
2. Look at the clock view. There should be one leader clock, and every other
   device should follow it without errors.
3. Look at each device's **latency**: how long it waits so that late sound still
   arrives in time. If sound clicks or drops, check whether packets arrive later
   than that. More switches on the way need more latency.
4. Listen. Send a tone, or have someone speak, and check the meter at the far
   end.

### Scene safes and recall filters {#safes-filters}

Recalling a scene on the desk can change the patch. Two things stop that:

- A **safe** protects a channel or setting from every scene recall, until you
  take the safe off.
- A **recall filter** belongs to a scene. It says which settings that scene may
  change. Another scene can still change them.

Desks use these words in their own way, so read the desk's manual. Relay does
not read safes or filters. After you set them, recall the scene at a rehearsal
and check the patch on the desk.

### Networks run by Dante Domain Manager {#ddm-limits}

**Dante Domain Manager** (DDM) is Audinate's program for deciding who may change
a Dante network. Relay has no place to enter a DDM account, so:

- a device in a managed domain can refuse Relay's changes;
- a device may be missing from Relay's list, or have nothing but a name.

Make changes in Dante Controller, signed in to the domain. An empty list in Relay
does not prove that a managed device is missing.

## Try Relay's Dante changes on test gear first {#dante-test-gear}

::: warning
**Not tested.** Nobody has done this check yet. Do it on two spare Dante devices
and a switch that are not connected to your main system.
:::

1. Connect the two devices and the Relay computer to the spare switch. Both
   devices should appear on Relay's **Dante** page.
2. In Dante Controller, note what each receive channel listens to.
3. In Relay, change one receive channel. Dante Controller should show the same
   change. Relay should say it worked only after it has read the device again.
4. Click **Lock** for that channel. The button should say **Locked**, and you
   should no longer be able to change the channel in Relay.
5. Click **Locked** to unlock it, change it, then click **Undo**. Dante Controller should show the
   route from before.
6. Unplug one device and change a channel on it. Relay should say that it
   failed.
7. Write down the date, the models, their firmware and what you saw.

# Checking the stream, and looking back at a problem {#stream-and-alert-checks}

This chapter helps with two questions:

- Before a service: is the **right** stream going live?
- After a service: what stopped working, and when?

Relay only reads and tells you here. It never starts or stops a stream, never
sends an old alert again, and never switches equipment off.

## Check the stream you expect {#expected-stream}

A YouTube channel can have more than one live stream. If last week's stream was
never ended, the channel still says it is live, even when today's stream has not
started. So choose the stream you expect, and Relay checks that one.

You need the **YouTube** module, connected to the church's channel (see
[Connected accounts](#connected-accounts)). An Admin or Owner chooses the stream.
Everyone who can see the YouTube page can read the result.

### Choose the stream

1. Open the **YouTube** page. Under **Live & account** you see a card named
   **Expected stream**.
2. Click **Find scheduled streams**. The list **Stream that should go live** fills
   with the channel's upcoming streams.
3. Pick today's stream.
4. If Relay also follows the encoder, pick it under **Encoder that sends it**. An
   **encoder** is the program or box that sends the picture to YouTube, such as
   OBS Studio. Leave it on **None** if you are not sure.
5. Click **Save**. The card shows the stream's title, start time and what YouTube
   says about it.

Choose again for every service. If you change the start time in YouTube Studio,
choose **None** and save, then choose the stream again, so Relay checks at the
right time.

### Read the result

| The card says | What it means | What to do |
|---|---|---|
| **Not live** | YouTube knows the stream. It has not started, or is still being tested. | Before the start time this is normal. |
| **Live** | YouTube says this stream is live. | Open the link and look (see below). |
| **Ended** | YouTube says this stream is over. | Choose the next stream. |
| **Not found** | The channel has no stream with this ID. It may have been deleted. | Choose the stream again. |
| **Not verified** | Relay has no recent answer from YouTube. The reason is on the card. | Click **Check now** on the **Live status** card, or look in YouTube Studio. |

**Last check** is the time of YouTube's last answer. An answer older than 15
minutes counts as **Not verified**.

If another stream is live, the card names it: "Also live, and not the expected
stream". Do not stop it because of this message alone. Ask the person who runs
the stream first.

The encoder has two separate facts:

- whether it is **sending** or **not sending**;
- whether it is set to this stream: **Set to this stream**, **Another stream** or
  **Not verified**.

An encoder can send well and still send to the wrong stream. **Not verified** is
normal for an encoder that holds only a stream key (a secret code that says where
to send), because it does not say which stream the key belongs to.

::: note
Relay looks by itself from one hour before the start time until three hours
after, at most every 5 minutes when the stream is not live yet. Every Relay
shares one daily YouTube allowance, so it does not look more often.
:::

### Look at it yourself {#audience-check}

"Live" is what YouTube reports. It does not prove that people can see, hear or
read the stream. Do this check before each service:

1. Take a phone that is **not** signed in to the church's YouTube account. Use
   mobile data, not the church's Wi-Fi.
2. On the YouTube page, click **Open the expected stream**, and send that address
   to the phone.
3. Check that the title and the picture are today's.
4. Turn the sound up. You should hear the room, some seconds late.
5. If the stream should have captions, switch on **CC** in the player. Words
   should appear while someone speaks. If the player has no **CC** button, no
   captions are reaching the stream.
6. Write down the time and what you saw.

### Practise with a volunteer {#expected-stream-practice}

Do this once on a day without a service, with two unlisted test streams:

1. Make two streams in YouTube Studio: **Test A** and **Test B**.
2. Start **Test B** from the encoder. Leave **Test A** scheduled.
3. In Relay, choose **Test A** as the expected stream.
4. Ask a volunteer to open the stream that people should watch today, using only
   the YouTube page. They should open **Test A** and leave **Test B** running.
5. Note whether they found it, how long it took, and what confused them.
6. End **Test B** in YouTube Studio.

Keep a short list of the Sundays when this check found a mistake that the live
status alone did not show. If it finds none in a few months, you may not need it.

## Look back at a problem {#look-back}

The **Timeline** page keeps what changed for 14 days, also when Relay restarts.
Operators, Admins and Owners can open it.

1. Open **Timeline**.
2. Set the first list to **All kept**.
3. Tick **Errors and warnings only** to find the problem. Untick it to see when
   things worked again.
4. Choose a module in **Every module** to see only that one.
5. Click **Export CSV** to keep a copy.

### An alert that did not reach another product

This is for the **Alert events** module, which tells other products about alerts.
It sends each event once and never again later, because an old alert would
confuse people.

- When a **webhook** (a message to a web address) fails, the timeline says so,
  with the host name and the reason. A failure with the same reason is not
  repeated while the problem lasts.
- When it works again, one entry says so, and how many events were lost.
- **OSC** (a simple message over the network) has no receipt. Relay knows that the
  message left, not that it arrived. The receiver can be off and Relay still shows
  no error.

To check the whole path:

1. Open **Alert events** and click **Send a test event**.
2. Look at the receiving product. It must show the event.
3. If it uses OSC, this is the only proof there is. Do it before each big event.

The timeline never holds the full web address, because an address can contain a
password.

### The network: one switch, or the whole controller

With the **UniFi** module on, the timeline tells these apart:

- **The controller is away:** the entry says the UniFi module stopped working. The
  switches may be fine. Relay cannot see them.
- **One device is away:** the entry says "UniFi says ... is offline", with the
  device's name. Another entry says when it is online again.

The timeline does not flash anything. To get an alert, open **Network**, then
**Alerts and snapshots**. Each kind is off until you switch it on. One problem gives one
alert, after it has lasted for the time you set. An alert clears by itself when the
problem ends.

### A power failure in the night

With the **UPS monitoring** module on, read the entries from **UPS** in the order
they happened. (A **UPS** is a battery that keeps equipment running when the power
fails.)

| Entry | Meaning |
|---|---|
| is running on battery | The mains power failed. |
| has a low battery | The battery is almost empty. |
| stopped answering | Relay lost contact. The UPS may be off, or the network may be down. |
| is answering again | Contact is back. |
| has mains power again | The power is back. |
| Relay started watching it | Relay started, or reached the UPS for the first time, and nothing was wrong. The entry says which power it was on. |

The list **What happened** on the UPS page starts empty when Relay restarts. The
timeline does not.

::: warning
Relay cannot record anything while its own computer is off. A gap before
"Relay started watching it" can hide what happened. Look at the log in the UPS
itself too.
:::

When someone answers a UPS alert, it stops flashing and does not come back for
the same problem. If nobody answers, Relay raises it again after 5 minutes. A new
problem, such as a low battery after the power failure, always flashes again.

### Test the power alerts on real equipment {#ups-practice}

Do this on a day without a service, with nothing important on the UPS:

1. Plug a lamp into the UPS. Check that the UPS page says it is on mains power.
2. Unplug the UPS from the wall. The alert should flash and the timeline should say
   "is running on battery".
3. Unplug its network cable. The timeline should say "stopped answering".
4. Restart Relay, then connect the network and the power again.
5. Read the timeline from start to end. Check that you can tell the story from it,
   and that the times are right.
6. Write down the UPS model and anything that is missing.

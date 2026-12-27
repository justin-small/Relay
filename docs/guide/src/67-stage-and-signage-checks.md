# Check the stage timer and signage screens {#screen-checks}

Relay can tell you what it sent to a screen. It cannot see the screen. This
chapter shows how to check the **confidence display** (the screen that the
speaker reads) and the signage screens before people arrive, and what to do
when one of them stops.

## The stage timer

### What the stage sees when something breaks

| What the display shows | What it means | What to trust |
|---|---|---|
| Grey numbers and **Not hearing from Relay. This may be out of date.** | The display lost its connection. It counts on from the last time it heard from Relay. | The time is right unless the operator changed the clock since. New messages do not arrive. |
| **Relay restarted and cleared the clock.** | Relay stopped and started again. The clock and the message are gone. | The stopwatch, until the operator sets a new clock. |
| **Connecting to Relay** or **Not hearing from Relay.**, with **--:--** | The display was opened, or loaded again, and has not heard from Relay yet. | The stopwatch. |

A touch panel also turns its numbers grey and shows **not updating** next to
the name. After a restart it shows a stopped clock at 0:00, and does not say
why.

If the connection breaks without a clear end, for example when a cable is
pulled out, a browser display can take about 25 seconds to notice.

A message that you sent for a set time still disappears on time. A message that
**Stays for** **Until cleared** stays on the display until it hears from Relay
again.

### Before the service

1. On the **Stage timer** page, set a countdown of 5 minutes and press
   **Start**. The display should count down.
2. Send a message. It should appear under the clock.
3. Disconnect the display from the network for 30 seconds. The numbers should
   turn grey and the warning should appear. The numbers should keep counting.
4. Connect it again. The warning should disappear, and the display should show
   the same time as the **Stage timer** page.
5. Stand where the speaker stands. Check that you can read the warning, not only
   the numbers.
6. Tell the speaker what grey numbers mean, and who holds the stopwatch.

::: warning
Do not restart Relay to test this during a service. A restart clears the clock.
:::

### Keep a stopwatch ready {#stage-stopwatch}

Choose one person to be the timekeeper. They need a phone or a stopwatch, and a
place where the speaker can see them.

1. When you press **Start** in Relay, the timekeeper starts a countdown of the
   same length. If you add or take away time in Relay, tell the timekeeper.
2. If the numbers on the display turn grey, the timekeeper compares them with
   the stopwatch. If they agree, do nothing. The display is still counting.
3. If they do not agree, or the display is blank or cleared, **the stopwatch is
   right**. The timekeeper gives the hand signals you agreed before, for example
   at 5 minutes, at 1 minute and at the end.
4. To use Relay again, read the time that is left from the stopwatch. Type it in
   **Minutes** (1.5 is one and a half minutes), press **Set countdown**, then
   **Start**. The warning should disappear from the display.
5. Compare the display with the stopwatch once more. Then the speaker can use
   the display again.

## Signage screens {#signage-check}

### What the check of a web page tells you

When you save a web page under **Web & YouTube**, Relay asks the address two
questions and shows two answers:

- **Address** says whether the page answered. An **HTTP** number is the answer
  of the website: 200 means that it sent a page, 404 means that there is no such
  page.
- **Framing** says whether the website lets other pages show it. Signage shows a
  web page in a **frame**, a page inside a page. If the website refuses, screens
  skip it.

Relay asks from its own computer. The screen can have another network, an older
browser or no internet. So two good answers do not prove that the screen shows
the page.

Relay does not test an address on your own **private network**, for example a
page on a computer in the building. It says so. Check that page on a screen.

### Look at the real screen

Do this after you add a web page or a video, and before an event:

1. Add the item to the playlist and give it a short time, for example 10 seconds.
2. Go to the screen, or ask someone who is there to look.
3. Watch the whole playlist once. Every item should appear.
4. If an item is missing or blank, open **Web & YouTube** and press **Check
   again**. Read both answers.
5. If both answers are good, open the page in the web browser of that screen.
   If it does not open there, the problem is the network of the screen.

::: note
The **Signage** page shows what each screen reports. A screen that skips an item
goes on with the next one, and the page names the item after **Could not load**
until it plays again. A web page that loaded with an error inside it counts as
shown. Only a look at the screen finds that problem.
:::

## If something is wrong

| What you see | What to do |
|---|---|
| The display stays grey | Check its network, then load the page again. Loading it again loses the time until Relay answers, so read the stopwatch first. |
| **Relay restarted and cleared the clock** does not go away | Set a clock. The warning stays until you do. If you do not need a clock, load the page again. |
| **Relay got an error (HTTP 404)** | The address is wrong or the page was removed. Open it in your own browser and correct the link. |
| **This site refuses to be shown inside another page** | Ask the owner of the website to allow it, or use a picture of the page. |
| **Relay couldn't reach this address to check it** | Check the spelling and the internet connection of the Relay computer. |

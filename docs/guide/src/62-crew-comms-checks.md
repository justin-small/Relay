# Crew communication checks {#comms-checks}

These checks cover the **Intercom**, the **Remote intercom** and **Talkback**.
You need a director and people from two departments, such as cameras and sound.

Use only agreed test sentences. Do not record these checks, and do not write
down what people say in private. Write down only whether it worked.

::: warning
Always have another way to talk, such as radios, a wired intercom or hand
signals. Agree on it first. Everyone must know the words that mean
"move to the radios now".
:::

## Who hears each talk key {#who-hears}

A **talk key** opens your microphone to every channel you ticked **Talk** on. It
is easy to have one tick too many.

Fill in one row for each person who can talk:

| Person | Channels with Talk ticked | People who should hear it | Heard by all of them | Heard by nobody else |
|---|---|---|---|---|
| Director | | | | |
| Department 1 | | | | |
| Department 2 | | | | |

1. Each person opens the **Intercom** tab on the crew page and reads the line
   above the talk button: "Talks to:" and the channel names. It must match the
   sheet.
2. The director holds **Hold to talk** and waits for the word "Talking". Then
   they say "Test one, answer with your department".
3. Everyone who heard it answers by voice in the room or on the radio. Write
   down anyone who heard it and should not have.
4. Do the same from both departments.
5. Two people press at the same time, on the same channel. Read the result on both phones. It
   depends on the channel's mode:

| What the phone says | What to do |
|---|---|
| "Talking" | Speak. |
| "Waiting", and your place in line | Keep holding. You are not heard yet. |
| "Cut off", and a name with priority | Stop. That person has priority. |
| "Busy" or "Channel is full" | You are not heard. Let go and try again. |
| "Muted by an operator" | An operator must unmute. Use the other way to talk. |
| "Not allowed to talk here" | An admin must give you the right to talk. |

Speak only after you see "Talking".

## A stuck talk key {#stuck-key}

Relay ends talk by itself in these cases:

- The phone goes silent, for example because it lost the network: at once
  when the connection closes, or after about six seconds.
- Someone holds the key for ten minutes: "Talk limit reached".
- **Latch** is on and the channel has a **Latch limit**: "Latch limit reached".
  With a limit of 0, a latched key stays open.

Ten minutes is too long to wait during a service. Practise ending it by hand:

1. One person turns on **Latch** and puts the phone down.
2. The operator opens **Intercom** and looks under **Live**. The person's name
   is under **Talking**.
3. The operator presses **Release all talk**. The phone says "Released by an
   operator".
4. If the key opens again, press **Mute** in that person's row. Release does not
   stop a new press, but Mute does.
5. Press **Unmute** when the phone is fixed.

::: note
**Mute all** stops everybody, and stays on until you press **Unmute all**. Use it
only when you cannot find the open microphone.
:::

## A blocked microphone {#blocked-mic}

1. On one phone, block the microphone for Relay's page in the browser settings.
2. Open the **Intercom** tab and try to talk. The page says "The microphone is
   blocked. Allow it for this site in the browser settings, then try again."
   You can still listen.
3. Allow the microphone and try again. The phone should reach "Talking".
4. Unplug a headset while the page is open. The page says "The microphone was
   disconnected. Connect one, then press Talk."

Practise this on the phones your team really uses. The settings are in a
different place on each kind of phone.

## Remote crew {#remote-crew-check}

One person joins from outside on **mobile data**, with a headset on. Someone in
the building answers.

1. The remote person signs in at the church's remote address and presses
   **Connect audio**. Wait for "Audio connected." While it still says "Getting
   Talk ready...", talk does not work yet.
2. **Remote to building:** hold **Hold to talk** and say "Remote test, count to
   five". The person in the building repeats it.
3. **Building to remote:** the person in the building says another sentence. The
   remote person repeats it.
4. **Your own voice:** the remote person talks again and listens. They should
   not hear themselves come back.
5. **Change the network:** the remote person moves from mobile data to another
   Wi-Fi. Wait. Do not press anything.
6. When the page says "Audio connected.", do steps 2 to 4 again. A connection
   that is back is not proof that both directions work.

### Trouble on the link, or access taken away?

| What the phone shows | Meaning | What to do |
|---|---|---|
| "Lost the link to the church. Reconnecting..." or "Disconnected. Reconnecting..." | The link is down. The sign-in is still good. | Wait. The phone tries again by itself, at most 30 seconds apart. Use the other way to talk. |
| "Listening only. Talk is off because the microphone was not allowed." | The phone blocks the microphone. | Allow it, then press **Connect audio**. |
| "Sign in again." and the sign-in form | The sign-in has ended, or access was taken away. Waiting does not help. | Sign in once. If it is refused, call the operator. |
| "That username and password are not allowed to connect from outside." | A wrong password, or this person is not allowed from outside. The page does not say which, on purpose. | Ask an admin to look at **Remote crew**. Do not keep trying. |
| "The intercom is open in another tab. Reload to use it here." | Another tab is in use. | Close the other tab, or reload. |

An admin can rehearse the third row: open **Remote crew** and press **Sign out
remote phones**. The remote phone must go to the sign-in form, not to
"Reconnecting".

### Before you look for a fault in Relay

If the remote person hears nothing, or is not heard, check these first:

1. The right channels have **Listen** and **Talk** ticked on the phone.
2. The phone uses the microphone you expect. Relay has no list of microphones to
   choose from: it uses the one the phone or browser gives it. Tap the headset
   microphone while someone listens.
3. The **Remote connections** table on the **Remote crew** page. **Why** gives
   the reason the last connection ended.
4. The **Cloudflare bridge** card under **Health** on the **Intercom** page. If
   it has a problem, phones in the building still work.

## Talkback {#talkback-check}

**Talkback** turns speech on a comms channel into text that crew can read. It is
for comms only: the text does not go into the captions.

**Ask first.** Everyone on that channel must agree before you start it. You
can read this out: "We are about to turn what is said on this channel into text.
These people can read it: ... The sound goes to our transcription service. May
we start?" If someone says no, do not start that lane.

Choose one lane you are allowed to use. Starting a lane costs money while people
speak.

1. Open **Talkback**. Check who can read the lane: the ticked **Members**, and
   guests with its **Guest PIN**.
2. Press **Start** on that lane only, not **Start all**. It should say
   "listening".
3. Say "Talkback test, blue seven". The reader reads it back **to a person**,
   not only to themselves.
4. A guest types the PIN of this lane. They should see this lane and no other.
   Test a second lane's PIN too, if you have one. A lane without a PIN is
   closed to guests.
5. Press **Stop**. The reader's page says "Not listening". The old text stays on
   the page, so **the reader must look at that word, not at the text**.
6. The reader says aloud "Talkback has stopped", and uses direct comms.
7. Press **Start** again and say a new sentence. The reader confirms it.
8. When you finish, press **Stop**. If guests should not come back, set a new
   PIN. That also closes the page for guests who are reading now.

| The reader sees | Meaning |
|---|---|
| "Not listening" | The lane is stopped, or cannot hear at the moment. |
| "Reconnecting..." | This page has lost Relay. |
| No message, and no new text | Perhaps nobody is speaking. Ask on comms. |

::: warning
Never use Talkback for a safety call, or for a cue that must not be missed. Text
can be late or wrong. If it matters, say it, and wait for a person to answer.
:::

## Before every service

This short version takes about five minutes:

1. **Intercom**, **Health**: the cards say **OK** or **Idle**. **Idle** only
   means that there is nothing to measure yet.
2. The director talks to each department and each one answers.
3. The remote person and someone in the building each repeat a sentence.
4. If you use Talkback, the reader reads back a new test sentence.
5. Everyone repeats the words that mean "move to the radios now".

Relay's cards measure the connection. They cannot tell you that a person heard
and understood. Only an answer can.

## Comms sheet

Write no names of guests and nothing that was said, apart from the agreed test
sentences.

| Check | Result | Checked by |
|--------------------------------------------------|-------------------------|-------------------------|
| Other way to talk, and the words to move to it | | |
| Director heard by the right people only | | |
| Department 1 heard by the right people only | | |
| Department 2 heard by the right people only | | |
| Stuck key ended by the operator in ... seconds | | |
| Blocked microphone fixed by its owner | | |
| Remote: both ways, before the network change | | |
| Remote: both ways, after the network change | | |
| Remote: signed-out phone asked to sign in again | | |
| Talkback: everyone agreed | | |
| Talkback: reader noticed the stop after ... seconds | | |
| Kinds of phone and headset used | | |

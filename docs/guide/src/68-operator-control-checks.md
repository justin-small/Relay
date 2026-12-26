# Checking panel buttons and the Command Center {#operator-control-checks}

Panel buttons and the **Command Center** both ask another system to do
something. This chapter shows how to prove that the right thing happens, and
what to do when it does not.

## Panel buttons: test with someone watching {#button-target-check}

A panel button either presses a button in Bitfocus Companion or calls a
**webhook**. A webhook is a web address that starts an action when something
sends it a message.

Relay knows whether that address answered. It does not know whether the light, slide or
door changed. So you need two people: one to press, and one who can see the
result.

1. Agree on one harmless button. Ask the second person to stand where they can
   see what it changes. Stay in touch by phone or intercom.
2. In the operator panel, open **Panel buttons**. Check the button's **Name** and
   what it **Does**. If you change anything, press **Save** and wait for "Saved".
3. Say "pressing now". Press **Press now** once.
4. The page should say "Pressed." This means only that Companion or the webhook
   answered.
5. Ask the second person: "What changed?" Do not tell them what to expect. If they
   name the right thing, the button works.
6. Do the same from the real caption panel, because that is what people will use.
7. Write down the button, the result, the date and both names.

### When nothing changes

::: warning
Do not press again straight away. The first press may have worked late, or may
have worked where you cannot see it. Relay sends each press once and never
repeats it. A second press is a second action. On a button that switches
between on and off, it undoes the first.
:::

1. Ask the person at the target to look again.
2. Read the message in Relay and use this table.
3. Repair the cause.
4. Then press once more, with the person watching.

| Relay says | What it means | What to check |
|---|---|---|
| "Pressed." | The address answered. The fault is after it | Open Companion. Does its own button work? For a webhook, look at the system that received it |
| "It did not answer." | No answer came within 4 seconds. The action may still have happened | Look at the target first. Then check that the computer is on, and the **Address** |
| "It answered with an error." | The address is right, but it refused | For Companion, check **Page**, **Row** and **Column**, and that its HTTP remote control is on |
| "The address has moved; enter the new one." | The web address now points somewhere else | Enter the new address and save |
| "Save first." | You changed the button but did not save it | Press **Save**, then try again |

**Your fallback** is the target's own control: the button in Companion, or the page
of the system that the webhook calls. Make sure someone on duty knows how to
reach it.

### Which buttons need more than "Pressed."

Go through your buttons with the people who use them. For each one, ask: "If
this did not work, how would you know, and how soon?"

| Button | Who would notice | How soon | Is that soon enough? |
|---|---|---|---|
| | | | |

If the answer is "nobody" or "too late", do not put that action on a panel
button yet. Do it at the target, where you can see it. Tell us about the button
too. Relay does not report a target's state today, and your list shows where it
would help.

## The Command Center: ask a question first {#command-center-first}

In the **Command Center** you type what you want, and an AI model picks the
Relay tool that does it. An AI app on another computer can use the same tools.
Start with a question that changes nothing.

1. Open **Command Center**, then **Chat**.
2. Look at the line at the top. "Model:" and a name means that the chat is ready.
   "The chat needs a Vercel AI Gateway key." means that an Admin must first save
   one on the **Credentials** page.
3. Open **Tools** and find `captions-status`. It should say **Reads**. Tools
   marked **Reads** never change anything. **Asks first** tools wait for a person
   to say yes. **Runs** tools make a small change without asking.
4. Go back to **Chat**. Under **What should Relay do?**, type
   `Are captions running?` and press **Send**.
5. The answer should name the tool that it used. Open **What it reads now** to
   see the facts. Compare them with the captions page.

::: note
A model can misunderstand you or describe a result badly. Believe the facts
under **What it reads now** and the module's own page, not the sentence.
:::

## Connect an AI app with a limited token {#command-center-client}

An AI app signs in with an [API token](#api-tokens). A token can do everything
that you may do, unless you limit it. Limit it.

1. Open **My account**, then **API tokens**. Press **New token**.
2. Say what it is for. Under **Expires after**, choose 30 days for a test.
3. Open **Limit what it may do**. Tick only these two:
   - **Command Center: Use Command Center and connect AI apps to Relay**
   - **Session: See session health and status**
4. Press **Make token** and copy the token. Relay shows it once. Do not paste it
   into a chat or an email.
5. In **Command Center**, open **AI connection**. Copy the address into the AI
   app. For Claude Code, copy the whole command and put your token in place of
   `<your key>`.
6. Ask the app to list its Relay tools. It should have `captions-status`. It should
   not have `captions-stop`, because the token does not allow it.
7. Ask the app whether captions are running. You should get the same answer as in
   the chat.

### If the app does not trust Relay

If your operator panel's address starts with `https`, Relay made its own
certificate. A certificate proves which computer you have reached. The app has
never seen this one, so it may refuse to connect.

1. Compare the fingerprint first, as in [Opening the operator
   panel](#operator-access). That proves that it is your Relay.
2. In the app's own settings, or in the settings of its computer, trust that one
   certificate.
3. Try to connect again.

::: warning
Do not turn off certificate checks for the whole app. That makes it trust every
computer, and it could then send your token to the wrong one.
:::

## Say no, and check that nothing changed {#command-center-deny}

Your team must be sure that **No** means no. Try it with a small setting, when no
service is on.

First check that Relay's rehearsal switch is off. Open **Automation** and look under
**Rehearsal mode**: **Only show what rules would do** must not be ticked. While it is
ticked, Relay asks no question at all, because it runs nothing that changes
anything.

1. Open **Appearance & tuning** and write down the **Default viewer font size
   (px)**.
2. In **Chat**, type `Set the caption text size to 60 pixels` and press **Send**. If
   the size is already 60, ask for another one.
3. The page should ask you, with **Yes** and **No**. Read exactly what it is asking.
   Press **No**.
4. The chat should show "The person said no."
5. Reload **Appearance & tuning**. The size must be the one you wrote down.
6. Open the **Audit log**. The entry for this request should start with "Not
   run:".

Now try the same from an AI app. Its token must be allowed to change settings,
so make a second one for this test:

1. Ask the app for the same change.
2. In **Command Center**, the question should appear under **Waiting for your
   yes**, with the name of the app. Some apps show the question themselves
   instead.
3. Press **No**. The app should get "Not run: the person said no."
4. Check the setting again. It must not have changed.
5. Ask once more, and let nobody answer. After one or two minutes the app should
   be told that nobody said yes. Nothing should have changed.
6. Revoke this second token under **My account**, **API tokens**.

Last, tick **Only show what rules would do** and ask again. The Command Center
should show "Rehearsal: nothing that changes anything is run." and only describe
the change. Clear the tick when you have finished: it also stops your
automation rules from running.

## When the Command Center does not work {#command-center-fallback}

You never need the Command Center to run a service. Everything it does is also on
an ordinary page.

| You wanted to | Go to |
|---|---|
| Start or stop captions | The operator panel's start and stop buttons |
| Send or cancel an alert | **Alerts** |
| Change a slide, camera, light or sound | The page of that module, or the equipment itself |

Before each service, ask each operator to do their most important action once
without the Command Center.

## Keep a person in charge {#operator-control-rules}

- A person answers every question. Do not set up anything that presses **Yes** for
  them.
- Do not give an AI app a token without a limit.
- Do not build an automation rule that sends a webhook again when it fails.
  Find out what happened first.

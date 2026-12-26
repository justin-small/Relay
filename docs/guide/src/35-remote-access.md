# Letting people watch from anywhere {#remote-access}

Normally, only phones on your venue's Wi-Fi can open the captions. **Remote
access** gives the viewer pages an internet address too, so people at home, in
an overflow room or on mobile data can follow along.

This is optional. Relay works fully without it.

## What you need

- **An enrollment code.** It looks like `ABCD-EFGH-JKMN`, and you get it from
  whoever set up Relay for you. Each code works once.
- **An operator account** with the Admin role.
- **An internet connection** on the computer running Relay. You don't need to
  change anything on your router or firewall.

## Step 1: Switch it on

1. In the admin panel, open **Modules** and switch on **Remote access**.
2. **Remote access** now appears in the menu, under **Output**. Open it.

## Step 2: Enroll

1. Type the enrollment code into **Enrollment code**. Capitals and dashes don't
   matter.
2. Press **Enroll**.

After a few seconds the page shows your link, for example
`https://k7m2p9qa.cloud.relaysystems.dev`, with a QR code. When it says
**Connected**, the link works from anywhere.

"Connected" means that this computer has reached Cloudflare. It does not prove
that captions arrive on a phone. Before a service, do the short check in [The
captions link from outside](#outside-link-check).

Put the link or the QR code on a slide, in your livestream description or in
your church app, just as you would a livestream link.

::: note
The link opens the same pages as the room's link: captions, translations and
the presentation screens. The admin panel is **never** reachable through it.
Your audio and your OpenAI key never leave this computer.
:::

## Switching it off, and releasing the address

- **Switching Remote access off** on the Modules page stops the link. Your
  address is kept: switch it on again and the same link works.
- **Release this address** gives the address up for good. Old links stop
  working. To get a link again you need a **new** code, and you get a
  **different** link.

## If it doesn't connect

| What the page says | What to do |
|---|---|
| "That enrollment code isn't right" | Check the code and type it again. |
| "That enrollment code has already been used" | Each code works once. Ask for a new one. |
| "Couldn't reach Relay's cloud" | Check that this computer is online. |
| "Connecting to Cloudflare…" | Wait a few seconds. |
| "Lost the connection to Cloudflare. Trying again…" | Wait. Relay keeps trying on its own, at most a minute apart, and your address is safe. If it lasts, check the internet connection and any firewall that blocks outgoing connections. |
| "cloudflared is missing from this install of Relay" | Reinstall Relay. Your address is kept. |
| "Relay's cloud no longer knows this install: its address was released." | This is the only one that needs a new code. Press **Release this address** to get the enrollment box back, then enroll with the new code. You get a **different** link, so change it everywhere you shared it. |

::: warning
Do not press **Release this address** to repair a connection. It gives your link
up for good, and every slide, QR code and post with the old link stops working.
:::

While Remote access is off, or while the internet is down, the room's own link
keeps working as normal. People in the building can use that one, on the
venue's Wi-Fi. Captions that need the internet stop on both links.

After the link comes back, someone with a phone on **mobile data** must open it
and see a new sentence before you tell people that it works.

## Remote intercom (Intercom remote module)

The **Intercom remote** module (off by default; it needs Intercom and Remote access) lets crew you choose talk on the
intercom from outside the building. On the **Remote crew** page an admin marks each person *remote allowed*;
everyone else is refused from outside even with a valid account. Allowed people sign in at your remote address with
their own Relay login and get the same channels and rights as on site.

Remote phones connect to Cloudflare, not to this computer. Relay's cloud holds the Cloudflare key, so it is never on
this computer or on a phone, and the connection is outbound only. If the internet goes down, remote phones see "Lost
the link to the church" and Relay retries on its own (1, 2, 4, 8, 16, then every 30 seconds); local phones are not
touched. Through the remote address the module reaches only its own sign-in and socket; the rest of the intercom and
the admin panel stay off it.

The audio bridge between the local intercom and Cloudflare carries each channel a remote phone listens to on a lane
of the main audio bus, which the **Remote crew** page sets up under its feeds.

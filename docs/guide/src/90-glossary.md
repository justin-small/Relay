# Glossary {#glossary}

**Admin token**
: The shared password Relay 2.0 used for its operator panel. After an upgrade
  you type it once, to create the first account (the Owner). After that, Relay
  never accepts it again.

**Role**
: What a person may do in Relay: Member, Viewer, Operator, Admin or Owner,
  from least to most. A Member cannot open the operator panel; it signs in
  only to use features such as sending alerts.

**Trusted device**
: A browser that an admin has marked as trusted, such as the sound booth
  computer. A person can sign in there with a PIN instead of a password.

**API key**
: A secret code, like a password, that lets Relay use OpenAI. Everything done
  with it is billed to your OpenAI account.

**Ambiguous (Signal map)**
: More than one Dante channel has the name in the patch list, so Relay does
  not choose one.

**API token**
: A secret code a script or program uses to reach Relay's API as you. It is
  shown once, can expire, and can be revoked. See [API tokens](#api-tokens).

**Armed**
: A target language that is switched on while capture is stopped. It goes
  live when you press **Start capture**.

**Arrangement**
: The order of a song's parts, such as verse, chorus, verse. One song can
  have several.

**Auto-recharge**
: An OpenAI setting that charges your card automatically when your credit
  runs low.

**Bitfocus Companion**
: Free software that turns a Stream Deck or similar button panel into a
  control surface for many kinds of equipment, including Relay.

**BOOT button**
: A small button on the back of a caption panel. Hold it for 5 seconds to open
  the panel's setup network, or 15 seconds to erase it.

**Browser source**
: A layer in OBS, vMix or ProPresenter that shows a web page over the video.
  Relay's broadcast overlay is added as one.

**Caption panel**
: A touch screen that shows Relay's captions on a wall or a desk. See Part 5.

**Capture**
: Relay listening to the sound source and sending it to OpenAI. It runs from
  **Start capture** to **Stop**, and is billed for that whole time.

**Certificate**
: A small file that proves to a browser which computer it is talking to.
  It makes the `https://` connection to the operator panel possible.

**Chroma key**
: A switcher effect that makes one colour (usually bright green) see-through,
  so what is behind it shows. Used for the overlay's **Chroma green** output.

**Clipping**
: Sound so loud that its peaks are cut off. It makes speech hard to
  recognise. The **CLIP** light in the panel shows it.

**Clone**
: A copy of a project made with git. You can update it later with one
  command.

**Command Prompt**
: The Windows window where you type commands.

**Confidence display**
: A screen that faces the stage, so that the speaker can read the clock and
  messages.

**Connection (Companion)**
: One device or program that Companion controls, with its own settings.

**Dante Domain Manager (DDM)**
: Audinate's program for deciding who may change a Dante network.

**dBFS**
: Decibels below full scale: how loud a digital sound is. 0 is the loudest
  possible. Lower numbers, such as −18 or −40, are quieter.

**Developer modules path**
: A Companion setting that points to a folder of modules you add yourself,
  such as the Relay module.

**Device ID (Tally Arbiter)**
: The code Tally Arbiter gives each device. It stays the same when the list
  order changes.

**DMX, universe**
: The signal that sets the level of each stage light. A universe is one
  group of up to 512 DMX channels.

**Enabled**
: A target language whose switch is on. It is **armed** while capture is
  stopped and **live** while capture runs.

**Encoder**
: The program or box that sends the picture and sound to a streaming
  service, such as OBS Studio.

**Environment variable**
: A named setting, such as `RELAY_DEMO`, given to a program when it starts.

**Expected stream**
: The one YouTube stream you say should go live. Relay checks that stream,
  not just any stream on the channel.

**Feedback**
: In Companion, a rule that changes how a button looks, for example green
  while capture runs.

**Fingerprint (SHA-256)**
: A long code that is unique to one certificate, such as `D0:63:EE:F2:…`.
  Comparing it with the one Relay printed proves you reached your own Relay
  computer.

**Firmware**
: The software inside a device.

**Frame**
: A web page shown inside another page. Signage shows web pages this way,
  and a website can refuse it.

**GitHub**
: The website where Relay's files are published.

**H.264, H.265 (HEVC)**
: Two ways to compress video. Every current browser plays H.264. Many cannot
  play H.265.

**Hard spend limit**
: An OpenAI setting that stops requests once your monthly spending reaches
  an amount you choose.

**Hostname**
: A name for a computer, such as `relay.local`, that can be used instead of
  its IP address.

**HTTP number**
: The short answer code of a website. 200 means that it sent the page; 404
  means that there is no such page.

**HTTPS**
: The secure, encrypted kind of web address, starting `https://`. The
  operator panel uses it.

**IGMP snooping, IGMP querier**
: Switch settings for multicast. Snooping sends multicast only to the switch
  ports that ask for it; the querier is the one switch or router on a network
  that keeps asking who wants it. Snooping without a querier stops multicast
  after a few minutes.

**IP address, LAN IP address**
: The number that identifies a computer on a network, such as
  `192.168.1.50`. The LAN IP address is the one on the local network.

**Kiosk display**
: A screen nobody touches, such as a lobby TV. Relay's **Screen** link is
  made for it.

**LAN**
: Local area network: the network at the venue, wired or Wi-Fi.

**Lane (Talkback)**
: One comms channel that Talkback turns into text, with its own readers and
  PIN.

**Latch**
: An intercom button that keeps your microphone open without holding the
  talk key.

**Live**
: A target language with an open connection to OpenAI, being translated and
  billed right now.

**Log**
: The messages Relay writes while it runs. Open them with **Open logs folder** in the Relay menu.

**LTS (long-term support)**
: The stable version of Node.js that most people should install.

**Luma key**
: A switcher effect that uses a black-and-white *key* picture to decide what
  is see-through: white shows the *fill* picture, black shows the video
  behind. Used for the overlay's **Key matte** output on an ATEM.

**Module**
: An add-on that teaches Companion how to control one kind of equipment.

**Module package (.tgz)**
: A whole Companion module packed into one compressed file, added with
  **Import module package**.

**Multicast**
: Network traffic sent once to every device that has asked for it, such as
  Dante discovery and NDI. It needs IGMP snooping on the switches.

**NDI**
: A way to send video and sound over a normal network.

**Network port**
: A physical connection to a network: the built-in Ethernet, a USB or
  Thunderbolt Ethernet adapter, or Wi-Fi. Not the same as a **Port** number.
  See [Using more than one network port](#network-ports).

**Node.js, npm**
: Node.js runs JavaScript programs outside a browser. npm installs the parts
  they need. Needed only to build the Companion module yourself, for
  Companion 3.

**ONVIF**
: A common standard that lets programs find and move network cameras.

**OpenAI Platform**
: OpenAI's pay-as-you-go service for programs, at platform.openai.com. It is
  separate from a ChatGPT subscription.

**Operator panel**
: The web page where you control Relay, at `https://<address>/admin`.

**Organization**
: The OpenAI account that owns the billing, projects and keys.

**Organization verification**
: A one-time identity check that OpenAI requires for some models.

**OSC**
: A simple network message used by show equipment. It gives no receipt, so
  the sender cannot tell whether it arrived.

**Personal Access Token**
: A pair of codes, an application ID and a secret, that lets Relay use Planning
  Center as the person who made it. Treat it like a password.

**Pinned number**
: A camera number fixed to one Tally Arbiter device.

**Planning Center Services**
: Software many churches use to plan their services. Relay can follow today's
  service in it and show it on caption panels.

**Port**
: A numbered door on a computer that a program listens on. Relay uses 80 for
  viewers and 443 for the operator panel. See also **Network port**.

**Prepaid credit**
: Money paid to OpenAI in advance and used up as Relay runs.

**Preset**
: In Companion, a ready-made button you drag onto a page.

**Private network**
: The network inside your building, which the internet cannot reach.

**Project**
: A folder inside an OpenAI organization with its own keys, usage and limits.

**QR code**
: A square barcode that a phone camera turns into a link.

**Rate limit, usage tier**
: How much you may use OpenAI per minute. The tier rises with the total you
  have paid, and sets the rate limit.

**Recall filter**
: A scene's own list of what it may change.

**Rehearsal mode**
: Relay showing made-up captions, without connecting to OpenAI, at no cost.

**Release**
: A tested version of Relay or of the Companion module, published on GitHub
  as ready-made files. The newest one is called the latest release.

**Restricted modules**
: A Companion 5 setting, under **Dangerous Features**, that allows importing
  module packages from another computer's browser.

**Revoke, rotate**
: Revoking a key deletes it so it stops working. Rotating means making a new
  key and revoking the old one.

**rtpMIDI**
: MIDI messages, such as a song's key, sent over the network instead of a
  MIDI cable.

**Run**
: One recording: everything from **Start capture** to **Stop**.

**Safe**
: A desk setting that protects a channel from every scene recall.

**Security code**
: The code Planning Center Check-Ins gives a family. Parent paging shows it
  instead of a name.

**Self-signed certificate**
: A certificate made on your own computer rather than bought from a company
  that browsers trust. Browsers warn about it the first time.

**Service mode**
: A setting for each caption panel: **Off**, **Show only**, **Control only** or
  **Show and control**. It decides whether the panel shows the Planning Center
  service and whether it can move it on.

**Services LIVE**
: The part of Planning Center Services that steps through a plan during the
  service. Whoever is controlling LIVE moves it to the next item.

**Service install**
: Relay on a Linux computer with no screen, run as a system service that starts
  with the computer. You use it from another device's browser.

**Setup code**
: A one-time code a service install prints, used to create the first account
  (the Owner) from another device. It stops working once the Owner exists.

**Session**
: One open connection to OpenAI. Relay opens one per live target language.

**SmartScreen, Gatekeeper**
: The Windows and macOS warnings about files downloaded from the internet.

**Source language**
: The language being spoken. Relay's is English.

**Spend alert**
: An OpenAI email sent when spending reaches an amount. It does not stop
  anything.

**Spare server**
: A second computer with Relay that copies the main one and takes over by
  itself when it stops. See [A spare server](#spare-server).

**Shared address**
: An IP address that belongs to Relay, not to one computer. The computer in
  charge, main or spare, answers at it.

**Stream Deck**
: A small panel of buttons with screens on them, made by Elgato, often used
  with Companion.

**State folder**
: The folder that holds everything that is yours: API key, settings, user
  accounts, certificate, blocked words, recordings, backups and logs. It is in
  your user folder, apart from the app, so updates never touch it. Open it with
  **Open state folder** in the Relay menu.

**Stream key**
: A secret code that tells YouTube which stream an encoder is sending to.
  Never share it.

**Subnet**
: One network's range of addresses, such as `192.168.1.x`. Each of the Relay
  computer's network ports should be on a different subnet.

**Substream**
: A second, smaller picture that many cameras can send at the same time as
  the main one.

**Sweep**
: One pass of the RF monitor's radio over the whole band. The live meters
  pause during it.

**System tray, menu bar**
: Where Relay's icon and menu live while it runs: the menu bar at the top right
  of a Mac's screen, or the notification area by the clock on Windows and
  Linux.

**Tag (slide note)**
: A command typed in a ProPresenter slide's notes, which Relay runs when the
  slide goes up.

**Talk key**
: The button that opens your microphone to the intercom channels you ticked.

**Tally**
: A light or border that shows which camera is on air.

**Target language**
: A language Relay translates into.

**Terminal**
: The macOS and Linux window where you type commands.

**Title-safe margin**
: A border around the picture kept clear of text, because some TVs crop the
  edges.

**Transcription**
: The words as spoken, written out in the same language.

**UPS**
: A battery that keeps equipment running for a while when the power fails.

**Variable**
: In Companion, a value from Relay, such as the session clock, that can be
  shown on a button.

**VLAN**
: A separate network carried on the same managed switch, kept apart from the
  others as if it had its own switch.

**Viewer link, viewer pages**
: The plain `http://` address you give the room, and the caption pages it
  opens.

**Webhook**
: A web address that starts an action when a program sends it a message.

**ZIP file**
: One compressed file holding a whole folder of files.

**Helper.** The Relay Helper, a small program on a show computer that does jobs
for Relay on that computer.

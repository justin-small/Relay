# A spare Relay server (#1136)

Two computers run Relay as a pair. One is **active** and is an ordinary Relay. The other is the **standby**: it copies the
active one and takes over by itself when that one stops. Nobody has to press anything, and nothing that connects to Relay has to
be told a new address. The user guide is `docs/guide/src/59-spare-server.md`; the test on two real computers is #1174.

The code is in `native/relay-server/src/spare/`. It is core, not a module: both ends are Relay.

## What happens, and how fast

| Event | What happens | After |
|---|---|---|
| The active computer crashes, loses power or its cable | The standby takes over | 10 s of silence, plus a start |
| Relay is quit there, or the computer shuts down | It says goodbye; the standby takes over | 5 s, plus a start |
| Relay restarts there (an update) | The standby waits for it to come back | takes over after 90 s |
| **Switch to the spare** | The active one stops, the standby takes a last copy and starts | a copy, plus a start |
| The old one comes back | It asks first, finds the other in charge, sets its own data aside and becomes the standby | at once |
| Power comes back to both | The one that was in charge goes on | 3 s of a reachable network; 120 s before the other one goes on without it |

Nothing switches back by itself. How long a start takes on a full install is not
measured yet (#1174).

## Who is active (`rules.rs`)

Two computers alone cannot tell "the other one is off" from "the cable between us is out". So each also asks a **witness**: the
router (TCP to 53, 80 or 443, or a ping; a refusal counts as an answer) and up to four addresses the operator adds. Without a
router or an added address, the link light of the port towards the other computer stands in.

- They exchange a **beat** every second.
- The active one steps down when, for 4 s (`FENCE`), it has reached neither the standby nor any witness: it is the one that is cut
  off. It does so only while the standby could take over (`armed`), so a dead router never stops a Relay whose spare is off.
- The standby takes over after 10 s of silence (`TAKEOVER`), and only while a witness has answered for 3 s (`STEADY`). The 6 s
  between the two are what keeps both from being active.
- Every takeover raises a **term**. If two active ones meet, the lower term steps down; on a tie, the higher id.
- A paired computer always starts as standby and asks the other one first, unless a takeover has just decided this start
  (`go` in `spare.json`).

`tests/spare_rules.rs` runs both sides through any order of crashes, starts, pulled cables, a dead router and switches.

**A known gap.** If the two cannot reach each other but both reach the witness (a fault inside a switch, a firewall rule, client
isolation), both are active until they meet. The one with the lower term then steps down and its data is set aside.

## Which network the link uses (`port.rs`)

The link is a traffic class of its own, `spare`, on the Network page. With a port chosen, each computer answers the link only at
that port's address and on loopback, and says that address in its beat. The other one dials it first, then every other address
it knows. Outgoing beats are not bound to the port.

A link that depended on one port would widen the known gap: a fault on that port alone looks to each computer like the other one
stopping, while both still reach the witness. So:

- After 2 s of silence (`QUIET`, before anything is decided) the link opens on every port. It goes back to the chosen port 60 s
  after the other one is heard again. If the port fails again within 60 s of that, the wait doubles, up to an hour.
- The class has no "do not run it" policy. The server refuses `strict` for it and ignores one written into `config.json` by hand.

## How everything keeps its address

- **The shared address** (`address.rs`). It belongs to neither computer. The active one adds it to the port that is on the same
  network, with a mask of one address, and takes it off when it stops being active. After it moves, a few packets to unknown neighbours make
  the system send ARP questions, which tell the network where the address is now. Relay puts it first in links, QR codes, the
  mDNS answer and what modules are told.
- **Changing a port's addresses needs permission.** The Linux service has `CAP_NET_ADMIN`. A Mac or Linux desktop needs one
  `sudoers` line for exactly two commands, which the page shows. Windows needs an elevated Relay. The page of the active one shows
  what is missing on **both** computers.
- **A standby passes connections on.** Its own viewer, panel and module TCP ports lead to the active one, so the spare's own address
  works too. TLS is passed through unopened. UDP is not passed on.
- **One panel key and certificate.** Both hold the same private key, and the certificate names both computers and the shared address.
  Pinned clients (phones, panels) go on unchanged. The certificate is made again once at pairing, so browsers ask once.
- **Helpers** learn the panel's public key from `welcome` and trust it from then on. An `addresses` frame tells them the shared
  address and both computers' own, which they try when the one they were paired with does not answer (`docs/helper.md`). Only a
  helper paired with a pin uses them; one on `ws://`, or without a pin, needs the shared address.
- Sessions, API tokens, pairings and panel records are in the copied database, so nobody signs in again.

## Pairing (`pair.rs`, `codes.rs`, `link.rs`)

1. An Owner makes a code on **Spare server** (`spare.manage`). It works once, for 10 minutes. Half of it is a secret; the other half is
   made from the panel's public key.
2. The new install's first page takes the main one's address and the code. It checks the key against the code *before* it sends the
   secret, so nothing in between can read it. An install that has accounts is refused.
3. The answer carries the panel key and certificate, the key that opens sealed settings, and a secret for the link.

The link is HTTPS on a port of its own (8447, or any free one), pinned to the shared key. Every request carries the secret. It serves `/beat`,
`/manifest`, `/file` and `/db`, and nothing else. `spare.json` holds the roles, the term and the sealed secret; it is owner-only and never copied.

**Either computer, if stolen with its keys, opens the secrets of both.** Modules keep sealed values inside `relay.db`, so sealing
each again for the other computer was not possible.

## Ending the pairing

| Where | What happens |
|---|---|
| **Spare server** page of the active one | The spare is told as soon as it is reached (`removed`). It moves its copy to `backups/was-spare-<time>` and starts as a new install |
| The spare: `--leave-pair`, or **Stop being a spare...** in the desktop app's menu | The spare says `left`, then does the same. The active one drops the pairing and keeps everything |

`Spare::leave` waits up to 6 s for the active one to hear it. If it does not, the active one goes on listing the spare until it is
removed there too. Leaving is refused on a computer that was in charge last or whose own data has not been replaced by a copy, since
that may be the only copy of the newest changes. `--leave-pair` is also refused while Relay runs on that computer, which it sees by
the link's port: a running Relay would write its own state over it.

A spare that leaves must never say `removed`: whoever hears that wipes itself.

## The copy (`files.rs`, `copy.rs`)

- Every 5 s the standby asks for the list of files (path, size, SHA-256) and fetches what differs. Each goes to a working folder,
  is checked and is then renamed into place.
- The database is a `VACUUM INTO` copy, checked with `integrity_check`. A small one is copied every round while it changes; a
  large one less often, up to 30 s apart. **Changes made after the last copy are lost in a crash**, not in a switch.
- Not copied: `recordings`, `mixreports`, `spllog`, `logs`, `backups`, `stt`, `ndi`, `lockouts.json`, key files and `spare.json`. Everything else is, so a new
  file costs disk space, not a missing file in a service.
- `config.json` is fitted on arrival: listen addresses stay this computer's own, network ports are matched by network and then by name, and
  sound devices by the pairs the operator gave. A chosen network port with no match is named as a problem of the spare. When a
  matching port appears, the settings are fetched and fitted again.
- Data a computer wrote itself is moved to `backups/before-spare-<time>` before a copy replaces it. The newest three are kept.
- An older Relay never goes on with a newer one's data. Update the spare first, then the main one.

## Who is told that something is wrong

- **The Spare server page and the pre-service check** show whether the spare answers, whether its copy is whole, and its problems.
- **Network alerts** have a kind `spare`, off until chosen like the others: the spare does not answer, is still copying, or would not
  take over everything. It is one problem however its cause changes, so its time goes on counting (`netwatch.rs`).
- **The desktop app on the spare** says in its menu, and in a notification while its window is hidden, that the main computer does
  not answer, and why this one has not taken over: no whole copy, or no witness (`Spare::alone`). It waits 13 s, or 93 s while the
  main one restarts, so that a normal takeover comes first.

## What it cannot do

- Open connections end, and each client connects again. Captions stop for the takeover and then start again if they were running.
- The room's sound must reach both computers (Dante, NDI, a split). The page names devices the spare does not have.
- Clients that go through the standby share its address, so sign-in lock-outs and rate limits count them together. Use the shared address.
- A serial cable goes to one computer. The spare names each saved connection whose serial port it does not have (`serial.rs`); there is
  no list that maps one name to another. Use a network serial server for gear both must reach.
- Take a switch between the two computers, not one cable: with a direct cable, one computer's failure also takes the other's link light.

## Ruled out

- **A takeover by a person.** This was the first design. The owner wants no hands in it.
- **One state folder on a network drive.** SQLite's WAL mode does not work there, and the drive becomes the thing that fails.
- **DNS only.** Most clients hold a typed address, and those that hold a name keep an old answer.
- **Copying rows, or both writing.** Merging edits is far more work than losing the last seconds of them.

# Sound desk on the Guition JC8012P4A1C

A full-screen **Sound desk** wall on the 10.1" panel can be paired with its desk, and is then a mixer. Split panes, Micboard and
the CrowPanel 7" stay read-only. What each desk allows, and what Relay cannot do yet, is in
[docs/desk-control.md](../docs/desk-control.md).

The [preview page](preview.html) shows the strips with sample data in a browser. It was made for the first version, so its
toolbar is not the one on the panel.

## Pair the panel

1. In Relay, turn **Audio Mixers** on and check that the desk is connected. For an Avantis, turn on AH-Net for the desk: it is
   how Relay reads faders, sends, meters and processing.
2. On the panel, choose the desk's wall (_Desk name_ wall 1) as the only feed and tap **Pair this panel**. It shows a code.
3. In Relay, open **Audio Mixers → Panels**. Check that the code is the one on the panel, choose what the panel may do, and pair it.

   | Access | The panel can |
   |---|---|
   | Monitor | watch the whole desk |
   | Mix | also move faders, mutes and sends |
   | Full | also set names, colours, assignments, preamps and 48V, and recall scenes |

The code lasts 10 minutes. The panel is paired with that one desk, and Relay checks the access on every change. Access can be
changed, or the panel unpaired, on the same page; an unpaired panel stops at once.

| The panel says | What to do |
|---|---|
| The code is too old | Tap **Pair again** |
| No longer paired | An operator unpaired it. Tap **Pair again** to ask for it |
| Relay's certificate is not the one… | Nothing was sent. Renewing the certificate with the same key does not cause this. If Relay was moved or reinstalled, tap **Pair again**; if not, find out why first |
| Paired with another sound desk | Choose that desk's wall, or tap **Pair again** to pair with this one instead |
| Relay did not answer | It keeps trying |

A factory reset clears the pairing and the banks. Unpair the panel in Relay as well.

## Panels set up with an API token

Earlier firmware used a form with a desk ID, a certificate fingerprint and a Relay API token. The form is gone. After the update:

1. Banks A, B and C are kept. The token is not used any more.
2. Pair the panel as above. The token is then erased from the panel.
3. **Revoke the token in Relay**, in the account that made it: erasing it from the panel does not stop a copy from working.

## Using the mixer

- **Strips.** Tabs for inputs, groups, mixes, FX, matrix, main, DCAs and mute groups, and the banks A, B and C. Tap a strip to
  select it. A `?` or `--` means the desk has not said: such a strip cannot be changed.
- **Mixing.** Hold **Hold to mix** until it says **Stop mixing**. Drag a silver cap and let go to set the level (−60 to +10 dB);
  tap **OPEN** or **MUTED** to switch it. It locks again after 60 seconds without a touch, when the layer, page or bank changes,
  when the panel is locked, and when Relay or the desk goes away.
- **Meters.** Shown when Relay has them, with the peak held. A clip lamp lights only on desks whose meters are dBFS.
- **Sends on faders.** Select a mix and tap **Sends**. The orange line names the mix, each strip shows its send's level, on or off
  and PRE or POST, and **Back to main mix** returns. Each panel chooses its own mix. Turn a send on before moving its level. One at -∞ is
  turned on by raising it. A drag goes no lower than -60 dB, so use **ON** and **OFF** to silence a send.
- **Channel.** Select an input and tap **Channel** for its preamp, dynamics, EQ curve, filters, delay and routing. Gain, pad, 48V and
  assignments can be set there where the desk allows it. The rest is view only.
- **Scenes.** Tap one and confirm.
- **Banks.** **Edit banks** changes them on the panel: up to 16 strips of any kind in each, in any order.

**Somebody else at the desk.** Each change says what the panel was showing. If the value has moved, Relay refuses it and says so.
Nothing is sent twice or after a reconnect. Names and colours are the exception: the last one sent wins. **Sent** means that Relay passed the change on; the strip moves
when the desk reports it.

Every change is in Relay's audit log with the panel's name.

# A spare server {#spare-server}

A **spare** is a second computer with Relay on it. It copies everything from
your main computer. If the main one stops, the spare takes over by itself in
about 15 seconds. Nobody has to press anything.

Browsers, phones, caption panels, printed QR codes and button boxes keep
working without a change, if you set up a **shared address** (below).

## What you need

- A second computer with the **same version** of Relay, or a newer one.
- Both computers on the same network, connected through a switch.
- The room's sound on **both** computers, for example through Dante, NDI or a
  split cable. Relay cannot move a USB cable for you.

## Pair the two computers {#spare-pair}

1. On the main computer, sign in as the Owner. Open **Spare server** under
   **System** and click **Make a pairing code**. You should see a code and an
   address. The code works once, for 10 minutes.
2. Install Relay on the second computer and open its operator panel. You should
   see **Set up Relay**. Do not fill in that form.
3. Under **Is this the spare computer?**, type the address and the code from
   step 1. Click **Make this computer the spare**. You should see a message
   that it is now the spare.
4. Go back to the main computer. **State** shows **Copying**, then **Ready to
   take over**.

::: note
Pairing makes a new certificate that names both computers. Each browser warns
about it once. Phones, caption panels and helpers go on as before. Check that
every helper shows **Connected** before you pair, so that it learns to trust
the spare.
:::

::: warning
The spare holds the same passwords and keys as the main computer. Keep it as
safe as the main one, and erase it before you give it away.
:::

## Set up the shared address {#spare-address}

The **shared address** is an extra IP address that belongs to Relay, not to one
computer. The computer in charge always answers at it.

1. Choose a free address on your network that the router does not give to other
   devices. If your devices already use the main computer's address, use that
   one. Then give the main computer another address in its network settings.
2. Type it in **Shared address** and click **Save**.
3. Relay may show a command and say that it may not use the address yet. Run
   that command once in **Terminal** on the computer it names. It lets Relay add
   and remove this one address. On Windows, start Relay as an administrator.
4. Use the shared address everywhere: in bookmarks, Companion and gear. The
   links and QR codes that Relay shows use it by themselves.

## Other settings

- **Extra addresses to check.** Before the spare takes over, it makes sure that
  it is not the one that lost the network. It asks your router. Add another
  device that is always on, in case the router is off.
- **Sound devices with different names.** If the sound device has another name
  on the spare, click **Add a pair of devices** and type both names.

## Try it before a service

Click **Switch to the spare**. Captions stop for some seconds and then go on
from the spare. The main computer becomes the spare. Click it again to change
back.

Then try the real thing: turn the main computer off. After about 15 seconds the
page should work again.

## What happens when the main computer comes back

It becomes the spare and copies everything from the computer that took over.
Relay does not change back by itself. Use **Switch to the spare** when it suits
you.

## What you may notice

- Captions stop while the spare takes over, then start again.
- Changes made in the last seconds before a crash can be lost. With a very
  large database it can be up to 30 seconds.
- Recordings and logs stay on the computer that made them.

## If something is wrong

| What you see | What to do |
|---|---|
| **Does not answer** | Check that the spare is on, runs Relay and is on the same network. |
| **Copying** for a long time | The first copy includes all media files. Wait, and check that the disk of the spare is not full. |
| **Network check: Does not answer** | Relay cannot reach your router. Add a device under **Extra addresses to check**. Without an answer the spare does not take over after a crash. |
| "There is no sound device called…" | Connect the device to the spare, or add its name under **Sound devices with different names**. |
| "The spare runs an older Relay than this one" | Update Relay on the spare first. |

To update Relay later, update the spare first, then the main computer.

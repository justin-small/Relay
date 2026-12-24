# Helpers: programs on your show computers {#helpers}

The **Relay Helper** is a small program you install on a show computer, such as
the one that runs ProPresenter or REAPER. Some jobs can only be done on that
computer itself. ProPresenter, for example, adds a song only by opening its
file. The helper does those jobs for Relay.

The helper connects to Relay by itself. You do not open any port on the show
computer.

## Install it

1. On the show computer, open the operator panel and go to **Helpers** under
   **System**.
2. Under **Install the helper**, download the installer for that computer:
   **Windows**, **Mac with Apple silicon** or **Mac with an Intel processor**.
3. Run it. The helper starts, and it starts again each time someone signs in.

::: note
The installers are not signed yet, so Windows and macOS warn you once. On
Windows choose **More info**, then **Run anyway**. On a Mac, open **System
Settings**, **Privacy & Security**, and choose **Open Anyway**.
:::

## Pair it with Relay

Pairing is how Relay learns that this computer may be trusted. It takes one
code, used once.

1. In the operator panel, open **Helpers** and click **Make a pairing code**.
   A code appears, with a command under it. The code works for 10 minutes.
2. On the show computer, open a command window:
   - **Windows:** open **Relay Helper command prompt** from the Start menu.
   - **Mac:** open **Terminal**.
3. Type the command exactly as **Helpers** shows it, then press `Return`. It
   looks like this:

   ```
   relay-helper pair ws://192.168.1.50 ABCD-EFGH
   ```

4. You should see **Paired**. Within a few seconds the computer appears under
   **Paired computers** with the status **Connected**.

If your operator panel's address starts with `https`, the command ends in
`--pin` and a long code. That code is the fingerprint of Relay's certificate (a
short proof of which server it is). Type all of it.

![The Helpers page with two paired computers.](images/admin-helpers.png){width=100%}

## Tell it where things are

- **ProPresenter.** Give the helper the port from ProPresenter's **Network**
  settings: `relay-helper port 50001` (use your own number).
- **REAPER.** Choose the folder for service projects:
  `relay-helper reaper --projects "D:\Services"`. Add
  `--template "D:\Services\Template.RPP"` to start each project from your own.

The running helper picks both up in a few seconds. **Can do** on the **Helpers**
page then shows what that computer offers.

## Let Relay reach ProPresenter through it {#helpers-propresenter}

Relay can follow and control ProPresenter through the helper, instead of
connecting to it across the network. Use this when Relay cannot reach that
computer, for example through a firewall or from another network.

1. Open **ProPresenter**, then **Settings**.
2. Under **Connection**, set **Reach it** to **Through the Relay Helper on**
   and the computer's name.
3. Click **Save**, then switch **Follow ProPresenter** on.

The line under **Reach it** says whether the helper is connected and whether
ProPresenter answers it. You do not enter an address or port here: the helper
already has the port.

## The list of computers

| Column | What it shows |
|---|---|
| **Status** | **Connected**, or **Offline** |
| **Last seen** | **Now**, or when the computer was last connected |
| **Can do** | The jobs this computer can do for Relay |

**Rename** gives a computer a clearer name. **Remove** disconnects it for good:
to bring it back, pair it again. Only people who can manage helpers see those
buttons.

## If something is wrong

- **The computer stays Offline.** Check that it is on, signed in, and on a
  network that can reach Relay.
- **"That pairing code is not right or has run out."** Make a new code.
- **It stopped connecting after Relay changed address.** The helper dials the
  address it was paired with. Make a new code and pair again with the new one.
  A new certificate alone needs nothing: the helper trusts Relay's key once it
  has connected with this version.
- **It stopped connecting after the [spare server](#spare-server) took over.**
  A helper paired with a command that ends in `--pin` finds the spare by itself,
  if it was connected once since you paired the spare. For any other helper, set
  up a shared address and pair it again with that address.
- **To check the helper itself**, run `relay-helper status`. It should say
  `running: true` and `paired: true`.

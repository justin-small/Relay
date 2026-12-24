# Connected accounts {#connected-accounts}

Some parts of Relay sign in to an account your church has at another service.
You press **Connect** and sign in on the service's own page. Relay never sees
your password. Instead the service gives Relay a **token**: a stored permission
that works like a key, and that you can take back at any time.

Today there is one **Connect** button that works this way: the one for
**YouTube**.

Only an Admin or an Owner can connect or disconnect an account. Relay writes both
in the audit log, with the account's name.

## YouTube

### What it asks for, and why

Google shows you the permission before you agree. Its wording is broad: it
covers managing your YouTube account, including editing and deleting videos.
Google has no smaller permission that lets an app schedule a live stream.

Relay uses it to:

- read the channel's name, so you can see which channel is connected;
- check whether the channel is live, and how many people are watching;
- if you switch scheduled streams on, list your stream keys, create upcoming
  live streams and update the ones it created.

Relay has no feature that deletes anything on YouTube.

If you connected an older version of Relay, the page may say
**Read the channel (read only)**. Live status keeps working. Press
**Connect again** if you want Relay to schedule streams too.

### Connect

1. Open the operator panel and sign in as an Admin or Owner.
2. Open **Modules** and switch **YouTube** on (see [Modules](#modules)).
3. Open the **YouTube** section and click **Connect**. A button named
   **Open YouTube sign-in** appears.
4. Click it. Google's sign-in opens in a new tab.
5. Sign in with the Google account that owns the church's channel, and allow
   access. Relay's card changes to **Connected** and shows the channel's name.

Relay uses its own Google app, so the sign-in passes through Relay's cloud. The
cloud swaps the sign-in for the token, and hands it to your Relay. To sign in
directly instead, make your own Google app and enter it under
**Your own Google app** on the same page. **Connect** then shows a code to enter
at `google.com/device`.

### Disconnect

Open the **YouTube** section and click **Disconnect**, then confirm. Relay
forgets the token and asks Google to remove its access.

### Remove access from your Google account

Use this if the Relay computer is lost or gone, or if Relay says Google did not
confirm that it removed the access.

1. Sign in to Google with the account you connected.
2. Open <https://myaccount.google.com/connections>.
3. Choose **Relay** (or the name of your own app).
4. Delete its connection to your account.

Relay then says **YouTube needs signing in again** the next time it has to renew
the token. This can take up to an hour.

## What Relay keeps

The token is stored encrypted on the Relay computer. It is never shown in the
browser and never written to the logs. The page shows only the account's name,
what Relay may do, who connected it and when.

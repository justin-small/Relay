# Sound desk on the Guition JC8012P4A1C

[Try the interactive preview](preview.html) with sample data. Select Bank A, tap Lead vocal, then hold **Hold to mix**. Drag the silver cap or tap the mute indicator. The preview has no network connection. Its example banks and readings reset on reload.

## One-time setup

The full-screen Sound desk view can control one configured desk. Other desks, split panes and Micboard remain read-only. The mixer uses the same Relay host as the panel and connects to its HTTPS operator port.

1. In Relay, enable Audio Mixers and check that your desk is connected. For Avantis, enable AH-Net to read processing and populate the faders. While signed in to Relay, open `/api/admin/audio_mixers` on the operator site. Find the matching `name` under `settings.desks` and copy its `id`. The display name and the desk ID are different.
2. Record the operator HTTPS port, usually 443 or 8443. Get the SHA-256 fingerprint from Relay's trusted operator certificate. On the server, from the Relay data directory, run the command below. Use the 64 hex digits after the equals sign, without colons.

   ```sh
   openssl x509 -in certs/admin.crt -noout -fingerprint -sha256 | cut -d= -f2 | tr -d ':'
   ```

3. Create a dedicated Relay API token limited to `audio_mixers.view` and `audio_mixers.control`. Keep it private. The token has the scope of those permissions across the issuing account's authorised desks. The firmware targets only the configured desk.
4. Hold BOOT for five seconds and release. Join the panel's temporary Wi-Fi using its displayed password. Open [the mixer setup page](http://192.168.4.1/mixer) in a browser on that network. The setup page uses HTTP over the panel's private Wi-Fi. Only enter the token when connected directly to the intended panel. The panel stores it in NVS and never displays it again.
5. Enter the desk ID, HTTPS port, fingerprint and token. Give each bank up to 16 unique input numbers from 1 to 128, separated by commas without spaces. Entries appear in the order entered. For example, use `11,12,13,14,17,18` for vocals, `1,2,3,4,5,6` for drums and `9,10,15,16` for playback. Empty banks are allowed. Missing inputs are skipped.
6. Save, restart the panel and select **Sound desk** for that desk as the only pane. Confirm the channel names and order before enabling control. Test first on an unused channel with its output isolated.

Saving replaces the full configuration. Re-enter all fields when changing banks, replacing a token or updating the certificate. To remove access, revoke the token in Relay, choose **Forget this mixer** on the setup page and restart. A factory reset also clears the panel's stored settings.

## Using the mixer

- Tap a channel name to see the selected input's high-pass filter, gate and compressor thresholds, delay and four PEQ bands. **Refresh** requests a new snapshot. Processing is read-only. Delay timing is inferred from the Avantis sample rate. Dashes indicate unavailable values.
- Hold **Hold to mix** until **Stop mixing** appears. Tap **OPEN** to mute or **MUTED** to unmute. A question mark means the mute state is unknown and cannot be toggled.
- Drag from a silver cap. Its local dB readout follows your finger. Release to send a single change between −60 and +10 dB. A missing cap means Relay has no known level. The scale marks unity in green. The bottom represents −60 dB or below. Use mute for silence.
- Wait for a pending request to finish before the next action. **Sent** means Relay accepted the request. Check the desk for confirmation. The panel does not retry a write automatically.
- **Stop mixing**, changing pages or banks, a locked panel, lost connection, or 60 seconds of inactivity disables writes. A certificate mismatch requires checking the server identity before updating the pin.

The downloaded IPA and extracted files are local references only. The firmware draws its own controls.

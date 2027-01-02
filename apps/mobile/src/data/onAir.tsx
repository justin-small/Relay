import * as Notifications from "expo-notifications";
import { AndroidImportance } from "expo-notifications";

// "Your camera is live" as an ongoing notification. iOS has a Live Activity instead (onAir.ios.tsx).
// Keep this file .tsx: Metro tries every extension in turn, so a plain .ts would be picked over the .ios.tsx.

const ID = "relay-on-air";
const CHANNEL = "tally";
let shown = 0;

export async function showOnAir(camera: number): Promise<void> {
  if (shown === camera) return;
  shown = camera;
  // No buzz of its own: the app vibrates as the camera goes live.
  await Notifications.setNotificationChannelAsync(CHANNEL, { name: "Tally", importance: AndroidImportance.LOW });
  await Notifications.scheduleNotificationAsync({
    identifier: ID,
    content: { title: "ON AIR", body: `Camera ${camera}`, sticky: true, autoDismiss: false },
    trigger: { channelId: CHANNEL },
  });
}

export async function endOnAir(): Promise<void> {
  if (!shown) return;
  shown = 0;
  await Notifications.dismissNotificationAsync(ID);
}

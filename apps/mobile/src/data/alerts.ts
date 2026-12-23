import * as BackgroundTask from "expo-background-task";
import * as Notifications from "expo-notifications";
import { AndroidImportance } from "expo-notifications";
import * as SecureStore from "expo-secure-store";
import * as TaskManager from "expo-task-manager";
import { AppState, Platform } from "react-native";
import { keepItem } from "./keychain";
import { loadPrefs } from "./prefs";
import { call, loadSession } from "./relay";
import type { Checkin, Notice } from "./types";

// Alerts this phone raises for itself. Nothing here needs Apple's or Google's push services:
// call-time reminders are planned ahead, and a background task asks Relay now and then, when
// the system lets it run and Relay is in reach.

const TASK = "relay-crew-waiting";
const TOLD = "relay.crew.told.v1";
const CHANNEL = "crew";
const EARLY_S = 30 * 60;

Notifications.setNotificationHandler({
  handleNotification: async () => ({
    // With the app open, a notification already fills the screen.
    shouldShowBanner: AppState.currentState !== "active",
    shouldShowList: true,
    shouldPlaySound: true,
    shouldSetBadge: false,
  }),
});

TaskManager.defineTask(TASK, async () => {
  try {
    const session = await loadSession();
    if (!session || session.demo) return BackgroundTask.BackgroundTaskResult.Success;
    // Reaching Relay from here means being on the church network, which is arriving: Relay judges by the address.
    await call<Checkin>(session, "/crew/api/checkin")
      .then(async (checkin) => {
        if (!checkin.lan || checkin.arrived) return;
        await call(session, "/crew/api/checkin", "POST", {});
        // Arrived: "Check in when you arrive" is not needed any more.
        await planCallReminders(null, true);
      })
      .catch(() => {});
    if (!(await loadPrefs()).pages) return BackgroundTask.BackgroundTaskResult.Success;
    const { notifications } = await call<{ notifications: Notice[] }>(session, "/crew/api/notifications");
    const told = new Set<string>(JSON.parse((await SecureStore.getItemAsync(TOLD)) ?? "[]") as string[]);
    for (const notice of notifications.filter((n) => !told.has(n.token))) {
      await Notifications.scheduleNotificationAsync({
        content: { title: notice.sender ?? "Relay", body: notice.message, sound: true },
        trigger: Platform.OS === "android" ? { channelId: CHANNEL } : null,
      });
    }
    await keepItem(TOLD, JSON.stringify(notifications.map((n) => n.token)));
    return BackgroundTask.BackgroundTaskResult.Success;
  } catch {
    return BackgroundTask.BackgroundTaskResult.Failed;
  }
});

/** Asks to show alerts and starts looking for them. False if this phone will not allow it. */
export async function startAlerts(): Promise<boolean> {
  if (Platform.OS === "android") {
    await Notifications.setNotificationChannelAsync(CHANNEL, {
      name: "Crew",
      importance: AndroidImportance.HIGH,
    });
  }
  const { granted } = await Notifications.requestPermissionsAsync();
  if (!granted) return false;
  // Not available on an iOS simulator: reminders still work there.
  await BackgroundTask.registerTaskAsync(TASK, { minimumInterval: 15 }).catch(() => {});
  return true;
}

export async function stopAlerts(): Promise<void> {
  await Notifications.cancelAllScheduledNotificationsAsync();
  await BackgroundTask.unregisterTaskAsync(TASK).catch(() => {});
  await SecureStore.deleteItemAsync(TOLD);
}

let planning: Promise<void> = Promise.resolve();

/** Replaces the planned reminders with those for this call time (seconds since 1970). One run at a time. */
export function planCallReminders(callTs: number | null, arrived: boolean): Promise<void> {
  const run = planning.then(() => plan(callTs, arrived));
  planning = run.catch(() => {});
  return run;
}

async function plan(callTs: number | null, arrived: boolean): Promise<void> {
  await Notifications.cancelAllScheduledNotificationsAsync();
  if (!callTs || arrived) return;
  // Fixed identifiers: scheduling again replaces a reminder rather than adding another.
  const reminders = [
    { id: "relay-call-early", at: callTs - EARLY_S, body: "Your call time is in 30 minutes." },
    { id: "relay-call-now", at: callTs, body: "It is your call time. Check in when you arrive." },
  ];
  for (const reminder of reminders.filter((r) => r.at * 1000 > Date.now())) {
    await Notifications.scheduleNotificationAsync({
      identifier: reminder.id,
      content: { title: "Call time", body: reminder.body, sound: true },
      trigger: {
        type: Notifications.SchedulableTriggerInputTypes.DATE,
        date: new Date(reminder.at * 1000),
        channelId: CHANNEL,
      },
    });
  }
}

import { registerGlobals } from "@livekit/react-native";
import { activateKeepAwakeAsync, deactivateKeepAwake } from "expo-keep-awake";
import { Stack } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { useEffect } from "react";
// Also registers the background check, which must happen as the app's code loads.
import "../data/alerts";
import { LockScreen, useLock } from "../screens/LockScreen";
import { NoticeScreen } from "../screens/NoticeScreen";
import { useCrewStore } from "../state/crewStore";
import { watchTally } from "../state/tallyStore";
import { startWatch } from "../state/watchLink";

registerGlobals();

export default function RootLayout() {
  const ready = useCrewStore((s) => s.ready);
  const signedIn = useCrewStore((s) => !!s.session);
  const lock = useCrewStore((s) => s.prefs.lock);
  const awake = useCrewStore((s) => s.prefs.awake);
  const restore = useCrewStore((s) => s.restore);
  useEffect(() => void restore(), [restore]);
  useEffect(() => {
    if (!awake || !signedIn) return;
    void activateKeepAwakeAsync("crew").catch(() => {});
    return () => void deactivateKeepAwake("crew").catch(() => {});
  }, [awake, signedIn]);
  // Buzzes and shows "on air" whichever screen is in front.
  useEffect(() => (signedIn ? watchTally() : undefined), [signedIn]);
  useEffect(() => startWatch(), []);
  const { locked, unlock } = useLock(lock && signedIn);
  if (!ready) return null;
  return (
    <>
      <StatusBar style="auto" />
      <Stack screenOptions={{ headerShown: false }}>
        <Stack.Protected guard={signedIn}>
          <Stack.Screen name="(tabs)" />
          <Stack.Screen name="team" />
          <Stack.Screen name="edit-lists" />
          <Stack.Screen name="tally" />
          <Stack.Screen name="activity" />
        </Stack.Protected>
        <Stack.Protected guard={!signedIn}>
          <Stack.Screen name="connect" />
        </Stack.Protected>
      </Stack>
      <NoticeScreen hidden={locked} />
      {locked ? <LockScreen unlock={unlock} /> : null}
    </>
  );
}

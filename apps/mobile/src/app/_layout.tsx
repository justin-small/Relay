import { Stack } from "expo-router";
import { registerGlobals } from "@livekit/react-native";
import { StatusBar } from "expo-status-bar";

registerGlobals();

export default function RootLayout() {
  return (
    <>
      <StatusBar style="auto" />
      <Stack screenOptions={{ headerShown: false }} />
    </>
  );
}

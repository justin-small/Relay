import * as LocalAuthentication from "expo-local-authentication";
import { useCallback, useEffect, useRef, useState } from "react";
import { AppState, Modal, StyleSheet, Text } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { ActionButton } from "../components";
import { useTheme } from "../theme";

/** Away for longer than this, the app asks again. */
const AWAY_MS = 30_000;

/** Whether the app is locked, and how to unlock it. */
export function useLock(on: boolean) {
  const [open, setOpen] = useState(false);
  const left = useRef(0);
  useEffect(() => {
    const listener = AppState.addEventListener("change", (state) => {
      if (state === "background") left.current = Date.now();
      else if (state === "active" && left.current) {
        if (Date.now() - left.current > AWAY_MS) setOpen(false);
        left.current = 0;
      }
    });
    return () => listener.remove();
  }, []);
  const unlock = useCallback(async () => {
    const answer = await LocalAuthentication.authenticateAsync({ promptMessage: "Unlock Relay Crew" });
    if (answer.success) setOpen(true);
  }, []);
  return { locked: on && !open, unlock };
}

export function LockScreen({ unlock }: { unlock: () => Promise<void> }) {
  const t = useTheme();
  useEffect(() => void unlock(), [unlock]);
  return (
    <Modal visible animationType="none" onRequestClose={() => {}}>
      <SafeAreaView style={[local.page, { backgroundColor: t.background }]}>
        <Text style={[local.title, { color: t.text }]}>Relay Crew is locked</Text>
        <ActionButton title="Unlock" onPress={() => void unlock()} />
      </SafeAreaView>
    </Modal>
  );
}

const local = StyleSheet.create({
  page: { flex: 1, justifyContent: "center", padding: 28, gap: 20 },
  title: { fontSize: 24, fontWeight: "700", textAlign: "center" },
});

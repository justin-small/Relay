import * as LocalAuthentication from "expo-local-authentication";
import { useState } from "react";
import { Modal, Pressable, ScrollView, Switch, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { ActionButton, Muted, SectionTitle } from "../components";
import type { Prefs } from "../data/prefs";
import { changePassword, explain } from "../data/relay";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { Field } from "./Field";
import { styles } from "./styles";

export function ProfileSheet({ visible, onClose }: { visible: boolean; onClose: () => void }) {
  const t = useTheme();
  const me = useCrewStore((s) => s.me);
  const session = useCrewStore((s) => s.session);
  const prefs = useCrewStore((s) => s.prefs);
  const setPref = useCrewStore((s) => s.setPref);
  const signOut = useCrewStore((s) => s.signOut);
  const insets = useSafeAreaInsets();
  const [note, setNote] = useState<string | null>(null);
  const [changing, setChanging] = useState(false);
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");

  async function toggle(name: keyof Prefs, on: boolean) {
    setNote(null);
    if (name === "lock" && on && !(await LocalAuthentication.getEnrolledLevelAsync())) {
      return setNote("Set a passcode or fingerprint on this phone first.");
    }
    if (!(await setPref(name, on))) setNote("Allow notifications for Relay Crew in this phone's settings.");
  }

  async function savePassword() {
    if (!session) return;
    try {
      await changePassword(session, current, next);
      setChanging(false);
      setCurrent("");
      setNext("");
      setNote("Your password is changed.");
    } catch (error) {
      setNote(explain(error));
    }
  }

  const choices: { name: keyof Prefs; title: string; detail: string }[] = [
    { name: "reminders", title: "Reminders and alerts", detail: "Call-time reminders, and a check for notifications when the phone allows." },
    { name: "lock", title: "Lock the app", detail: "Ask for your face, fingerprint or passcode." },
    { name: "awake", title: "Keep the screen on", detail: "For following the plan during a service." },
  ];

  return (
    <Modal visible={visible} transparent animationType="slide" onRequestClose={onClose}>
      <Pressable style={styles.scrim} onPress={onClose} accessibilityLabel="Close" />
      <View style={[styles.sheet, { backgroundColor: t.background, paddingBottom: 18 + insets.bottom, maxHeight: "85%" }]}>
        <ScrollView contentContainerStyle={{ gap: 14 }} keyboardShouldPersistTaps="handled">
          <SectionTitle title={me?.name || me?.username || "You"} detail={me?.role} />
          <Muted>Signed in to {session?.origin.replace("https://", "")}</Muted>
          {choices.map((choice) => (
            <View key={choice.name} style={[styles.row, { borderBottomColor: t.border }]}>
              <View style={styles.grow}>
                <Text style={[styles.label, { color: t.text }]}>{choice.title}</Text>
                <Muted>{choice.detail}</Muted>
              </View>
              <Switch accessibilityLabel={choice.title} value={prefs[choice.name]} onValueChange={(on) => void toggle(choice.name, on)} />
            </View>
          ))}
          {note ? <Text style={{ color: t.warning }}>{note}</Text> : null}
          {changing ? (
            <>
              <Field placeholder="Current password" value={current} onChangeText={setCurrent} secureTextEntry textContentType="password" />
              <Field placeholder="New password" value={next} onChangeText={setNext} secureTextEntry textContentType="newPassword" />
              <ActionButton title="Save password" disabled={!current || !next} onPress={() => void savePassword()} />
            </>
          ) : (
            <ActionButton title="Change password" onPress={() => setChanging(true)} secondary />
          )}
          <ActionButton title="Sign out" onPress={() => void signOut()} secondary />
          <ActionButton title="Done" onPress={onClose} secondary />
        </ScrollView>
      </View>
    </Modal>
  );
}

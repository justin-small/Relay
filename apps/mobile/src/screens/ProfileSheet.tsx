import * as LocalAuthentication from "expo-local-authentication";
import { router } from "expo-router";
import { useEffect, useState } from "react";
import { Platform, Switch, Text, View } from "react-native";
import { ActionButton, Muted, SectionTitle } from "../components";
import type { Prefs } from "../data/prefs";
import { changePassword, explain } from "../data/relay";
import type { Blocked } from "../data/types";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { Field } from "./Field";
import { LegalLinks } from "./LegalLinks";
import { Sheet } from "./Sheet";
import { styles } from "./styles";

export function ProfileSheet({ visible, onClose }: { visible: boolean; onClose: () => void }) {
  const t = useTheme();
  const me = useCrewStore((s) => s.me);
  const session = useCrewStore((s) => s.session);
  const prefs = useCrewStore((s) => s.prefs);
  const setPref = useCrewStore((s) => s.setPref);
  const signOut = useCrewStore((s) => s.signOut);
  const buildings = me?.buildings ?? [];
  const [note, setNote] = useState<string | null>(null);
  const [changing, setChanging] = useState(false);
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const request = useCrewStore((s) => s.request);
  const [blocked, setBlocked] = useState<Blocked[]>([]);

  useEffect(() => {
    if (!visible) return;
    void request<{ blocked: Blocked[] }>("/crew/api/chat/blocks").then((data) => setBlocked(data?.blocked ?? []));
  }, [visible, request]);

  async function unblock(userId: number) {
    if (await request(`/crew/api/chat/block/${userId}`, "DELETE")) setBlocked((list) => list.filter((b) => b.user_id !== userId));
  }

  async function toggle(name: keyof Prefs, on: boolean) {
    setNote(null);
    if (name === "lock" && on && !(await LocalAuthentication.getEnrolledLevelAsync())) {
      return setNote("Set a passcode or fingerprint on this device first.");
    }
    if (!(await setPref(name, on))) setNote("Allow notifications for Relay Crew in this device's settings.");
  }

  function open(path: "/tally" | "/activity") {
    onClose();
    router.push(path);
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
    { name: "pages", title: "Notifications", detail: "Show and buzz for notifications sent to you." },
    { name: "reminders", title: "Reminders and alerts", detail: "Call-time reminders. When the device allows, it also checks for notifications and checks you in on the church Wi-Fi." },
    { name: "lock", title: "Lock the app", detail: "Ask for your face, fingerprint or passcode." },
    { name: "awake", title: "Keep the screen on", detail: "For following the plan during a service." },
    ...(Platform.OS === "android"
      ? [{ name: "buttons" as const, title: "Talk with a button", detail: "Use a headset or push-to-talk button on the intercom. Takes effect when you next join. Other apps on this device could imitate a push-to-talk button." }]
      : []),
  ];

  return (
    <Sheet title="Profile" action="Done" visible={visible} onClose={onClose}>
          <SectionTitle title={me?.name || me?.username || "You"} detail={me?.role} />
          <Muted>{session?.demo ? "Demo with sample data. Nothing is sent." : `Signed in to ${session?.origin.replace("https://", "")}`}</Muted>
          {buildings.length ? <SectionTitle title="Your buildings" /> : null}
          {buildings.map((b) => (
            <Muted key={b.ref}>{`${b.name} · ${b.role}`}</Muted>
          ))}
          <ActionButton title="Tally" secondary onPress={() => open("/tally")} />
          {me?.permissions?.includes("crew.activity") ? <ActionButton title="Activity" secondary onPress={() => open("/activity")} /> : null}
          {choices.map((choice) => (
            <View key={choice.name} style={[styles.row, { borderBottomColor: t.border }]}>
              <View style={styles.grow}>
                <Text style={[styles.label, { color: t.text }]}>{choice.title}</Text>
                <Muted>{choice.detail}</Muted>
              </View>
              <Switch accessibilityLabel={choice.title} value={prefs[choice.name]} onValueChange={(on) => void toggle(choice.name, on)} />
            </View>
          ))}
          {blocked.length ? <SectionTitle title="Blocked in chat" /> : null}
          {blocked.map((person) => (
            <ActionButton key={person.user_id} title={`Unblock ${person.name}`} secondary onPress={() => void unblock(person.user_id)} />
          ))}
          {note ? <Text style={{ color: t.warning }}>{note}</Text> : null}
          {session?.demo ? null : changing ? (
            <>
              <Field placeholder="Current password" value={current} onChangeText={setCurrent} secureTextEntry textContentType="password" />
              <Field placeholder="New password" value={next} onChangeText={setNext} secureTextEntry textContentType="newPassword" />
              <ActionButton title="Save password" disabled={!current || !next} onPress={() => void savePassword()} />
            </>
          ) : (
            <ActionButton title="Change password" onPress={() => setChanging(true)} secondary />
          )}
          <ActionButton title={session?.demo ? "Leave the demo" : "Sign out"} onPress={() => void signOut()} secondary destructive />
          {session?.demo ? null : <Muted>Your church made this account. Ask your Relay administrator to delete it.</Muted>}
          <LegalLinks />
    </Sheet>
  );
}

import { CameraView, useCameraPermissions } from "expo-camera";
import { useState } from "react";
import { KeyboardAvoidingView, Platform, ScrollView, StyleSheet, Switch, Text, View } from "react-native";
import { ActionButton, Card, Columns, commonStyles, Muted, Screen, SectionTitle } from "../components";
import { parseOrigin, parsePairing, spacedFingerprint, type Server } from "../data/pairing";
import { explain, MustChangePassword, readFingerprint } from "../data/relay";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { Field } from "./Field";
import { LegalLinks } from "./LegalLinks";

export function ConnectScreen() {
  const t = useTheme();
  const signIn = useCrewStore((s) => s.signIn);
  const tryDemo = useCrewStore((s) => s.tryDemo);
  const [server, setServer] = useState<Server | null>(null);
  const [typed, setTyped] = useState<Server | null>(null);
  const [address, setAddress] = useState("");
  const [scanning, setScanning] = useState(false);
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [mustChange, setMustChange] = useState(false);
  const [accepted, setAccepted] = useState(false);
  const [newPassword, setNewPassword] = useState("");
  const showCrewRules = Platform.OS === "android" || Platform.OS === "ios";
  const canSignIn = !!username && !!password && (!mustChange || !!newPassword)
    && !busy && (!showCrewRules || accepted);
  const [problem, setProblem] = useState<string | null>(null);
  const [permission, askPermission] = useCameraPermissions();

  async function scan() {
    setProblem(null);
    const granted = permission?.granted || (await askPermission()).granted;
    if (granted) setScanning(true);
    else setProblem("Allow the camera in this device's settings, or type Relay's address.");
  }

  function scanned(text: string) {
    const found = parsePairing(text);
    if (!found) {
      setProblem("That is not the app's code. On Relay, open Crew app, Setup, Invite the crew.");
      return;
    }
    setScanning(false);
    setProblem(null);
    setServer(found);
  }

  async function lookUp() {
    const origin = parseOrigin(address);
    if (!origin) return setProblem("Type Relay's address, such as 192.168.1.20:443.");
    setBusy(true);
    setProblem(null);
    try {
      setTyped({ origin, fingerprint: await readFingerprint(origin) });
    } catch (error) {
      setProblem(explain(error));
    }
    setBusy(false);
  }

  async function submit() {
    if (!server || !canSignIn) return;
    setBusy(true);
    setProblem(null);
    try {
      // The screen is left as soon as there is a session.
      await signIn(server, username.trim(), password, mustChange ? newPassword : undefined);
    } catch (error) {
      if (error instanceof MustChangePassword) setMustChange(true);
      setProblem(explain(error));
      setBusy(false);
    }
  }

  return (
    <Screen>
      <KeyboardAvoidingView style={local.fill} behavior={Platform.OS === "ios" ? "padding" : "height"}>
        <ScrollView contentContainerStyle={[commonStyles.scroll, local.page]} keyboardShouldPersistTaps="handled">
          <Columns
            center
            left={<>
          <Text style={[local.title, { color: t.text }]}>Your crew, in sync.</Text>
          <Muted>Connect to your church&apos;s Relay to see your call time, team chat, checklist and files.</Muted>
          {problem ? <Text accessibilityLiveRegion="polite" style={{ color: t.danger }}>{problem}</Text> : null}

            </>}
            right={<>
          {server ? (
            <Card>
              <SectionTitle title="Sign in" detail={server.origin.replace("https://", "")} />
              <Field placeholder="Username" value={username} onChangeText={setUsername} textContentType="username" />
              <Field placeholder="Password" value={password} onChangeText={setPassword} textContentType="password" secureTextEntry onSubmitEditing={() => void submit()} />
              {mustChange ? <Field placeholder="New password" value={newPassword} onChangeText={setNewPassword} textContentType="newPassword" secureTextEntry onSubmitEditing={() => void submit()} /> : null}
              {showCrewRules ? (
                <>
                  <SectionTitle title="Crew rules" />
                  <Muted>No harassment, threats, hate speech, sexual content or sharing private information without permission. Press and hold a chat message to report it or block its author.</Muted>
                  <Text style={{ color: t.text }}>I agree to the crew rules and Terms below.</Text>
                  <Switch accessibilityLabel="I agree to the crew rules and Terms" value={accepted} onValueChange={setAccepted} />
                </>
              ) : null}
              <ActionButton title={busy ? "Signing in…" : "Sign in"} disabled={!canSignIn} onPress={() => void submit()} />
              <ActionButton title="Choose another Relay" secondary onPress={() => { setServer(null); setTyped(null); setMustChange(false); setAccepted(false); }} />
            </Card>
          ) : typed ? (
            <Card>
              <SectionTitle title="Is this your Relay?" />
              <Muted>Check that this matches the certificate fingerprint on Relay&apos;s Invite the crew page. If it does not, stop.</Muted>
              <Text selectable style={[local.fingerprint, { color: t.text }]}>{spacedFingerprint(typed.fingerprint)}</Text>
              <ActionButton title="It matches" onPress={() => setServer(typed)} />
              <ActionButton title="Back" secondary onPress={() => setTyped(null)} />
            </Card>
          ) : (
            <>
              <Card>
                <SectionTitle title="Scan the invite" />
                {scanning ? (
                  <View style={local.camera}>
                    <CameraView style={local.fill} barcodeScannerSettings={{ barcodeTypes: ["qr"] }} onBarcodeScanned={({ data }) => scanned(data)} />
                  </View>
                ) : (
                  <Muted>On Relay, open Crew app, then Setup, and find Invite the crew.</Muted>
                )}
                <ActionButton title={scanning ? "Stop scanning" : "Scan the code"} onPress={() => (scanning ? setScanning(false) : void scan())} />
              </Card>
              <Card>
                <SectionTitle title="Or type the address" />
                <Field placeholder="Relay address" value={address} onChangeText={setAddress} keyboardType="url" onSubmitEditing={() => void lookUp()} />
                <ActionButton title={busy ? "Looking…" : "Continue"} secondary disabled={busy || !address} onPress={() => void lookUp()} />
              </Card>
              <Card>
                <SectionTitle title="No Relay yet?" />
                <Muted>See how it works with sample data. Nothing is sent anywhere.</Muted>
                <ActionButton title="Try the demo" secondary onPress={() => void tryDemo().catch(() => setProblem("The demo could not start."))} />
              </Card>
            </>
          )}
            </>}
          />
          <LegalLinks />
        </ScrollView>
      </KeyboardAvoidingView>
    </Screen>
  );
}

const local = StyleSheet.create({
  fill: { flex: 1 },
  page: { flexGrow: 1, justifyContent: "center", paddingVertical: 40 },
  title: { fontSize: 34, lineHeight: 40, fontWeight: "800" },
  camera: { height: 260, borderRadius: 14, overflow: "hidden" },
  fingerprint: { fontFamily: Platform.select({ ios: "Menlo", default: "monospace" }), fontSize: 14, lineHeight: 22 },
});

import { activateKeepAwakeAsync, deactivateKeepAwake } from "expo-keep-awake";
import { router } from "expo-router";
import * as SecureStore from "expo-secure-store";
import { useCallback, useEffect, useRef, useState } from "react";
import { ScrollView, Text, Vibration, View, StyleSheet } from "react-native";
import { commonStyles, Muted, PageHeader, Screen } from "../components";
import { useLive } from "../hooks";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { Chips } from "./Chips";

const KEY = "relay.crew.camera.v1";

type Camera = { n: number; program: boolean; preview: boolean };

/** Full colour for the camera a person runs: red on air, green next. */
export function TallyScreen() {
  const t = useTheme();
  const request = useCrewStore((s) => s.request);
  const problem = useCrewStore((s) => s.problem);
  const [cameras, setCameras] = useState<Camera[]>([]);
  const [mine, setMine] = useState<number | null>(null);
  const onAir = useRef(false);

  useEffect(() => {
    void SecureStore.getItemAsync(KEY).then((kept) => setMine(Number(kept) || null));
    void activateKeepAwakeAsync("tally").catch(() => {});
    return () => void deactivateKeepAwake("tally").catch(() => {});
  }, []);

  const refresh = useCallback(async () => {
    const data = await request<{ cameras: Camera[] }>("/crew/api/tally");
    if (data) setCameras(data.cameras);
  }, [request]);
  useLive(refresh, 1);

  const camera = cameras.find((c) => c.n === mine);
  const program = !!camera?.program;
  useEffect(() => {
    if (program && !onAir.current) Vibration.vibrate(400);
    onAir.current = program;
  }, [program]);

  const colour = program ? t.danger : camera?.preview ? t.success : t.surfaceRaised;
  const lit = program || !!camera?.preview;
  return (
    <Screen>
      <PageHeader title="Tally" back={() => router.back()} />
      <ScrollView contentContainerStyle={commonStyles.scroll}>
        {problem ? <Text style={{ color: t.warning }}>{problem}</Text> : null}
        {cameras.length ? (
          <Chips
            flush
            onPress={(key) => {
              setMine(Number(key));
              void SecureStore.setItemAsync(KEY, key);
            }}
            chips={cameras.map((c) => ({ key: String(c.n), label: `Camera ${c.n}`, on: c.n === mine }))}
          />
        ) : (
          <Muted>Relay has no switcher to read tally from.</Muted>
        )}
        {cameras.length ? (
          <View accessibilityLiveRegion="assertive" style={[styles.lamp, { backgroundColor: colour }]}>
            <Text style={[styles.word, { color: lit ? t.background : t.muted }]}>
              {program ? "ON AIR" : camera?.preview ? "PREVIEW" : mine ? "Off" : "Choose your camera"}
            </Text>
          </View>
        ) : null}
      </ScrollView>
    </Screen>
  );
}

const styles = StyleSheet.create({
  lamp: { minHeight: 320, borderRadius: 24, alignItems: "center", justifyContent: "center", padding: 24 },
  word: { fontSize: 40, fontWeight: "800", textAlign: "center" },
});

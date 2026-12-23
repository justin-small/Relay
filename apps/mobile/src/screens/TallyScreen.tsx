import { activateKeepAwakeAsync, deactivateKeepAwake } from "expo-keep-awake";
import { router, useFocusEffect } from "expo-router";
import { useCallback } from "react";
import { ScrollView, Text, View, StyleSheet } from "react-native";
import { commonStyles, Muted, PageHeader, Screen } from "../components";
import { useCrewStore } from "../state/crewStore";
import { useTallyStore } from "../state/tallyStore";
import { useTheme } from "../theme";
import { Chips } from "./Chips";

/** Full colour for the camera a person runs: red on air, green next. */
export function TallyScreen() {
  const t = useTheme();
  const problem = useCrewStore((s) => s.problem);
  const { cameras, mine, stale, choose } = useTallyStore();

  useFocusEffect(
    useCallback(() => {
      useTallyStore.setState({ open: true });
      void activateKeepAwakeAsync("tally").catch(() => {});
      return () => {
        useTallyStore.setState({ open: false });
        void deactivateKeepAwake("tally").catch(() => {});
      };
    }, []),
  );

  const camera = stale ? undefined : cameras.find((c) => c.n === mine);
  const program = !!camera?.program;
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
            onPress={(key) => choose(Number(key))}
            chips={cameras.map((c) => ({ key: String(c.n), label: `Camera ${c.n}`, on: c.n === mine }))}
          />
        ) : (
          <Muted>{stale ? "No tally" : "Relay has no switcher to read tally from."}</Muted>
        )}
        {cameras.length ? (
          <View accessibilityLiveRegion="assertive" style={[styles.lamp, { backgroundColor: colour }]}>
            <Text style={[styles.word, { color: lit ? t.background : t.muted }]}>
              {stale ? "No tally" : program ? "ON AIR" : camera?.preview ? "PREVIEW" : mine ? "Off" : "Choose your camera"}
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

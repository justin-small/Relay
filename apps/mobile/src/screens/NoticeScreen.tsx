import { StatusBar } from "expo-status-bar";
import { Modal, ScrollView, StyleSheet, Text, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { ActionButton } from "../components";
import { clock } from "../format";
import { useRepeat } from "../hooks";
import { useCrewStore } from "../state/crewStore";

/** A notification fills the screen until its person taps Got it. */
export function NoticeScreen() {
  const signedIn = useCrewStore((s) => !!s.session);
  const notice = useCrewStore((s) => s.notices[0]);
  const problem = useCrewStore((s) => s.problem);
  const refresh = useCrewStore((s) => s.refreshNotices);
  const gotIt = useCrewStore((s) => s.gotIt);
  const wanted = useCrewStore((s) => s.prefs.pages);
  useRepeat(refresh, 10, signedIn && wanted);
  if (!notice || !wanted) return null;
  return (
    <Modal visible animationType="fade" onRequestClose={() => {}}>
      {/* Dark status bar text on the amber page, in either appearance. */}
      <StatusBar style="dark" />
      <SafeAreaView style={styles.page}>
        <ScrollView contentContainerStyle={styles.words}>
          <Text style={styles.from}>{[notice.sender, clock(notice.sent_ts)].filter(Boolean).join(" · ")}</Text>
          <Text accessibilityRole="alert" maxFontSizeMultiplier={1.4} style={styles.message}>{notice.message}</Text>
        </ScrollView>
        <View style={styles.foot}>
          {problem ? <Text style={styles.from}>{problem}</Text> : null}
          <ActionButton title="Got it" secondary onPress={() => void gotIt(notice.token)} />
        </View>
      </SafeAreaView>
    </Modal>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1, backgroundColor: "#F5B942" },
  words: { flexGrow: 1, justifyContent: "center", padding: 28, gap: 16 },
  from: { color: "#2B1D00", fontSize: 15, fontWeight: "600" },
  message: { color: "#2B1D00", fontSize: 34, lineHeight: 42, fontWeight: "800" },
  foot: { padding: 20, gap: 10 },
});

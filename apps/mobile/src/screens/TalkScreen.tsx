import { Pressable, ScrollView, StyleSheet, Text, View } from "react-native";
import { ActionButton, Card, chipStyle, commonStyles, Grid, Muted, PageHeader, Screen, SectionTitle } from "../components";
import { useCrewStore } from "../state/crewStore";
import { useTalkStore, type IntercomChannel, type TalkResult } from "../state/talkStore";
import { useTheme } from "../theme";

const DENIED: Record<string, string> = {
  busy: "Busy · someone with priority is talking",
  full: "Channel is full",
  muted: "Muted by an operator",
  not_allowed: "Not allowed to talk here",
  connecting: "Audio is still connecting",
};
const ENDED: Record<string, string> = {
  expired: "Lost the link",
  latch_limit: "Latch limit reached",
  muted: "Muted by an operator",
  rights: "Your talk right was removed",
  replaced: "Talking from another phone",
  released_by_operator: "Released by an operator",
  channel_removed: "Channel removed",
};

function said(r: TalkResult | undefined): string {
  switch (r?.state) {
    case "talking":
      return "You are talking";
    case "waiting":
      return `Waiting · ${r.position} in line`;
    case "cut":
      return r.by ? `Cut off · ${r.by} has priority` : "Cut off";
    case "denied":
      return DENIED[r.reason ?? ""] ?? "Not allowed";
    case "ended":
      return ENDED[r.reason ?? ""] ?? "";
    default:
      return "";
  }
}

export function TalkScreen() {
  const t = useTheme();
  const session = useCrewStore((s) => s.session);
  const talk = useTalkStore();
  const { status, channels, note, warning, pressed, latched } = talk;
  const canTalk = channels.some((c) => c.can_talk && c.talk_selected);
  const live = Object.values(talk.results).some((r) => r.state === "talking");

  function card(c: IntercomChannel) {
    const activity = talk.activity[c.id];
    const names = activity?.talkers?.map((x) => x.name) ?? [];
    const doing = said(talk.results[c.id]) || (names.length ? `${names.join(", ")} talking` : "Quiet");
    const toggle = (title: string, on: boolean, change: () => void) => (
      <Pressable
        accessibilityRole="switch"
        accessibilityLabel={`${title} ${c.name}`}
        accessibilityState={{ checked: on }}
        onPress={change}
        style={[styles.chip, chipStyle(t, on)]}
      >
        <Text style={[commonStyles.label, { color: on ? t.accentText : t.text }]}>{title}</Text>
      </Pressable>
    );
    return (
      <Card key={c.id}>
        <SectionTitle title={c.name} />
        <Muted>{doing}</Muted>
        <View style={styles.row}>
          {c.can_listen ? toggle("Listen", !!c.listen_selected, () => talk.choose(c.id, { listen_selected: c.listen_selected ? 0 : 1 })) : null}
          {c.can_talk ? toggle("Talk", !!c.talk_selected, () => talk.choose(c.id, { talk_selected: c.talk_selected ? 0 : 1 })) : null}
          {c.can_listen && c.listen_selected && !talk.outside ? (
            // One group, so a narrow card moves all of the volume control down, never just "+".
            <View style={styles.volume}>
              {toggle("−", false, () => talk.choose(c.id, { volume: Math.max(0, c.volume - 10) }))}
              <Muted>{c.volume}%</Muted>
              {toggle("+", false, () => talk.choose(c.id, { volume: Math.min(100, c.volume + 10) }))}
            </View>
          ) : null}
        </View>
      </Card>
    );
  }

  return (
    <Screen>
      <PageHeader title="Talk" />
      <ScrollView contentContainerStyle={commonStyles.scroll}>
        {note ? <Text style={{ color: t.warning }}>{note}</Text> : null}
        {warning ? <Text accessibilityLiveRegion="assertive" style={{ color: t.warning }}>{warning}</Text> : null}
        {status === "off" ? (
          <Card>
            <SectionTitle title="Intercom" />
            <Muted>{session?.demo
              ? "Try the intercom with sample channels. The demo does not use your microphone."
              : "Your microphone sends live audio to your selected channels while you hold Talk or leave it latched. Remote intercom uses Cloudflare. A headset works best."}</Muted>
            <ActionButton title="Join the intercom" onPress={() => session && void talk.join(session)} />
          </Card>
        ) : (
          <>
            {status === "online" ? null : <Muted>{status === "connecting" ? "Connecting…" : "Reconnecting…"}</Muted>}
            {status === "online" && !channels.length ? <Muted>You are not on any intercom channel.</Muted> : null}
            <Grid>{channels.map(card)}</Grid>
            <ActionButton title="Leave the intercom" onPress={talk.leave} secondary />
          </>
        )}
      </ScrollView>
      {status === "online" && canTalk ? (
        <View style={[styles.bar, { borderTopColor: t.border }]}>
          <Pressable
            accessibilityRole="button"
            accessibilityHint="Hold to talk on the channels with Talk selected"
            onPressIn={() => void talk.press(false)}
            onPressOut={() => {
              if (!useTalkStore.getState().latched) talk.release();
            }}
            style={[styles.talk, { backgroundColor: live ? t.danger : pressed ? t.surfaceRaised : t.accent }]}
          >
            <Text style={[styles.talkText, { color: live ? t.background : pressed ? t.text : t.accentText }]}>
              {live ? "Talking" : pressed ? "Waiting…" : "Hold to talk"}
            </Text>
          </Pressable>
          <ActionButton
            title={latched ? "Unlatch" : "Latch"}
            secondary
            onPress={() => (latched ? talk.release() : void talk.press(true))}
          />
        </View>
      ) : null}
    </Screen>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: 8 },
  volume: { flexDirection: "row", alignItems: "center", gap: 8 },
  chip: { minHeight: 44, minWidth: 44, borderRadius: 22, borderWidth: 1, paddingHorizontal: 16, alignItems: "center", justifyContent: "center" },
  bar: { borderTopWidth: 1, padding: 12, gap: 8 },
  talk: { minHeight: 76, borderRadius: 20, alignItems: "center", justifyContent: "center" },
  talkText: { fontSize: 22, fontWeight: "700" },
});

import { useEffect, useState } from "react";
import {
  FlatList,
  KeyboardAvoidingView,
  Pressable,
  StyleSheet,
  Text,
  View,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { Muted, PageHeader, Screen, useWide } from "../components";
import { follow } from "../data/link";
import type { Message } from "../data/types";
import { clock } from "../format";
import { useLive } from "../hooks";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { Chips } from "./Chips";
import { Field } from "./Field";
import { MessageSheet } from "./MessageSheet";
import { styles } from "./styles";
import { TalkbackLane } from "./TalkbackLane";

export function ChatScreen() {
  const t = useTheme();
  const wide = useWide();
  const insets = useSafeAreaInsets();
  const me = useCrewStore((s) => s.me);
  const channels = useCrewStore((s) => s.channels);
  const channel = useCrewStore((s) => s.channel);
  const all = useCrewStore((s) => s.messages);
  const seen = useCrewStore((s) => s.seen);
  const queued = useCrewStore((s) => s.queued);
  const problem = useCrewStore((s) => s.problem);
  const refused = useCrewStore((s) => s.refused);
  const setChannel = useCrewStore((s) => s.setChannel);
  const markSeen = useCrewStore((s) => s.markSeen);
  const refresh = useCrewStore((s) => s.refreshChat);
  const send = useCrewStore((s) => s.send);
  const [picked, setPicked] = useState<Message | null>(null);
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);
  const messages = all[channel];

  // Relay says when something changed. The slow look is for a stream that dropped unnoticed, and the demo.
  const session = useCrewStore((s) => s.session);
  useLive(refresh, session?.demo ? 5 : 60);
  useEffect(() => {
    if (!session || session.demo) return;
    return follow(session, "/crew/api/chat/stream", (event) => {
      if ((event as { type?: string }).type !== "tick") void refresh();
    });
  }, [session, refresh]);
  useEffect(() => markSeen(), [channel, messages, markSeen]);
  const lane = channels.find((c) => c.id === channel)?.lane;

  async function submit() {
    if (sending || !draft.trim()) return;
    setSending(true);
    // The words stay in the box until Relay has them, or they are kept to send later.
    if (await send(draft)) setDraft("");
    setSending(false);
  }

  const title = channels.find((c) => c.id === channel)?.title;
  const waiting = queued.filter((q) => q.channel === channel);
  return (
    <Screen preserveAndroidFocus>
      <KeyboardAvoidingView
        style={local.fill}
        // Android draws edge to edge, so its window does not shrink for the keyboard: "height" left the box under it.
        behavior="padding"
        // This view sits inside Screen's column, so it measures from there and cannot see the top inset.
        keyboardVerticalOffset={insets.top}
      >
        <PageHeader title="Chat" />
        <View style={[local.fill, wide && local.split]}>
          {/* A phone on its side has less room beside the rail, so the channel list is narrower there. */}
          <View style={wide && [local.sidebar, (insets.left > 0 || insets.right > 0) && local.narrow]}>
            <Chips
              vertical={wide}
              onPress={setChannel}
              chips={channels.map((c) => ({
                key: c.id,
                label: c.title,
                on: c.id === channel,
                dot:
                  c.id !== channel &&
                  (all[c.id]?.at(-1)?.id ?? 0) > (seen[c.id] ?? 0),
              }))}
            />
          </View>
          {lane ? (
            <TalkbackLane key={lane} lane={lane} />
          ) : (
          <View style={local.fill}>
            <FlatList
              inverted={!!messages?.length}
              data={[...(messages ?? [])].reverse()}
              keyExtractor={(m) => String(m.id)}
              contentContainerStyle={local.list}
              renderItem={({ item }) => {
                const mine = item.user_id === me?.id;
                return (
                  <Pressable
                    onLongPress={() => setPicked(item)}
                    accessibilityHint={
                      mine ? "Hold to delete" : "Hold to report or block"
                    }
                    style={[
                      local.message,
                      {
                        alignSelf: mine ? "flex-end" : "flex-start",
                        backgroundColor: mine ? t.bubbleMine : t.surface,
                        borderColor: t.border,
                      },
                    ]}
                  >
                    <Text style={[styles.body, { color: t.text }]}>
                      {item.body}
                    </Text>
                    <Text style={[styles.meta, { color: t.muted }]}>
                      {item.author} · {clock(item.ts)}
                    </Text>
                    {item.reports ? (
                      <Text style={[styles.meta, { color: t.warning }]}>
                        Reported by {item.reports}
                      </Text>
                    ) : null}
                  </Pressable>
                );
              }}
              ListEmptyComponent={<Muted>No messages here yet.</Muted>}
            />
            <View style={[local.composer, { borderTopColor: t.border }]}>
              {waiting.map((q) => (
                <Muted key={q.key}>Waiting to send: {q.body}</Muted>
              ))}
              {refused ? <Text style={{ color: t.warning }}>{refused}</Text> : null}
              {problem ? (
                <Text style={{ color: t.warning }}>{problem}</Text>
              ) : null}
              <View style={local.composeRow}>
                <View style={styles.grow}>
                  <Field
                    placeholder={`Message ${title ?? "your team"}`}
                    autoCapitalize="sentences"
                    autoCorrect
                    maxLength={500}
                    value={draft}
                    onChangeText={setDraft}
                    returnKeyType="send"
                    onSubmitEditing={() => void submit()}
                  />
                </View>
                <Pressable
                  accessibilityRole="button"
                  disabled={sending || !channels.length}
                  onPress={() => void submit()}
                  style={[
                    local.send,
                    {
                      backgroundColor: t.accent,
                      opacity: sending || !channels.length ? 0.5 : 1,
                    },
                  ]}
                >
                  <Text style={[styles.label, { color: t.accentText }]}>
                    Send
                  </Text>
                </Pressable>
              </View>
            </View>
          </View>
          )}
        </View>
      </KeyboardAvoidingView>
      <MessageSheet message={picked} onClose={() => setPicked(null)} />
    </Screen>
  );
}

const local = StyleSheet.create({
  fill: { flex: 1 },
  split: { flexDirection: "row" },
  sidebar: { width: 220 },
  narrow: { width: 160 },
  list: { padding: 18, paddingTop: 4, gap: 10, flexGrow: 1 },
  message: {
    maxWidth: "86%",
    borderWidth: 1,
    borderRadius: 16,
    padding: 12,
    gap: 6,
  },
  composer: { borderTopWidth: 1, padding: 12, gap: 6 },
  composeRow: { flexDirection: "row", alignItems: "center", gap: 8 },
  send: {
    minHeight: 46,
    borderRadius: 23,
    justifyContent: "center",
    paddingHorizontal: 16,
  },
});

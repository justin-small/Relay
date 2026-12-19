import { useEffect, useState } from "react";
import { FlatList, StyleSheet, Text, View } from "react-native";
import { Muted } from "../components";
import { follow } from "../data/link";
import { clock } from "../format";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { styles } from "./styles";

const KEEP = 200;

type Line = { id: number; ts: number; text: string; speaker: number | null; name: string };
type Speaker = { id: number; name: string };

type Event =
  | { type: "catchup"; reset?: boolean; lost?: number }
  | ({ type: "line" } & Line)
  | { type: "delta"; text: string }
  | { type: "label"; id: number; speaker: number | null; name: string }
  | { type: "state"; listening: boolean }
  | { type: "speakers"; speakers: Speaker[]; merged?: { from: number; into: number } };

/**
 * A talkback lane, read only, followed live (as app/modules/crew/static/chat.js does). No words stay on the
 * phone once the lane is left.
 */
export function TalkbackLane({ lane }: { lane: string }) {
  const t = useTheme();
  const session = useCrewStore((s) => s.session);
  const [lines, setLines] = useState<Line[]>([]);
  const [partial, setPartial] = useState("");
  const [speakers, setSpeakers] = useState<Speaker[]>([]);
  const [deaf, setDeaf] = useState(false);
  const [up, setUp] = useState(true);

  useEffect(() => {
    if (!session || session.demo) return;
    const stop = follow(
      session,
      `/crew/api/chat/talkback?lane=${encodeURIComponent(lane)}`,
      (message) => {
        const e = message as Event;
        if (e.type === "catchup") {
          setPartial("");
          if (e.reset) setLines([]);
        } else if (e.type === "line") {
          setPartial("");
          setLines((old) => (old.some((l) => l.id === e.id) ? old : [...old, e].slice(-KEEP)));
        } else if (e.type === "delta") {
          setPartial(e.text);
        } else if (e.type === "label") {
          setLines((old) => old.map((l) => (l.id === e.id ? { ...l, speaker: e.speaker, name: e.name } : l)));
        } else if (e.type === "state") {
          setDeaf(!e.listening);
        } else if (e.type === "speakers") {
          setSpeakers(e.speakers);
          const merged = e.merged;
          if (merged) setLines((old) => old.map((l) => (l.speaker === merged.from ? { ...l, speaker: merged.into } : l)));
        }
      },
      setUp,
    );
    return () => {
      stop();
      setLines([]);
      setPartial("");
    };
  }, [session, lane]);

  /** The name given, "Speaker 2" for a voice not yet named, else "Talkback". */
  function who(line: Line): string {
    if (line.name) return line.name;
    const at = speakers.findIndex((s) => s.id === line.speaker);
    return at < 0 ? "Talkback" : speakers[at]?.name || `Speaker ${at + 1}`;
  }

  return (
    <View style={local.fill}>
      {!up ? <Muted>Reconnecting…</Muted> : deaf ? <Muted>Talkback is not listening.</Muted> : null}
      <FlatList
        inverted={!!lines.length || !!partial}
        data={[...lines].reverse()}
        keyExtractor={(l) => String(l.id)}
        contentContainerStyle={local.list}
        ListHeaderComponent={partial ? <Muted>{partial}</Muted> : undefined}
        ListEmptyComponent={partial ? undefined : <Muted>Nothing heard yet.</Muted>}
        renderItem={({ item }) => (
          <View style={[local.line, { backgroundColor: t.surface, borderColor: t.border }]}>
            <Text style={[styles.body, { color: t.text }]}>{item.text}</Text>
            <Text style={[styles.meta, { color: t.muted }]}>
              {who(item)} · {clock(item.ts)}
            </Text>
          </View>
        )}
      />
    </View>
  );
}

const local = StyleSheet.create({
  fill: { flex: 1 },
  list: { padding: 18, paddingTop: 4, gap: 10, flexGrow: 1 },
  line: { borderWidth: 1, borderRadius: 16, padding: 12, gap: 6 },
});

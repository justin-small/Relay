import { router } from "expo-router";
import { useCallback, useEffect, useState } from "react";
import { ScrollView, Text, View } from "react-native";
import { ActionButton, Card, commonStyles, Muted, PageHeader, Screen } from "../components";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { styles } from "./styles";

type Entry = { id: number; at: string; actor_name: string | null; token_name?: string | null; summary: string };

/** What the crew has been doing, newest first, for those who may read it. */
export function ActivityScreen() {
  const t = useTheme();
  const request = useCrewStore((s) => s.request);
  const problem = useCrewStore((s) => s.problem);
  const [entries, setEntries] = useState<Entry[] | null>(null);
  const [more, setMore] = useState(false);

  const read = useCallback(
    (before?: number) => request<{ entries: Entry[]; more: boolean }>(`/crew/api/activity${before ? `?before=${before}` : ""}`),
    [request],
  );
  useEffect(() => {
    void read().then((data) => {
      if (!data) return;
      setEntries(data.entries);
      setMore(data.more);
    });
  }, [read]);

  async function older() {
    const data = await read(entries?.at(-1)?.id);
    if (!data) return;
    setEntries((old) => [...(old ?? []), ...data.entries]);
    setMore(data.more);
  }

  return (
    <Screen>
      <PageHeader title="Activity" back={() => router.back()} />
      <ScrollView contentContainerStyle={commonStyles.scroll}>
        {problem ? <Text style={{ color: t.warning }}>{problem}</Text> : null}
        {entries?.length === 0 ? <Muted>Nothing yet.</Muted> : null}
        {entries?.length ? (
          <Card>
            {entries.map((e) => (
              <View key={e.id} style={[styles.row, { borderBottomColor: t.border }]}>
                <View style={styles.grow}>
                  <Text style={[styles.body, { color: t.text }]}>{e.summary}</Text>
                  <Muted>
                    {e.actor_name || e.token_name || "Relay"} · {new Date(e.at).toLocaleString([], { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" })}
                  </Muted>
                </View>
              </View>
            ))}
          </Card>
        ) : null}
        {more ? <ActionButton title="Show older" secondary onPress={() => void older()} /> : null}
      </ScrollView>
    </Screen>
  );
}

import { router } from "expo-router";
import { useCallback, useState } from "react";
import { ScrollView, Text, View } from "react-native";
import { ActionButton, Card, Cells, Columns, commonStyles, Muted, PageHeader, Screen, SectionTitle } from "../components";
import type { Arrivals, ChecklistBoard, Sent } from "../data/types";
import { clock } from "../format";
import { useDraft, useLive } from "../hooks";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { Chips } from "./Chips";
import { Field } from "./Field";
import { styles } from "./styles";

const views = [
  { key: "arrivals", label: "Arrivals" },
  { key: "checklists", label: "Checklists" },
  { key: "notify", label: "Notify" },
];

const states: Record<Arrivals["people"][number]["state"], string> = {
  arrived: "Here",
  late_arrival: "Here, late",
  overdue: "Overdue",
  waiting: "Not yet",
  no_account: "No account",
};

/** What someone who runs a team sees: who has arrived, what is left, and a way to reach them. */
export function TeamScreen() {
  const t = useTheme();
  const request = useCrewStore((s) => s.request);
  const problem = useCrewStore((s) => s.problem);
  const [view, setView] = useState("arrivals");
  const [arrivals, setArrivals] = useState<Arrivals | null>(null);
  const [board, setBoard] = useState<ChecklistBoard | null>(null);
  const [sent, setSent] = useState<Sent | null>(null);

  const refresh = useCallback(async () => {
    if (view === "arrivals") {
      const data = await request<Arrivals>("/api/admin/crew/arrivals");
      if (data) setArrivals(data);
    } else if (view === "checklists") {
      const data = await request<ChecklistBoard>("/api/admin/crew/checklists");
      if (data) setBoard(data);
    } else {
      const data = await request<Sent>("/api/admin/crew/notifications");
      if (data) setSent(data);
    }
  }, [request, view]);
  useLive(refresh, 10);

  return (
    <Screen>
      <PageHeader title="Team" back={() => router.back()} />
      <Chips chips={views.map((v) => ({ ...v, on: v.key === view }))} onPress={setView} />
      <ScrollView contentContainerStyle={commonStyles.scroll} keyboardShouldPersistTaps="handled" automaticallyAdjustKeyboardInsets>
        {problem ? <Text style={{ color: t.warning }}>{problem}</Text> : null}

        {view === "arrivals" && arrivals ? (
          <Card>
            <SectionTitle title="Who is here" detail={`${arrivals.arrived} of ${arrivals.total}`} />
            {arrivals.people.length === 0 ? <Muted>Nobody is scheduled today.</Muted> : null}
            <Cells>
            {arrivals.people.map((p, i) => (
              <View key={i} style={[styles.row, { borderBottomColor: t.border }]}>
                <View style={styles.grow}>
                  <Text style={[styles.label, { color: t.text }]}>{p.name}</Text>
                  <Muted>{[p.teams.join(", "), p.call_ts ? `call ${clock(p.call_ts)}` : ""].filter(Boolean).join(" · ")}</Muted>
                </View>
                <Text style={[styles.label, { color: p.state === "arrived" ? t.success : p.state === "overdue" ? t.danger : t.muted }]}>{states[p.state]}</Text>
              </View>
            ))}
            </Cells>
          </Card>
        ) : null}

        {view === "checklists" && board ? (
          <Card>
            <SectionTitle title="Checklists" detail={`${board.done} of ${board.total}`} />
            {board.people.length === 0 ? <Muted>Nobody has a checklist today.</Muted> : null}
            <Cells>
            {board.people.map((p) => (
              <View key={p.user_id} style={[styles.row, { borderBottomColor: t.border }]}>
                <View style={styles.grow}>
                  <Text style={[styles.label, { color: t.text }]}>{p.name}</Text>
                  {p.lists.map((list) => (
                    <Muted key={list.id}>
                      {`${list.title}: ${list.done} of ${list.total}${list.open.length ? `, left: ${list.open.join(", ")}` : ""}`}
                    </Muted>
                  ))}
                </View>
              </View>
            ))}
            </Cells>
          </Card>
        ) : null}

        {view === "notify" && sent ? <Notify sent={sent} onSent={refresh} /> : null}
      </ScrollView>
    </Screen>
  );
}

function Notify({ sent, onSent }: { sent: Sent; onSent: () => Promise<void> }) {
  const t = useTheme();
  const request = useCrewStore((s) => s.request);
  const [message, setMessage] = useDraft("notify");
  const [teams, setTeams] = useState<string[]>([]);
  const [people, setPeople] = useState<number[]>([]);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function send() {
    setBusy(true);
    setNote(null);
    const done = await request<{ people: number; unmatched: string[] }>("/api/admin/crew/notifications", "POST", {
      message,
      teams,
      users: people,
    });
    setBusy(false);
    if (!done) return;
    setMessage("");
    setTeams([]);
    setPeople([]);
    setNote(`Sent to ${done.people}.${done.unmatched.length ? ` No account: ${done.unmatched.join(", ")}.` : ""}`);
    await onSent();
  }

  const flip = <T,>(list: T[], one: T) => (list.includes(one) ? list.filter((x) => x !== one) : [...list, one]);

  return (
    <Columns
      left={
      <Card>
        <SectionTitle title="Send a notification" detail="Fills their screen" />
        {sent.targets.teams.length ? (
          <Chips
            flush
            chips={sent.targets.teams.map((team) => ({ key: team.name, label: `${team.name} (${team.people})`, on: teams.includes(team.name) }))}
            onPress={(name) => setTeams(flip(teams, name))}
          />
        ) : null}
        <Chips
          flush
          chips={sent.targets.people.map((p) => ({ key: String(p.id), label: p.name, on: people.includes(p.id) }))}
          onPress={(id) => setPeople(flip(people, Number(id)))}
        />
        <Field placeholder="Message" value={message} onChangeText={setMessage} autoCapitalize="sentences" autoCorrect maxLength={200} />
        {note ? <Muted>{note}</Muted> : null}
        <ActionButton title={busy ? "Sending…" : "Send"} disabled={busy || !message.trim() || (!teams.length && !people.length)} onPress={() => void send()} />
      </Card>
      }
      right={sent.notifications.slice(0, 10).map((n) => {
        const got = n.people.filter((p) => p.state === "confirmed").length;
        const rest = n.people.filter((p) => p.state !== "confirmed").map((p) => p.name);
        return (
          <Card key={n.id}>
            <Text style={[styles.body, { color: t.text }]}>{n.message}</Text>
            <Muted>{`${clock(n.sent_ts)} · ${got} of ${n.people.length} got it${rest.length ? ` · waiting: ${rest.join(", ")}` : ""}`}</Muted>
          </Card>
        );
      })}
    />
  );
}

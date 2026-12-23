import * as Location from "expo-location";
import { router } from "expo-router";
import { useState } from "react";
import { Pressable, ScrollView, StyleSheet, Text, useWindowDimensions, View } from "react-native";
import { ActionButton, Card, Columns, commonStyles, Muted, PageHeader, Screen, SectionTitle } from "../components";
import { clock, initials, serviceTime } from "../format";
import { useRepeat } from "../hooks";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { ProfileSheet } from "./ProfileSheet";
import { styles } from "./styles";

export function HomeScreen() {
  const t = useTheme();
  const me = useCrewStore((s) => s.me);
  const demo = useCrewStore((s) => !!s.session?.demo);
  const today = useCrewStore((s) => s.today);
  const plan = useCrewStore((s) => s.plan);
  const checkin = useCrewStore((s) => s.checkin);
  const lists = useCrewStore((s) => s.lists);
  const problem = useCrewStore((s) => s.problem);
  const refreshHome = useCrewStore((s) => s.refreshHome);
  const checkIn = useCrewStore((s) => s.checkIn);
  const [sheet, setSheet] = useState(false);
  const [finding, setFinding] = useState(false);
  const [locationNote, setLocationNote] = useState<string | null>(null);

  // Not useLive: the first tab gets no focus event when signing in swaps the screens.
  useRepeat(refreshHome, 30, true);

  async function arriveByLocation() {
    if (demo) return checkIn();
    setFinding(true);
    setLocationNote(null);
    try {
      const permission = await Location.requestForegroundPermissionsAsync();
      if (!permission.granted) {
        setLocationNote("Allow location in this device's settings to check in, then try again.");
      } else {
        const { coords } = await Location.getCurrentPositionAsync({ accuracy: Location.Accuracy.High });
        await checkIn({ lat: coords.latitude, lon: coords.longitude, accuracy: coords.accuracy ?? 0 });
      }
    } catch {
      setLocationNote("This device could not find where it is.");
    }
    setFinding(false);
  }

  const items = plan?.items.filter((i) => i.kind !== "header") ?? [];
  const at = items.findIndex((i) => i.state === "current");
  const now = at >= 0 ? items[at] : undefined;
  const next = at >= 0 ? items[at + 1] : items.find((i) => i.state !== "done");
  const open = lists.flatMap((l) => l.items).filter((i) => !i.done_ts).length;
  const total = lists.reduce((sum, l) => sum + l.items.length, 0);
  const name = me?.name || me?.username || "";

  return (
    <Screen>
      <PageHeader
        title={name ? `Hi, ${name.split(" ")[0]}` : "Home"}
        trailing={
          <Pressable onPress={() => setSheet(true)} accessibilityRole="button" accessibilityLabel="Open profile" hitSlop={8}>
            <Text maxFontSizeMultiplier={1} style={[local.avatar, { color: t.text, backgroundColor: t.surfaceRaised }]}>{initials(name)}</Text>
          </Pressable>
        }
      />
      <ScrollView contentContainerStyle={commonStyles.scroll}>
        {problem ? <Text style={{ color: t.warning }}>{problem}</Text> : null}
        {demo ? <Muted>Demo with sample data. To leave it, open your profile.</Muted> : null}

        <Columns
          left={<>
        {plan && (now || next) ? (
          <View style={[local.hero, { backgroundColor: t.hero }]}>
            <Text style={[styles.meta, { color: t.heroMuted }]}>{[plan.title, serviceTime(plan.time)].filter(Boolean).join(" · ")}</Text>
            <Text style={[local.heroEyebrow, { color: t.heroAccent }]}>{now ? "ON STAGE NOW" : "NOT STARTED"}</Text>
            <Text maxFontSizeMultiplier={1.4} style={[local.heroTitle, { color: t.heroText }]}>{(now ?? next)?.title}</Text>
            {now && next ? <Text style={{ color: t.heroMuted }}>{`Up next: ${next.title} ${clock(next.planned, plan.zone)}`}</Text> : null}
          </View>
        ) : null}

        <Card>
          <SectionTitle title="Your day" detail={today?.teams.join(", ") || today?.role} />
          {today?.call ? <Line when={clock(today.call.ts, today.zone)} what={`Call time${until(today.call.ts)}`} /> : null}
          {total ? <Line when={open ? "Now" : "Done"} what={open ? `Checklist, ${open} left` : "Checklist done"} /> : null}
          {plan?.time ? <Line when={serviceTime(plan.time)} what="Service" /> : null}
          {!today?.call && !total && !plan?.time ? <Muted>Nothing planned for you today.</Muted> : null}
          {checkin?.arrived ? (
            <Text style={[styles.label, { color: t.success }]}>Checked in {clock(checkin.ts)}</Text>
          ) : checkin?.geofence ? (
            <>
              <Muted>{demo
                ? "Try checking in without sharing your location."
                : "Check in sends your current location to your church’s Relay once to confirm you’re on site. Relay saves the check-in without your coordinates."}</Muted>
              <ActionButton title={finding ? "Finding you…" : "Check in"} disabled={finding} onPress={() => void arriveByLocation()} />
            </>
          ) : checkin ? (
            <Muted>You are checked in by yourself when your phone is on the church Wi-Fi.</Muted>
          ) : null}
          {locationNote ? <Muted>{locationNote}</Muted> : null}
        </Card>

        <PreServiceCard />

        {me?.permissions?.includes("crew.page") ? <ActionButton title="Team: arrivals, checklists, notify" secondary onPress={() => router.push("/team")} /> : null}

          </>}
          right={<>
        {plan?.notes.length ? (
          <Card>
            <SectionTitle title="Notes" />
            {plan.notes.map((note, i) => (
              <View key={i}>
                <Text style={[styles.meta, { color: t.muted }]}>{[note.category, ...note.teams].join(" · ")}</Text>
                <Text style={[styles.body, { color: t.text }]}>{note.text}</Text>
              </View>
            ))}
          </Card>
        ) : null}

        <Card>
          <SectionTitle title="Full plan" detail={items.length ? `${items.length} items` : undefined} />
          {plan ? (
            plan.items.map((item, i) => (
              <Line key={i} when={clock(item.planned, plan.zone)} what={item.title} strong={item.state === "current"} faded={item.state === "done"} />
            ))
          ) : (
            <Muted>No plan for today.</Muted>
          )}
        </Card>
          </>}
        />
      </ScrollView>
      <ProfileSheet visible={sheet} onClose={() => setSheet(false)} />
    </Screen>
  );
}

/** The booth's pre-service check: what is not ready, or that all of it is. Nothing when Relay has nothing to check. */
function PreServiceCard() {
  const t = useTheme();
  const check = useCrewStore((s) => s.preservice);
  if (!check || !(check.routes.length + check.ready.length + check.modules.length)) return null;
  const bad = [
    ...check.routes.filter((r) => r.state !== "ok").map((r) => [r.label || "Routes", r.state === "differs" ? "Differs" : "Unknown"]),
    ...check.ready.flatMap((g) => g.rows.filter((r) => !r.ok).map((r) => [`${g.label}: ${r.name}`, r.detail])),
    ...check.modules.map((m) => [m.name, "Has a problem"]),
  ];
  return (
    <Card>
      <SectionTitle title="Pre-service check" detail={bad.length ? `${bad.length} to look at` : "All ready"} />
      {bad.map(([what, why], i) => (
        <View key={i}>
          <Text style={[styles.body, { color: t.text }]}>{what}</Text>
          <Text style={[styles.meta, { color: t.warning }]}>{why}</Text>
        </View>
      ))}
    </Card>
  );
}

/** How long until a time (seconds since 1970), when it is today and still ahead. */
function until(ts: number): string {
  const minutes = Math.ceil((ts - Date.now() / 1000) / 60);
  if (minutes <= 0 || minutes > 12 * 60) return "";
  return minutes < 60 ? `, in ${minutes} min` : `, in ${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

function Line({ when, what, strong, faded }: { when: string; what: string; strong?: boolean; faded?: boolean }) {
  const t = useTheme();
  // At large text there is no room beside the time: the words go under it rather than break apart.
  const large = useWindowDimensions().fontScale > 1.3;
  return (
    <View style={[styles.row, local.line, large && local.stacked, { borderBottomColor: t.border }]}>
      <Text style={[styles.time, { color: t.muted }]}>{when}</Text>
      <Text style={[styles.body, !large && local.beside, { color: faded ? t.muted : t.text, fontWeight: strong ? "700" : "400" }]}>{what}</Text>
    </View>
  );
}

const local = StyleSheet.create({
  avatar: { width: 40, height: 40, borderRadius: 20, overflow: "hidden", textAlign: "center", lineHeight: 40, fontWeight: "800" },
  hero: { borderRadius: 24, padding: 20, gap: 8 },
  heroEyebrow: { fontSize: 11, fontWeight: "800", letterSpacing: 1.2, marginTop: 8 },
  heroTitle: { fontSize: 30, lineHeight: 35, fontWeight: "700" },
  line: { minHeight: 40 },
  stacked: { flexDirection: "column", alignItems: "flex-start", gap: 2 },
  beside: { flex: 1 },
});

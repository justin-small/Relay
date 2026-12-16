import { Pressable, ScrollView, Text } from "react-native";
import { router } from "expo-router";
import { ActionButton, Card, commonStyles, Grid, Icon, Muted, PageHeader, Screen, SectionTitle } from "../components";
import { useLive } from "../hooks";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { styles } from "./styles";

export function ChecklistScreen() {
  const t = useTheme();
  const lists = useCrewStore((s) => s.lists);
  const problem = useCrewStore((s) => s.problem);
  const refresh = useCrewStore((s) => s.refreshLists);
  const tick = useCrewStore((s) => s.tick);
  const editor = useCrewStore((s) => s.editsLists);
  useLive(refresh, 30);
  return (
    <Screen>
      <PageHeader title="Checklist" />
      <ScrollView contentContainerStyle={commonStyles.scroll}>
        {problem ? <Text style={{ color: t.warning }}>{problem}</Text> : null}
        {lists.length === 0 ? <Muted>No checklist for you today.</Muted> : null}
        <Grid>
        {lists.map((list) => (
          <Card key={list.id}>
            <SectionTitle title={list.title} detail={`${list.items.filter((i) => i.done_ts).length} of ${list.items.length}`} />
            {list.items.map((item) => (
              <Pressable key={item.id} accessibilityRole="checkbox" accessibilityState={{ checked: !!item.done_ts }} onPress={() => void tick(item.id, !item.done_ts)} style={[styles.row, { borderBottomColor: t.border }]}>
                <Icon name={item.done_ts ? { ios: "checkmark.circle.fill", android: "check_circle", web: "check_circle" } : { ios: "circle", android: "radio_button_unchecked", web: "radio_button_unchecked" }} color={item.done_ts ? t.success : t.muted} />
                <Text style={[styles.body, styles.grow, { color: item.done_ts ? t.muted : t.text, textDecorationLine: item.done_ts ? "line-through" : "none" }]}>{item.text}</Text>
              </Pressable>
            ))}
          </Card>
        ))}
        </Grid>
        {editor ? <ActionButton title="Edit checklists" secondary onPress={() => router.push("/edit-lists")} /> : null}
      </ScrollView>
    </Screen>
  );
}

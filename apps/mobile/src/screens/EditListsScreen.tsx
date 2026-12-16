import { router } from "expo-router";
import { useCallback, useState } from "react";
import { Alert, Pressable, ScrollView, Text } from "react-native";
import { ActionButton, Card, commonStyles, Grid, Muted, PageHeader, Screen, SectionTitle } from "../components";
import type { Template, Templates } from "../data/types";
import { useLive } from "../hooks";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { Chips } from "./Chips";
import { Field } from "./Field";

type Draft = { id: number | null; title: string; position: string; ref: string; items: string };

/** For team leads and operators: add, change and remove checklists. */
export function EditListsScreen() {
  const t = useTheme();
  const request = useCrewStore((s) => s.request);
  const problem = useCrewStore((s) => s.problem);
  const [data, setData] = useState<Templates | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);

  const refresh = useCallback(async () => {
    const answer = await request<Templates>("/crew/api/checklists/templates");
    if (answer) setData(answer);
  }, [request]);
  useLive(refresh, 60);

  const choices = data
    ? [...(data.all ? [{ ref: "", label: "Everyone", name: "" }] : []), ...data.picks.map((p) => ({ ...p, name: p.label }))]
    : [];

  function start(list?: Template) {
    const first = choices[0];
    setDraft(
      list
        ? { id: list.id, title: list.title, position: list.position, ref: list.position_ref, items: list.items.map((i) => i.text).join("\n") }
        : { id: null, title: "", position: first?.name ?? "", ref: first?.ref ?? "", items: "" },
    );
  }

  async function save() {
    if (!draft) return;
    const path = `/crew/api/checklists/templates${draft.id === null ? "" : `/${draft.id}`}`;
    const answer = await request<Templates>(path, draft.id === null ? "POST" : "PUT", {
      title: draft.title,
      position: draft.position,
      position_ref: draft.ref,
      items: draft.items.split("\n"),
    });
    if (!answer) return;
    setData(answer);
    setDraft(null);
  }

  function askRemove(list: Template) {
    Alert.alert(`Remove ${list.title}?`, "It is removed for everyone, and cannot be brought back.", [
      { text: "Keep", style: "cancel" },
      {
        text: "Remove",
        style: "destructive",
        onPress: () =>
          void request<Templates>(`/crew/api/checklists/templates/${list.id}`, "DELETE").then((answer) => {
            if (answer) setData(answer);
          }),
      },
    ]);
  }

  const chosen = (c: { ref: string; name: string }) => !!draft && (c.ref ? c.ref === draft.ref : !draft.ref && c.name === draft.position);

  return (
    <Screen>
      <PageHeader title="Edit checklists" back={() => router.back()} />
      <ScrollView contentContainerStyle={commonStyles.scroll} keyboardShouldPersistTaps="handled" automaticallyAdjustKeyboardInsets>
        {problem ? <Text style={{ color: t.warning }}>{problem}</Text> : null}
        {draft ? (
          <Card>
            <SectionTitle title={draft.id === null ? "New checklist" : "Change checklist"} />
            <Chips
              flush
              chips={choices.map((c, i) => ({ key: String(i), label: c.label, on: chosen(c) }))}
              onPress={(key) => {
                const c = choices[Number(key)];
                if (c) setDraft({ ...draft, position: c.name, ref: c.ref });
              }}
            />
            <Field placeholder="Title" value={draft.title} onChangeText={(title) => setDraft({ ...draft, title })} autoCapitalize="sentences" />
            <Field
              placeholder="One item on each line"
              value={draft.items}
              onChangeText={(items) => setDraft({ ...draft, items })}
              autoCapitalize="sentences"
              multiline
              style={{ minHeight: 140, textAlignVertical: "top" }}
            />
            <ActionButton title="Save" disabled={!draft.title.trim() || !draft.items.trim()} onPress={() => void save()} />
            <ActionButton title="Cancel" secondary onPress={() => setDraft(null)} />
          </Card>
        ) : (
          <>
            <Grid>
            {data?.templates.map((list) => (
              <Card key={list.id}>
                <Pressable accessibilityRole="button" accessibilityHint="Changes this checklist" onPress={() => start(list)}>
                  <SectionTitle title={list.title} detail={list.position || "Everyone"} />
                  <Muted>{list.items.map((i) => i.text).join(", ")}</Muted>
                </Pressable>
                <ActionButton title="Remove" secondary destructive onPress={() => askRemove(list)} />
              </Card>
            ))}
            </Grid>
            {data ? <ActionButton title="New checklist" onPress={() => start()} /> : null}          </>
        )}
      </ScrollView>
    </Screen>
  );
}

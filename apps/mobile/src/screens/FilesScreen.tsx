import * as Sharing from "expo-sharing";
import * as WebBrowser from "expo-web-browser";
import { useState } from "react";
import { Alert, Pressable, ScrollView, Text, View } from "react-native";
import { ActionButton, Card, Cells, commonStyles, Icon, Muted, PageHeader, Screen } from "../components";
import { download, explain } from "../data/relay";
import type { Resource } from "../data/types";
import { useLive } from "../hooks";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { AddFile, type Pick } from "./AddFile";
import { EmbeddedPage } from "./EmbeddedPage";
import { Field } from "./Field";
import { styles } from "./styles";

type Manage = { resources: Resource[]; picks: Pick[]; all: boolean };

export function FilesScreen() {
  const t = useTheme();
  const session = useCrewStore((s) => s.session);
  const resources = useCrewStore((s) => s.resources);
  const editor = useCrewStore((s) => s.editsFiles);
  const problem = useCrewStore((s) => s.problem);
  const refresh = useCrewStore((s) => s.refreshFiles);
  const request = useCrewStore((s) => s.request);
  const [query, setQuery] = useState("");
  const [opening, setOpening] = useState<number | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [manage, setManage] = useState<Manage | null>(null);
  const [adding, setAdding] = useState(false);
  const [page, setPage] = useState<Resource | null>(null);
  useLive(refresh, 60);

  async function loadManage(): Promise<Manage | null> {
    const data = await request<Manage>("/crew/api/resources/manage");
    setManage(data);
    return data;
  }

  async function startAdding() {
    if (await loadManage()) setAdding(true);
  }

  /** Holding a row removes it, for someone who may. */
  async function askRemove(resource: Resource) {
    const data = manage ?? (await loadManage());
    if (!data?.resources.some((r) => r.id === resource.id)) return setNote("You cannot remove that one.");
    Alert.alert(`Remove ${resource.title}?`, "It is removed for everyone, and cannot be brought back.", [
      { text: "Keep", style: "cancel" },
      {
        text: "Remove",
        style: "destructive",
        onPress: () => void request(`/crew/api/resources/${resource.id}`, "DELETE").then(refresh),
      },
    ]);
  }

  async function show(resource: Resource) {
    if (!session || opening !== null) return;
    setNote(null);
    setOpening(resource.id);
    try {
      if (resource.kind === "file") {
        // The title is the operator's: only letters, digits, spaces and a few marks become part of a file name.
        const safe = resource.title.replace(/[^\p{L}\p{N} ._-]+/gu, "_").slice(0, 80);
        const uri = await download(session, `/crew/api/resources/${resource.id}/file`, `${resource.id}-${safe}.${resource.ext}`);
        await Sharing.shareAsync(uri);
      } else if (resource.url && /^https?:\/\//i.test(resource.url)) {
        if (resource.kind === "embed") {
          setPage(resource);
          setOpening(null);
          return;
        }
        // In the app's own browser view, so the person comes straight back.
        await WebBrowser.openBrowserAsync(resource.url);
      } else {
        setNote("That link cannot be opened.");
      }
    } catch (error) {
      setNote(explain(error));
    }
    setOpening(null);
  }

  const wanted = query.trim().toLowerCase();
  const shown = resources.filter((r) => r.title.toLowerCase().includes(wanted));
  return (
    <Screen>
      <PageHeader title="Files" />
      <ScrollView contentContainerStyle={commonStyles.scroll} keyboardShouldPersistTaps="handled">
        {problem || note ? <Text style={{ color: t.warning }}>{note ?? problem}</Text> : null}
        <Field placeholder="Search files and links" value={query} onChangeText={setQuery} />
        <Card>
          {shown.length === 0 ? <Muted>{wanted ? "No matching files or links." : "No files or links for you today."}</Muted> : null}
          <Cells>
          {shown.map((r) => (
            <Pressable key={r.id} accessibilityRole="button" onPress={() => void show(r)} onLongPress={editor ? () => void askRemove(r) : undefined} style={[styles.row, { borderBottomColor: t.border }]}>
              <View style={styles.grow}>
                <Text style={[styles.label, { color: t.text }]}>{r.title}</Text>
                <Muted>{[r.kind === "file" ? r.ext?.toUpperCase() : r.kind === "embed" ? "Page" : "Link", r.position].filter(Boolean).join(" · ")}</Muted>
              </View>
              {opening === r.id ? <Muted>Opening…</Muted> : <Icon name={{ ios: "chevron.forward", android: "chevron_right", web: "chevron_right" }} color={t.muted} size={14} />}
            </Pressable>
          ))}
          </Cells>
        </Card>
        {editor ? (
          <>
            <ActionButton title="Add a file or link" secondary onPress={() => void startAdding()} />
            <Muted>Hold a row to remove it.</Muted>
          </>
        ) : null}
      </ScrollView>
      {page?.url ? <EmbeddedPage title={page.title} url={page.url} onClose={() => setPage(null)} /> : null}
      {adding && manage ? (
        <AddFile
          picks={manage.picks}
          everyone={manage.all}
          onClose={() => {
            setAdding(false);
            setManage(null);
            void refresh();
          }}
        />
      ) : null}
    </Screen>
  );
}

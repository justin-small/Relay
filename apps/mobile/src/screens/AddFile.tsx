import * as DocumentPicker from "expo-document-picker";
import { useState } from "react";
import { Modal, ScrollView, Text } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { ActionButton, commonStyles, Muted, SectionTitle } from "../components";
import { explain, upload } from "../data/relay";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { Chips } from "./Chips";
import { Field } from "./Field";

export type Pick = { ref: string; label: string; name?: string };

/** Adds a link or a file for a position. Relay decides who may. */
export function AddFile({ picks, everyone, onClose }: { picks: Pick[]; everyone: boolean; onClose: () => void }) {
  const t = useTheme();
  const session = useCrewStore((s) => s.session);
  const request = useCrewStore((s) => s.request);
  const problem = useCrewStore((s) => s.problem);
  const choices: Pick[] = everyone ? [{ ref: "", label: "Everyone", name: "" }, ...picks] : picks;
  const [chosen, setChosen] = useState(0);
  const [title, setTitle] = useState("");
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const pick = choices[chosen];
  const position = pick ? (pick.name ?? pick.label) : "";

  async function addLink() {
    if (!pick) return;
    setBusy(true);
    const done = await request("/crew/api/resources/link", "POST", {
      kind: "link",
      title,
      url,
      position,
      position_ref: pick.ref,
    });
    setBusy(false);
    if (done) onClose();
  }

  async function addFile() {
    if (!session || !pick) return;
    setNote(null);
    const picked = await DocumentPicker.getDocumentAsync({ copyToCacheDirectory: true });
    const file = picked.assets?.[0];
    if (!file) return;
    setBusy(true);
    const query = new URLSearchParams({
      title: title.trim() || file.name,
      position,
      position_ref: pick.ref,
    });
    try {
      await upload(session, `/crew/api/resources/file?${query.toString()}`, file.uri);
      onClose();
    } catch (error) {
      setNote(explain(error));
      setBusy(false);
    }
  }

  return (
    <Modal visible animationType="slide" onRequestClose={onClose}>
      <SafeAreaView style={{ flex: 1, backgroundColor: t.background }}>
        <ScrollView contentContainerStyle={[commonStyles.scroll, { paddingTop: 18 }]} keyboardShouldPersistTaps="handled">
          <SectionTitle title="Add a file or link" />
          <Muted>Who is it for?</Muted>
          <Chips flush chips={choices.map((c, i) => ({ key: String(i), label: c.label, on: i === chosen }))} onPress={(key) => setChosen(Number(key))} />
          <Field placeholder="Title" value={title} onChangeText={setTitle} autoCapitalize="sentences" />
          <Field placeholder="Link address (https://…)" value={url} onChangeText={setUrl} keyboardType="url" />
          {note || problem ? <Text style={{ color: t.warning }}>{note ?? problem}</Text> : null}
          <ActionButton title="Add link" disabled={busy || !pick || !title.trim() || !url.trim()} onPress={() => void addLink()} />
          <ActionButton title={busy ? "Sending…" : "Choose a file to send"} secondary disabled={busy || !pick} onPress={() => void addFile()} />
          <ActionButton title="Cancel" secondary onPress={onClose} />
        </ScrollView>
      </SafeAreaView>
    </Modal>
  );
}

import * as DocumentPicker from "expo-document-picker";
import { useState } from "react";
import { Text } from "react-native";
import { ActionButton, Muted } from "../components";
import { explain, upload } from "../data/relay";
import { useDraft } from "../hooks";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { Chips } from "./Chips";
import { Field } from "./Field";
import { Sheet } from "./Sheet";

export type Pick = { ref: string; label: string; name?: string };

/** Adds a link or a file for a position. Relay decides who may. */
export function AddFile({ picks, everyone, onClose }: { picks: Pick[]; everyone: boolean; onClose: () => void }) {
  const t = useTheme();
  const session = useCrewStore((s) => s.session);
  const request = useCrewStore((s) => s.request);
  const problem = useCrewStore((s) => s.problem);
  const choices: Pick[] = everyone ? [{ ref: "", label: "Everyone", name: "" }, ...picks] : picks;
  const [chosen, setChosen] = useState(0);
  const [title, setTitle] = useDraft("add-file-title");
  const [url, setUrl] = useDraft("add-file-url");
  // Closing it, by either button, throws the words away.
  function close() {
    setTitle("");
    setUrl("");
    onClose();
  }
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
    if (done) close();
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
      close();
    } catch (error) {
      setNote(explain(error));
      setBusy(false);
    }
  }

  return (
    <Sheet title="Add a file or link" action="Cancel" onClose={close}>
          <Muted>Who is it for?</Muted>
          <Chips flush chips={choices.map((c, i) => ({ key: String(i), label: c.label, on: i === chosen }))} onPress={(key) => setChosen(Number(key))} />
          <Field placeholder="Title" value={title} onChangeText={setTitle} autoCapitalize="sentences" />
          <Field placeholder="Link address (https://…)" value={url} onChangeText={setUrl} keyboardType="url" />
          {note || problem ? <Text style={{ color: t.warning }}>{note ?? problem}</Text> : null}
          <ActionButton title="Add link" disabled={busy || !pick || !title.trim() || !url.trim()} onPress={() => void addLink()} />
          <ActionButton title={busy ? "Sending…" : "Choose a file to send"} secondary disabled={busy || !pick} onPress={() => void addFile()} />
    </Sheet>
  );
}

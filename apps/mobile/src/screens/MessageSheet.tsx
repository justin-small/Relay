import { Alert, Text } from "react-native";
import { ActionButton, Muted } from "../components";
import type { Message } from "../data/types";
import { useCrewStore } from "../state/crewStore";
import { useTheme } from "../theme";
import { Sheet } from "./Sheet";
import { styles } from "./styles";

/** What can be done with one chat message: report or block someone else's, delete your own or as a moderator. */
export function MessageSheet({ message, onClose }: { message: Message | null; onClose: () => void }) {
  const t = useTheme();
  const me = useCrewStore((s) => s.me);
  const moderates = useCrewStore((s) => s.moderates);
  const remove = useCrewStore((s) => s.remove);
  const report = useCrewStore((s) => s.report);
  const keepReported = useCrewStore((s) => s.keepReported);
  const block = useCrewStore((s) => s.block);
  const mine = !!message && message.user_id === me?.id;

  function act(work: (id: number) => Promise<unknown>) {
    if (!message) return;
    onClose();
    void work(message.id);
  }

  return (
    <Sheet title="Message" action="Cancel" visible={!!message} onClose={onClose}>
      <Text style={[styles.body, { color: t.text }]}>{message?.body}</Text>
      <Muted>{message?.author}</Muted>
      {mine ? null : (
        <>
          <ActionButton
            title="Report message and author"
            secondary
            onPress={() =>
              act(async (id) => {
                if (await report(id)) Alert.alert("Reported", "Your church's moderators can see it and remove it.");
              })
            }
          />
          {message?.user_id ? (
            <>
              <ActionButton title={`Block ${message.author}`} secondary destructive onPress={() => act(block)} />
              <Muted>You will not see what they write in chat. Unblock them in your profile.</Muted>
            </>
          ) : null}
        </>
      )}
      {moderates && message?.reports ? <ActionButton title="Keep and clear the report" secondary onPress={() => act(keepReported)} /> : null}
      {mine || moderates ? <ActionButton title="Delete for everyone" secondary destructive onPress={() => act(remove)} /> : null}
    </Sheet>
  );
}

import { Modal, Pressable, Text, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { WebView } from "react-native-webview";
import { useTheme } from "../theme";
import { sheetEdges } from "./Sheet";
import { styles } from "./styles";

/** YouTube plays an embedded video only for a page or app that says who it is (its error 153). */
const YOUTUBE = /^https:\/\/(www\.)?youtube(-nocookie)?\.com\//i;
const WHO = { Referer: "https://com.relay.crew/" };

/**
 * A page a church set up to be shown inside Relay (Relay allows only the sites its operator listed). It gets no
 * session, no cookies of Relay's and no way back into the app.
 */
export function EmbeddedPage({ title, url, onClose }: { title: string; url: string; onClose: () => void }) {
  const t = useTheme();
  return (
    <Modal visible animationType="slide" presentationStyle="pageSheet" allowSwipeDismissal onRequestClose={onClose}>
      <SafeAreaView edges={sheetEdges} style={[styles.sheet, { backgroundColor: t.background }]}>
        <View style={styles.sheetBar}>
          <Text accessibilityRole="header" numberOfLines={1} style={[styles.sheetTitle, { color: t.text }]}>{title}</Text>
          <Pressable accessibilityRole="button" onPress={onClose} style={styles.sheetAction}>
            <Text style={[styles.sheetActionText, { color: t.success, textAlign: "right" }]}>Done</Text>
          </Pressable>
        </View>
        <WebView
          source={{ uri: url, headers: YOUTUBE.test(url) ? WHO : undefined }}
          originWhitelist={["https://*", "http://*"]}
          incognito
          setSupportMultipleWindows={false}
          allowsInlineMediaPlayback
          style={{ flex: 1, backgroundColor: t.background }}
        />
      </SafeAreaView>
    </Modal>
  );
}

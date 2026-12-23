import { Modal, Pressable, Text, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { WebView } from "react-native-webview";
import { useTheme } from "../theme";
import { styles } from "./styles";

/**
 * A page a church set up to be shown inside Relay (Relay allows only the sites its operator listed). It gets no
 * session, no cookies of Relay's and no way back into the app.
 */
export function EmbeddedPage({ title, url, onClose }: { title: string; url: string; onClose: () => void }) {
  const t = useTheme();
  return (
    <Modal visible animationType="slide" presentationStyle="pageSheet" allowSwipeDismissal onRequestClose={onClose}>
      <SafeAreaView edges={["left", "right", "bottom"]} style={[styles.sheet, { backgroundColor: t.background }]}>
        <View style={styles.sheetBar}>
          <Text accessibilityRole="header" numberOfLines={1} style={[styles.sheetTitle, { color: t.text }]}>{title}</Text>
          <Pressable accessibilityRole="button" onPress={onClose} style={styles.sheetAction}>
            <Text style={[styles.sheetActionText, { color: t.success, textAlign: "right" }]}>Done</Text>
          </Pressable>
        </View>
        <WebView
          source={{ uri: url }}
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

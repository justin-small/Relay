import type { PropsWithChildren } from "react";
import { Modal, Platform, Pressable, ScrollView, Text, View } from "react-native";
import { SafeAreaView, type Edge } from "react-native-safe-area-context";
import { commonStyles } from "../components";
import { useTheme } from "../theme";
import { styles } from "./styles";

/** Android has no page sheet: the modal fills the screen, and its bar would sit under the status bar. */
export const sheetEdges: Edge[] = Platform.OS === "android" ? ["top", "left", "right", "bottom"] : ["left", "right", "bottom"];

/** An iOS page sheet: a title, its closing action at the top, and swipe down to dismiss. */
export function Sheet({
  title,
  action,
  visible = true,
  onClose,
  children,
}: PropsWithChildren<{ title: string; action: string; visible?: boolean; onClose: () => void }>) {
  const t = useTheme();
  return (
    <Modal visible={visible} animationType="slide" presentationStyle="pageSheet" allowSwipeDismissal onRequestClose={onClose}>
      <SafeAreaView edges={sheetEdges} style={[styles.sheet, { backgroundColor: t.background }]}>
        <View style={styles.sheetBar}>
          <Text accessibilityRole="header" style={[styles.sheetTitle, { color: t.text }]}>{title}</Text>
          <Pressable accessibilityRole="button" onPress={onClose} style={styles.sheetAction}>
            <Text style={[styles.sheetActionText, { color: t.success, textAlign: "right" }]}>{action}</Text>
          </Pressable>
        </View>
        <ScrollView contentContainerStyle={[commonStyles.scroll, { paddingTop: 8 }]} keyboardShouldPersistTaps="handled" automaticallyAdjustKeyboardInsets>
          {children}
        </ScrollView>
      </SafeAreaView>
    </Modal>
  );
}

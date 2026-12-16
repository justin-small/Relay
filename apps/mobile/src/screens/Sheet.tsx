import type { PropsWithChildren } from "react";
import { Modal, Pressable, ScrollView, Text, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { commonStyles } from "../components";
import { useTheme } from "../theme";
import { styles } from "./styles";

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
      <SafeAreaView edges={["left", "right", "bottom"]} style={[styles.sheet, { backgroundColor: t.background }]}>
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

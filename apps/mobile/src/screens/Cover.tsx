import type { PropsWithChildren } from "react";
import { Modal, Platform, StyleSheet, View } from "react-native";
import { FullWindowOverlay } from "react-native-screens";

/**
 * Fills the screen above everything, open sheets included. iOS may refuse a second modal from the root while a
 * screen's sheet is up, so there it is a window overlay.
 */
export function Cover({ children }: PropsWithChildren) {
  if (Platform.OS === "ios") {
    return (
      <FullWindowOverlay>
        <View accessibilityViewIsModal style={StyleSheet.absoluteFill}>{children}</View>
      </FullWindowOverlay>
    );
  }
  return (
    <Modal visible animationType="fade" onRequestClose={() => {}}>
      {children}
    </Modal>
  );
}

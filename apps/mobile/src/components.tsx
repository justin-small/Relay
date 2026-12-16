import type { PropsWithChildren, ReactNode } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { useTheme, type Theme } from "./theme";

export function Screen({
  children,
  backgroundColor,
}: PropsWithChildren<{ backgroundColor?: string }>) {
  const t = useTheme();
  return (
    <SafeAreaView
      edges={["top", "left", "right"]}
      style={[styles.screen, { backgroundColor: backgroundColor ?? t.background }]}
    >
      {children}
    </SafeAreaView>
  );
}

export function PageHeader({
  title,
  trailing,
}: {
  title: string;
  trailing?: ReactNode;
}) {
  const t = useTheme();
  return (
    <View style={styles.header}>
      <View style={styles.brand}>
        <View style={[styles.brandMark, { backgroundColor: t.accent }]} />
        <Text style={[styles.eyebrow, { color: t.muted }]}>RELAY CREW</Text>
      </View>
      <View style={styles.headerLine}>
        <Text style={[styles.title, { color: t.text }]}>{title}</Text>
        {trailing}
      </View>
    </View>
  );
}

export function Card({
  children,
  style,
}: PropsWithChildren<{ style?: object }>) {
  const t = useTheme();
  return (
    <View
      style={[
        styles.card,
        { backgroundColor: t.surface, borderColor: t.border },
        style,
      ]}
    >
      {children}
    </View>
  );
}

export function SectionTitle({
  title,
  detail,
}: {
  title: string;
  detail?: string;
}) {
  const t = useTheme();
  return (
    <View style={styles.sectionTitle}>
      <Text style={[styles.heading, { color: t.text }]}>{title}</Text>
      {detail ? (
        <Text style={[styles.bodySmall, { color: t.muted }]}>{detail}</Text>
      ) : null}
    </View>
  );
}

export function ActionButton({
  title,
  onPress,
  secondary = false,
  disabled = false,
}: {
  title: string;
  onPress: () => void;
  secondary?: boolean;
  disabled?: boolean;
}) {
  const t = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => [
        styles.button,
        {
          backgroundColor: secondary ? t.surfaceRaised : t.accent,
          opacity: disabled ? 0.48 : 1,
          transform: [{ scale: pressed && !disabled ? 0.98 : 1 }],
        },
      ]}
    >
      <Text
        style={[
          styles.buttonText,
          { color: secondary ? t.text : t.accentText },
        ]}
      >
        {title}
      </Text>
    </Pressable>
  );
}

export function Muted({ children }: PropsWithChildren) {
  const t = useTheme();
  return <Text style={[styles.bodySmall, { color: t.muted }]}>{children}</Text>;
}

export function Row({ children }: PropsWithChildren) {
  return <View style={styles.row}>{children}</View>;
}

export const commonStyles = StyleSheet.create({
  scroll: { paddingHorizontal: 18, paddingBottom: 28, gap: 14 },
  body: { fontSize: 16, lineHeight: 23 },
  label: { fontSize: 14, fontWeight: "600" },
});

export function chipStyle(t: Theme, active: boolean) {
  return {
    backgroundColor: active ? t.accent : t.surfaceRaised,
    borderColor: active ? t.accent : t.border,
  };
}

const styles = StyleSheet.create({
  screen: { flex: 1 },
  header: { paddingHorizontal: 20, paddingTop: 10, paddingBottom: 14, gap: 8 },
  brand: { flexDirection: "row", alignItems: "center", gap: 8 },
  brandMark: {
    width: 12,
    height: 12,
    borderRadius: 4,
    transform: [{ rotate: "45deg" }],
  },
  eyebrow: { fontSize: 11, letterSpacing: 1.2, fontWeight: "700" },
  headerLine: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    minHeight: 38,
  },
  title: { fontSize: 34, lineHeight: 40, fontWeight: "700", letterSpacing: -0.7 },
  card: { borderWidth: StyleSheet.hairlineWidth, borderRadius: 20, padding: 17, gap: 13 },
  sectionTitle: {
    flexDirection: "row",
    alignItems: "baseline",
    justifyContent: "space-between",
    gap: 8,
  },
  heading: { fontSize: 17, fontWeight: "700", letterSpacing: -0.2 },
  bodySmall: { fontSize: 13, lineHeight: 19 },
  button: {
    minHeight: 48,
    borderRadius: 16,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 16,
  },
  buttonText: { fontSize: 15, fontWeight: "700" },
  row: { flexDirection: "row", alignItems: "center", gap: 10 },
});

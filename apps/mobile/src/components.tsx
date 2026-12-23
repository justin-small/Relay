import { SymbolView, type SymbolViewProps } from "expo-symbols";
import { Children, createContext, useContext, type PropsWithChildren, type ReactNode } from "react";
import { Platform, Pressable, StyleSheet, Text, useWindowDimensions, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { useTheme, type Theme } from "./theme";

/** The side the tabs run down, if they do. That side's inset is the rail's, so the page must not take it again. */
export const Rail = createContext<"left" | "right" | null>(null);

export function Screen({
  children,
  backgroundColor,
  preserveAndroidFocus = false,
}: PropsWithChildren<{ backgroundColor?: string; preserveAndroidFocus?: boolean }>) {
  const t = useTheme();
  const { width } = useWindowDimensions();
  const rail = useContext(Rail);
  const sides = (["left", "right"] as const).filter((side) => side !== rail);
  return (
    <SafeAreaView
      // With the tabs down the side nothing else keeps the page clear of the system's gesture bar.
      edges={canvasFor(width) === "expanded" ? ["top", "bottom", ...sides] : ["top", ...sides]}
      style={[styles.screen, { backgroundColor: backgroundColor ?? t.background }]}
    >
      {/*
        Scroll views can keep the previous column width after a fold on both Duo and Pixel Fold.
        Chat uses a list and needs the same Android input view to retain keyboard focus.
      */}
      <View key={Platform.OS === "android" && preserveAndroidFocus ? "chat" : Math.round(width)} style={styles.column}>{children}</View>
    </SafeAreaView>
  );
}

/**
 * The window's width class, from its own width and never the device, so a fold, Split View or a resized window
 * moves between them. compact: iPhone and the iPhone Duo's outer screen. medium: the Duo unfolded in portrait,
 * iPad Split View. expanded: the Duo unfolded in landscape, a full iPad.
 */
export type Canvas = "compact" | "medium" | "expanded";

export function canvasFor(width: number): Canvas {
  if (width >= 820) return "expanded";
  return width >= 580 ? "medium" : "compact";
}

export function useCanvas(): Canvas {
  return canvasFor(useWindowDimensions().width);
}

/** Wide enough for two columns: medium and expanded. */
export function useWide() {
  return useCanvas() !== "compact";
}

/** Side by side when wide, one after the other when not. The tree is the same, so typed words survive a resize. */
export function Columns({ left, right, center }: { left: ReactNode; right: ReactNode; center?: boolean }) {
  const wide = useWide();
  return (
    <View style={[styles.stack, wide && styles.columns, wide && center && styles.centered]}>
      <View style={[styles.stack, wide && styles.half]}>{left}</View>
      <View style={[styles.stack, wide && styles.half]}>{right}</View>
    </View>
  );
}

/** Cards dealt into two columns when wide. */
export function Grid({ children }: PropsWithChildren) {
  const wide = useWide();
  const items = Children.toArray(children);
  if (!wide) return <>{items}</>;
  return <Columns left={items.filter((_, i) => i % 2 === 0)} right={items.filter((_, i) => i % 2 === 1)} />;
}

/** Rows of a list, two across when wide. */
export function Cells({ children }: PropsWithChildren) {
  const wide = useWide();
  return (
    <View style={[styles.cells, wide && styles.cellsWide]}>
      {Children.toArray(children).map((child, i) => (
        <View key={i} style={wide && styles.cell}>{child}</View>
      ))}
    </View>
  );
}

/** An SF Symbol on iOS, the matching Material symbol elsewhere. */
export function Icon({ name, color, size = 22 }: { name: SymbolViewProps["name"]; color: string; size?: number }) {
  return <SymbolView name={name} tintColor={color} size={size} />;
}

export function PageHeader({
  title,
  trailing,
  back,
}: {
  title: string;
  trailing?: ReactNode;
  back?: () => void;
}) {
  const t = useTheme();
  return (
    <View style={styles.header}>
      {back ? (
        <Pressable accessibilityRole="button" accessibilityLabel="Back" onPress={back} style={({ pressed }) => [styles.back, { opacity: pressed ? 0.5 : 1 }]}>
          <Icon name={{ ios: "chevron.backward", android: "arrow_back", web: "arrow_back" }} color={t.success} size={20} />
          <Text style={[styles.backText, { color: t.success }]}>Back</Text>
        </Pressable>
      ) : null}
      <View style={styles.headerLine}>
        <Text accessibilityRole="header" maxFontSizeMultiplier={1.4} style={[styles.title, { color: t.text }]}>{title}</Text>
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
      <Text accessibilityRole="header" style={[styles.heading, { color: t.text }]}>{title}</Text>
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
  destructive = false,
}: {
  title: string;
  onPress: () => void;
  secondary?: boolean;
  disabled?: boolean;
  /** Removes or ends something: drawn in the warning red. */
  destructive?: boolean;
}) {
  const t = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ disabled }}
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => [
        styles.button,
        {
          backgroundColor: secondary ? t.surfaceRaised : t.accent,
          opacity: disabled ? 0.48 : pressed ? 0.7 : 1,
        },
      ]}
    >
      <Text
        style={[
          styles.buttonText,
          { color: destructive ? t.danger : secondary ? t.text : t.accentText },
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
  column: { flex: 1, width: "100%", maxWidth: 1200, alignSelf: "center" },
  stack: { gap: 14 },
  columns: { flexDirection: "row", alignItems: "flex-start" },
  centered: { alignItems: "center" },
  half: { flex: 1 },
  cells: { rowGap: 13 },
  cellsWide: { flexDirection: "row", flexWrap: "wrap", justifyContent: "space-between" },
  cell: { width: "48%" },
  header: { paddingHorizontal: 18, paddingTop: 8, paddingBottom: 12 },
  back: { flexDirection: "row", alignItems: "center", alignSelf: "flex-start", gap: 4, minHeight: 44, minWidth: 44 },
  backText: { fontSize: 17 },
  headerLine: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    minHeight: 44,
    gap: 12,
  },
  title: { flexShrink: 1, fontSize: 34, lineHeight: 41, fontWeight: "700" },
  card: { borderWidth: StyleSheet.hairlineWidth, borderRadius: 20, padding: 17, gap: 13 },
  sectionTitle: {
    flexDirection: "row",
    alignItems: "baseline",
    justifyContent: "space-between",
    // At large text the detail moves under the heading instead of running out of the card.
    flexWrap: "wrap",
    gap: 8,
  },
  heading: { flexShrink: 1, fontSize: 17, fontWeight: "600" },
  bodySmall: { fontSize: 15, lineHeight: 20 },
  button: {
    minHeight: 48,
    borderRadius: 16,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 16,
    paddingVertical: 8,
  },
  buttonText: { fontSize: 17, fontWeight: "600", textAlign: "center" },
  row: { flexDirection: "row", alignItems: "center", gap: 10 },
});

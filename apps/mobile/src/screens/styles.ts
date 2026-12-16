import { StyleSheet } from "react-native";

// Sizes are Apple's text styles at the default reading size; React Native scales them with Dynamic Type.
export const styles = StyleSheet.create({
  input: { minHeight: 48, borderWidth: 1, borderRadius: 13, paddingHorizontal: 14, fontSize: 17 },
  body: { fontSize: 17, lineHeight: 22 },
  meta: { fontSize: 12, lineHeight: 16 },
  label: { fontSize: 17, fontWeight: "600" },
  row: { minHeight: 52, flexDirection: "row", alignItems: "center", gap: 12, borderBottomWidth: StyleSheet.hairlineWidth, paddingVertical: 8 },
  grow: { flex: 1 },
  time: { minWidth: 76, fontSize: 15, fontWeight: "600" },
  chips: { flexDirection: "row", flexWrap: "wrap", gap: 8, paddingHorizontal: 18, paddingBottom: 10 },
  chip: { minHeight: 44, minWidth: 44, justifyContent: "center", alignItems: "center", paddingHorizontal: 14, borderRadius: 99, borderWidth: 1 },
  chipText: { fontSize: 15, fontWeight: "600" },
  sheet: { flex: 1 },
  sheetBar: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 12, paddingHorizontal: 18, paddingTop: 10, minHeight: 56 },
  sheetTitle: { flexShrink: 1, fontSize: 17, fontWeight: "600" },
  sheetAction: { minHeight: 44, minWidth: 60, justifyContent: "center" },
  sheetActionText: { fontSize: 17, fontWeight: "600" },
});

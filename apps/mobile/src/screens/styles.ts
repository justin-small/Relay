import { StyleSheet } from "react-native";

export const styles = StyleSheet.create({
  input: { minHeight: 48, borderWidth: 1, borderRadius: 13, paddingHorizontal: 14, fontSize: 16 },
  body: { fontSize: 15, lineHeight: 22 },
  meta: { fontSize: 11, lineHeight: 16 },
  label: { fontSize: 15, fontWeight: "600" },
  row: { minHeight: 52, flexDirection: "row", alignItems: "center", gap: 12, borderBottomWidth: StyleSheet.hairlineWidth, paddingVertical: 8 },
  grow: { flex: 1 },
  time: { width: 76, fontSize: 13, fontWeight: "600" },
  chips: { flexDirection: "row", flexWrap: "wrap", gap: 8, paddingHorizontal: 18, paddingBottom: 10 },
  chip: { paddingVertical: 8, paddingHorizontal: 12, borderRadius: 99, borderWidth: 1 },
  chipText: { fontSize: 13, fontWeight: "600" },
  scrim: { flex: 1, backgroundColor: "#0008" },
  sheet: { borderTopLeftRadius: 22, borderTopRightRadius: 22, paddingHorizontal: 18, paddingTop: 18, paddingBottom: 34, gap: 14 },
});

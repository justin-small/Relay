import { Linking, Pressable, StyleSheet, Text, View } from "react-native";
import { useTheme } from "../theme";
import { styles } from "./styles";

const LINKS = [
  { title: "Privacy policy", url: "https://relaychurchsystems.com/privacy" },
  { title: "Terms", url: "https://relaychurchsystems.com/terms" },
  { title: "Contact us", url: "mailto:hello@relaychurchsystems.com" },
];

/** App Review wants the privacy policy and a way to reach us inside the app, signed in or not. */
export function LegalLinks() {
  const t = useTheme();
  return (
    <View style={local.row}>
      {LINKS.map((link) => (
        <Pressable key={link.url} accessibilityRole="link" onPress={() => void Linking.openURL(link.url).catch(() => undefined)} style={local.link}>
          <Text style={[styles.label, { color: t.success }]}>{link.title}</Text>
        </Pressable>
      ))}
    </View>
  );
}

const local = StyleSheet.create({
  row: { flexDirection: "row", flexWrap: "wrap", justifyContent: "center", columnGap: 20 },
  link: { minHeight: 44, justifyContent: "center" },
});

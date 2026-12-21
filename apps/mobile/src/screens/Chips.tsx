import { Pressable, Text, View } from "react-native";
import { chipStyle } from "../components";
import { useTheme } from "../theme";
import { styles } from "./styles";

export type Chip = { key: string; label: string; on: boolean; dot?: boolean };

/** A wrapping row of choices, or a column of them beside a wide screen's content. */
export function Chips({ chips, onPress, flush, vertical }: { chips: Chip[]; onPress: (key: string) => void; flush?: boolean; vertical?: boolean }) {
  const t = useTheme();
  return (
    // Inside a card or a padded page the row brings no padding of its own.
    <View style={[styles.chips, vertical && { flexDirection: "column", flexWrap: "nowrap", alignItems: "stretch" }, flush && { paddingHorizontal: 0, paddingBottom: 0 }]}>
      {chips.map((c) => (
        <Pressable
          key={c.key}
          accessibilityRole="button"
          accessibilityState={{ selected: c.on }}
          accessibilityLabel={c.dot ? `${c.label}, new messages` : c.label}
          onPress={() => onPress(c.key)}
          style={[styles.chip, chipStyle(t, c.on)]}
        >
          {/* A long name at large text shrinks to its column, never breaks inside a word. */}
          <Text numberOfLines={1} adjustsFontSizeToFit={vertical} style={[styles.chipText, { color: c.on ? t.accentText : t.text }]}>
            {c.dot ? `● ${c.label}` : c.label}
          </Text>
        </Pressable>
      ))}
    </View>
  );
}

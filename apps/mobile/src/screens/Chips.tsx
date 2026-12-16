import { Pressable, Text, View } from "react-native";
import { chipStyle } from "../components";
import { useTheme } from "../theme";
import { styles } from "./styles";

export type Chip = { key: string; label: string; on: boolean; dot?: boolean };

/** A wrapping row of choices. */
export function Chips({ chips, onPress, flush }: { chips: Chip[]; onPress: (key: string) => void; flush?: boolean }) {
  const t = useTheme();
  return (
    // Inside a card or a padded page the row brings no padding of its own.
    <View style={[styles.chips, flush && { paddingHorizontal: 0, paddingBottom: 0 }]}>
      {chips.map((c) => (
        <Pressable
          key={c.key}
          accessibilityRole="button"
          accessibilityState={{ selected: c.on }}
          accessibilityLabel={c.dot ? `${c.label}, new messages` : c.label}
          onPress={() => onPress(c.key)}
          style={[styles.chip, chipStyle(t, c.on)]}
        >
          <Text style={[styles.chipText, { color: c.on ? t.accentText : t.text }]}>
            {c.dot ? `● ${c.label}` : c.label}
          </Text>
        </Pressable>
      ))}
    </View>
  );
}

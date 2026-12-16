import { TextInput, type TextInputProps } from "react-native";
import { useTheme } from "../theme";
import { styles } from "./styles";

export function Field(props: TextInputProps) {
  const t = useTheme();
  return (
    <TextInput
      autoCapitalize="none"
      autoCorrect={false}
      placeholderTextColor={t.muted}
      accessibilityLabel={props.placeholder}
      {...props}
      style={[styles.input, { color: t.text, borderColor: t.border, backgroundColor: t.surface }, props.style]}
    />
  );
}

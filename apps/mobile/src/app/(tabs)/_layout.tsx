import { Tabs } from "expo-router";
import { Text } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useTheme } from "../../theme";

const tabs = [
  { name: "index", title: "Home", symbol: "⌂" },
  { name: "chat", title: "Chat", symbol: "◌" },
  { name: "checklist", title: "Checklist", symbol: "✓" },
  { name: "files", title: "Files", symbol: "▤" },
  { name: "talk", title: "Talk", symbol: "◖" },
];

export default function CrewTabs() {
  const t = useTheme();
  const insets = useSafeAreaInsets();
  const tabBarInset = insets.bottom;
  return (
    <Tabs
      screenOptions={{
        headerShown: false,
        tabBarActiveTintColor: t.success,
        tabBarInactiveTintColor: t.muted,
        tabBarStyle: {
          backgroundColor: t.surface,
          borderTopColor: t.border,
          height: 68 + tabBarInset,
          paddingTop: 5,
          paddingBottom: 6 + tabBarInset,
        },
        tabBarLabelStyle: { fontSize: 10, fontWeight: "600" },
      }}
    >
      {tabs.map(({ name, title, symbol }) => (
        <Tabs.Screen
          key={name}
          name={name}
          options={{
            title,
            tabBarIcon: ({ color }) => (
              <Text style={{ color, fontSize: 21, lineHeight: 25 }}>
                {symbol}
              </Text>
            ),
          }}
        />
      ))}
    </Tabs>
  );
}

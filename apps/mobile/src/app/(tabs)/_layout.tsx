import { Tabs } from "expo-router";
import { Platform } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { Icon, useCanvas } from "../../components";
import { useTheme } from "../../theme";

// A flat, solid tab bar drawn by the app, not the system's Liquid Glass one.
const tabs = [
  { name: "index", title: "Home", icon: { ios: "house.fill", android: "home", web: "home" } },
  { name: "chat", title: "Chat", icon: { ios: "bubble.left.and.bubble.right.fill", android: "chat", web: "chat" } },
  { name: "checklist", title: "Checklist", icon: { ios: "checklist", android: "checklist", web: "checklist" } },
  { name: "files", title: "Files", icon: { ios: "folder.fill", android: "folder", web: "folder" } },
  { name: "talk", title: "Talk", icon: { ios: "mic.fill", android: "mic", web: "mic" } },
] as const;

export default function CrewTabs() {
  const t = useTheme();
  const canvas = useCanvas();
  const insets = useSafeAreaInsets();
  return (
    <Tabs
      screenOptions={{
        headerShown: false,
        // Android keeps the bar after the screen in both layouts. Removing a left rail
        // while rotating the Pixel Fold otherwise detaches the focused chat composer.
        tabBarPosition: canvas === "expanded" ? (Platform.OS === "android" ? "right" : "left") : "bottom",
        tabBarActiveTintColor: t.success,
        tabBarInactiveTintColor: t.muted,
        tabBarStyle: {
          backgroundColor: t.surface,
          borderTopColor: t.border,
          // A slim rail, not half the window, when the tabs run down the side.
          ...(canvas === "expanded"
            ? { width: 200, minWidth: 200 }
            : // The bar pads both sides by the larger inset, which on the Duo's closed screen shifts the tabs
              // away from the status rail on one side. Pad each side by its own inset, so the tabs sit centred
              // over the same area as the page.
              { paddingLeft: insets.left, paddingRight: insets.right }),
        },
        tabBarActiveBackgroundColor: canvas === "expanded" ? t.surfaceRaised : undefined,
        tabBarAllowFontScaling: false,
      }}
    >
      {tabs.map(({ name, title, icon }) => (
        <Tabs.Screen
          key={name}
          name={name}
          options={{ title, tabBarIcon: ({ color }) => <Icon name={icon} color={String(color)} size={24} /> }}
        />
      ))}
    </Tabs>
  );
}

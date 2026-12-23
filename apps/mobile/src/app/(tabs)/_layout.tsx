import { Tabs } from "expo-router";
import { Platform } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { Icon, Rail, useCanvas } from "../../components";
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
  // Android keeps the bar after the screen in both layouts. Removing a left rail
  // while rotating the Pixel Fold otherwise detaches the focused chat composer.
  const rail = canvas !== "expanded" ? null : Platform.OS === "android" ? "right" : "left";
  // The bar pads its own side by the inset, so it has to be that much wider to keep its labels whole.
  // Beside a camera cutout (a phone on its side) the labels get only what they need.
  const inset = rail ? insets[rail] : 0;
  const railWidth = (inset ? 160 : 200) + inset;
  return (
    <Rail.Provider value={rail}>
    <Tabs
      screenOptions={{
        headerShown: false,
        tabBarPosition: rail ?? "bottom",
        tabBarActiveTintColor: t.success,
        tabBarInactiveTintColor: t.muted,
        tabBarStyle: {
          backgroundColor: t.surface,
          borderTopColor: t.border,
          // A slim rail, not half the window, when the tabs run down the side.
          ...(canvas === "expanded"
            ? { width: railWidth, minWidth: railWidth }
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
    </Rail.Provider>
  );
}

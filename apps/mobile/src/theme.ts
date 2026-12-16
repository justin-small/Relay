import { useColorScheme } from "react-native";

const light = {
  background: "#F2F4F1",
  surface: "#FFFFFF",
  surfaceRaised: "#E8ECE7",
  text: "#17231D",
  muted: "#59645C",
  border: "#DDE3DD",
  accent: "#A7D77F",
  accentText: "#17231D",
  hero: "#183B2B",
  heroRaised: "#28523B",
  heroText: "#F4F7F1",
  heroMuted: "#C7D7CA",
  heroAccent: "#B9E28D",
  success: "#287348",
  warning: "#A4481C",
  danger: "#B42318",
  bubbleMine: "#E4F1D8",
};

const dark: typeof light = {
  background: "#101512",
  surface: "#1A211C",
  surfaceRaised: "#252D27",
  text: "#F2F5F0",
  muted: "#A1AEA4",
  border: "#343D36",
  accent: "#A7D77F",
  accentText: "#17231D",
  hero: "#183B2B",
  heroRaised: "#28523B",
  heroText: "#F4F7F1",
  heroMuted: "#C7D7CA",
  heroAccent: "#B9E28D",
  success: "#8DD7A6",
  warning: "#FFB27F",
  danger: "#FF8A80",
  bubbleMine: "#2B402F",
};

export function useTheme() {
  return useColorScheme() === "dark" ? dark : light;
}

export type Theme = ReturnType<typeof useTheme>;

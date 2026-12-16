import { router } from "expo-router";
import { ConnectScreen } from "../screens";
import { useCrewStore } from "../state/crewStore";

export default function ConnectRoute() {
  const openSample = useCrewStore((s) => s.openSampleChurch);
  return (
    <ConnectScreen
      onDemo={async () => {
        if (await openSample()) router.replace("/(tabs)");
      }}
    />
  );
}

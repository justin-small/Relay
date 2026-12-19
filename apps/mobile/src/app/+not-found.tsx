import { Redirect } from "expo-router";
import { useCrewStore } from "../state/crewStore";

/**
 * Where a `relaycrew://pair` link from the phone's own camera lands. A link is not trusted to choose which Relay a
 * password goes to: the invite is scanned from inside the app.
 */
export default function NotFound() {
  // Signed out, "/" is behind the guard and would draw nothing.
  const signedIn = useCrewStore((s) => !!s.session);
  return <Redirect href={signedIn ? "/" : "/connect"} />;
}

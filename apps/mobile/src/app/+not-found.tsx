import { Redirect } from "expo-router";

/**
 * Where a `relaycrew://pair` link from the phone's own camera lands. A link is not trusted to choose which Relay a
 * password goes to: the invite is scanned from inside the app.
 */
export default function NotFound() {
  return <Redirect href="/" />;
}

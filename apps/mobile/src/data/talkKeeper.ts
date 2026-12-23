import { AppRegistry } from "react-native";
import RelayTalk from "../../modules/relay-talk";

// What keeps the intercom going with the screen locked, on Android. The task never ends by itself: while it runs,
// React Native keeps JavaScript's timers going. Stopping the service ends it.

AppRegistry.registerHeadlessTask("RelayTalk", () => () => new Promise<void>(() => {}));

/** A press shorter than this latches, or unlatches; a longer one is hold to talk. */
export const TAP_MS = 350;

let listener: { remove(): void } | null = null;

export async function keepTalking(buttons: boolean, on: (down: boolean) => void): Promise<void> {
  listener?.remove();
  listener = RelayTalk?.addListener("onButton", (event) => on(event.down)) ?? null;
  await RelayTalk?.start(buttons);
}

export async function stopKeeping(): Promise<void> {
  listener?.remove();
  listener = null;
  await RelayTalk?.stop();
}

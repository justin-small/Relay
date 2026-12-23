import { requireOptionalNativeModule } from "expo";

// Android only: keeps the intercom running with the screen locked, and reports headset and push-to-talk buttons.
// iOS does the first with its audio background mode, so there the module is not there.

export type TalkButton = { down: boolean };

export default requireOptionalNativeModule<{
  /** Starts the foreground service. `buttons`: also listen for headset and hardware push-to-talk buttons. */
  start(buttons: boolean): Promise<void>;
  stop(): Promise<void>;
  addListener(name: "onButton", listener: (event: TalkButton) => void): { remove(): void };
}>("RelayTalk");

import { requireOptionalNativeModule } from "expo";

// The link to the watch app: WatchConnectivity on iOS, the Wearable Data Layer on Android.

export default requireOptionalNativeModule<{
  /** Leaves this state for the watch; the last one wins. `urgent`: the camera just went live or stopped. */
  send(json: string, urgent: boolean): Promise<void>;
  addListener(name: "onCommand", listener: (event: { json: string }) => void): { remove(): void };
}>("RelayWatch");

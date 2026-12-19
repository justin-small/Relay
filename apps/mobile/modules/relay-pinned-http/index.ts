import { requireNativeModule } from "expo";

export type PinnedRequest = {
  url: string;
  method?: string;
  headers?: Record<string, string>;
  body?: string;
  /** SHA-256 of Relay's certificate, hex. */
  fingerprint: string;
};

export type PinnedResponse = {
  status: number;
  headers: Record<string, string>;
  body: string;
};

/** What an open connection reports. Binary messages and stream chunks are base64. */
export type LinkEvent = {
  id: number;
  type: "open" | "text" | "binary" | "close";
  data?: string;
  code?: number;
  reason?: string;
};

export default requireNativeModule<{
  /** A WebSocket (`socket`) or an event stream, reporting on `onLink` under `id`. */
  open(id: number, options: PinnedRequest, socket: boolean): Promise<void>;
  send(id: number, text: string): Promise<void>;
  sendBinary(id: number, base64: string): Promise<void>;
  close(id: number, code: number, reason: string): Promise<void>;
  addListener(name: "onLink", listener: (event: LinkEvent) => void): { remove(): void };
  request(options: PinnedRequest): Promise<PinnedResponse>;
  download(options: PinnedRequest, fileName: string): Promise<string>;
  fingerprint(url: string): Promise<string>;
  /** Sends a file on this phone as the request body. */
  upload(options: PinnedRequest, fileUri: string): Promise<PinnedResponse>;
}>("RelayPinnedHttp");

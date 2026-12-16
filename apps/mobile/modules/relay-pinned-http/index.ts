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

export default requireNativeModule<{
  request(options: PinnedRequest): Promise<PinnedResponse>;
  download(options: PinnedRequest, fileName: string): Promise<string>;
  fingerprint(url: string): Promise<string>;
  /** Sends a file on this phone as the request body. */
  upload(options: PinnedRequest, fileUri: string): Promise<PinnedResponse>;
}>("RelayPinnedHttp");

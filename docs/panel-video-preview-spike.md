# Spike: a live picture preview on the 10.1" panel (issue 828)

**Go, for a small confidence picture:** 640 x 368 at about 10 fps. Not for anything that must be in step with the room.

## Measured (2026-12-19)

One JC8012P4A1C (rotation 0) on Wi-Fi, a bench MJPEG server on a Mac on the same network offering 30 fps of ffmpeg's
`testsrc2` pattern, 25 s per size. Frames were decoded by the P4's hardware JPEG decoder and drawn through LVGL over the
running captions. Latency is from the server's send to a UDP acknowledgement sent once the frame was drawn.

| Size | fps | kB/frame | Mbit/s | decode | draw | latency median / p95 | idle core 0 / 1 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| no video | | | | | | | 51% / 98% |
| 320 x 176 | 21.0 | 6.6 | 1.1 | 1.6 ms | 27 ms | 199 / 277 ms | 23% / 88% |
| 640 x 368 | 10.9 | 14.7 | 1.3 | 3.0 ms | 57 ms | 234 / 316 ms | 11% / 91% |
| 960 x 544 | 6.6 | 22.1 | 1.2 | 6.6 ms | 81 ms | 277 / 366 ms | 18% / 82% |
| 1280 x 720 | 4.5 | 38.2 | 1.4 | 9.5 ms | 92 ms | 366 / 488 ms | 19% / 80% |

The 960 and 1280 pictures are wider than the upright screen used (800 across), so they were clipped and their draw
times flatter them. Free memory stayed above 44 KB internal and 24 MB PSRAM.

## What it says

* **Drawing is the limit**, not the network or the decoder. LVGL composes and turns the picture in software.
* **Latency includes queued frames**: the server offered more than the panel could draw. Sending at the panel's rate
  should lower it; not measured.
* **Several panels**: not measured (one board). At the rates above each takes 1 to 1.5 Mbit/s.
* **Not measured**: a real camera or slide picture (they compress differently), alerts while streaming, other
  rotations, and the P4's pixel accelerator for turning and scaling, which is what to try before going bigger.

## Reaching 30 fps from a 1080p source (second run, 2026-12-19)

**About 29 fps, 60 ms median latency (109 ms p95)**, when the sender scales and turns the picture to the panel's own
800 x 1280 (the video shows 1280 x 720; the glass has no more). 37 kB a frame, 8.9 Mbit/s, one pane (a clock) behind.

* **Panel path:** JPEG hardware decode (9 ms) straight into the back frame buffer, then flip. No LVGL, no copy.
  About 44 fps with no network.
* **Scaling on the panel is too slow for 1080p:** decode plus the pixel accelerator's scale-and-turn gave 16 fps at
  best with no network (10 fps streamed). A 1280 x 720 source reached 28 fps streamed.
* **Wi-Fi is the next limit, about 9 Mbit/s** (2.4 GHz). Busier pictures must be compressed harder: at 394 kB a frame
  the panel got 2.6 fps.
* **Settings it needed:** Wi-Fi power save off (latency and rate), `LWIP_TCP_WND_DEFAULT` 65534 (was 5760), receive
  mailboxes 64, Wi-Fi remote RX block-ack window 32, RX buffers 16 static / 64 dynamic, hosted SDIO RX queue 40,
  `SPIRAM_TRY_ALLOCATE_WIFI_LWIP`, 128 kB reserved for DMA, dev diagnostics off.
* **Stability:** without the memory settings the radio driver ran out of DMA memory and the panel restarted
  (`transport_drv_sta_tx` assert) with four caption panes running. Four panes with video was not re-tried.

## Sources Relay already has

* NDI viewer and multiview: MJPEG with size, quality and frame-rate settings (`native/modules/ndi/src/viewer.rs`).
* ProPresenter: JPEG slide thumbnails, fetched and cached (`native/modules/propresenter/src/control.rs`). A current
  slide preview needs one picture per change, not a stream.

## If built

Start with the current slide (still pictures, no stream), then NDI at 640 x 368 and 10 fps, sent no faster than the
panel draws.

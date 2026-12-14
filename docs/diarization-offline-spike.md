# Offline speaker labels: what was tested

Which model says who spoke when Talkback transcribes offline. Measured on a Windows PC limited to 4 CPU cores and no
GPU, with scripts in `tools/diar_bench/`.

## Result

NVIDIA Nemotron 3 Diarization, 8-bit, through `parakeet.cpp` 0.6.1, at its default streaming settings.

Error is the diarization error rate (lower is better) on four sets: broadcast, real meetings, synthetic party talk and
noisy comms.

| Model | Broadcast | Meetings | Party | Comms | Times real time | Memory |
|---|---|---|---|---|---|---|
| Nemotron 3, 8-bit | 6.0 | 15.3 | 13.1 | 21.8 | 27 | 277 MB |
| Nemotron 3, 16-bit | 6.3 | 15.5 | 13.1 | 22.1 | 39 | 585 MB |
| Nemotron 3, 8-bit, 10 s chunks | 6.3 | 16.2 | 13.1 | 24.9 | 16 | 280 MB |
| sherpa-onnx (pyannote 3.0 and CAM++) | 16.2 | 30.9 | 24.4 | 35.9 | 10 | 425 MB |
| Sortformer, 8 speakers | 18.4 | 23.0 | 11.9 | 50.1 | 16 | 1.9 GB |

- LS-EEND variants scored 33 to 92.
- A phone-audio retrain of Nemotron scored better (6.8, 12.0, 9.5, 14.9) but its licence forbids commercial use.
- Changing the onset threshold did not beat the default. Filling short pauses made meeting word errors worse.
- Not finished: most of the sherpa-onnx combinations, and Nemotron's low-latency setting.

## How Relay runs it

- `parakeet-server` has no speaker labels, so Relay starts itself again as a small helper (`relay-diar`) that loads
  `libparakeet`. One helper runs for each labelled lane.
- The model works in chunks of about 21 s. At a pause the helper adds silence until the chunk is full, so labels arrive
  then, and takes that silence back out of the times. In continuous talk a label can be about 21 s late; Talkback
  renames the line already shown.
- On one 6-minute, 5-speaker clip the helper scored 11.1 to 11.5 with all 5 speakers found, including with quiet audio
  held back as the capture does, on macOS and on Linux.

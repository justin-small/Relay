# Spike: offline speech-to-text on low-powered computers

2026-12-14. 23 models and builds, 500 English clips each, CPU only.

## Answer

- **Most accurate:** Cohere Transcribe 2 Nano (7.2% word error rate, WER) and Moondream's Parakeet Ultra (7.2%) are
  tied. Cohere is faster (11.9x live against 8.6x) and needs a runtime built from source; Ultra uses less RAM
  (1.2 GB against 1.6 GB).
- **Best trade for a mid-size computer:** Parakeet Redux, 8.4% WER, 14.0x, 661 MB. It is tied with the full-size v3
  on the same runtime.
- **Small hardware (under 500 MB of RAM):** Parakeet TDT-CTC 110M, 10.0% WER, 29.0x, 359 MB. English only.
- **Live captions:** Nemotron Speech Streaming EN 0.6B, 10.3% WER, 3.4x, 1.0 GB. Parakeet Realtime EOU 120M is the
  lightest choice at 11.9%, 4.8x, 238 MB.
- **Smallest:** Cactus Whistle (15.9%, 121 MB).
- **Don't use:** the 2023 streaming Zipformer (40 to 45% WER on conversation), or the two community int8 builds of
  Parakeet v3 listed under "Not tested".

## Results

WER is the mean of the five test sets, lower is better, with a 95% bootstrap interval. RTFx is seconds of audio per
second of compute, higher is better. RAM is the process's peak. Size is the model files used.

| Model | Released | WER % | 95% interval | RTFx | RAM MB | Size MB | Streams | Licence |
|---|---|---|---|---|---|---|---|---|
| Cohere Transcribe 2 Nano (int8) | 2026-12 | 7.2 | 6.1 to 8.3 | 11.9 | 1631 | 954 | no | Apache 2.0 |
| Parakeet Ultra (q8) | 2026-09 | 7.2 | 6.2 to 8.3 | 8.6 | 1189 | 898 | no | CC BY 4.0 |
| Phonon 2.5 (packed) | 2026 | 7.9 | 6.7 to 9.1 | 9.3 | 852 | 231 | no | CC BY 4.0 |
| Parakeet TDT 0.6B v3 (q8, parakeet.cpp) | 2025-08 | 8.2 | 6.9 to 9.5 | 8.7 | 1189 | 898 | no | CC BY 4.0 |
| Phonon 2.5 English (packed) | 2026 | 8.2 | 7.0 to 9.4 | 9.3 | 851 | 231 | no | CC BY 4.0 |
| Parakeet Redux (packed) | 2026-09 | 8.4 | 7.3 to 9.6 | 14.0 | 661 | 204 | no | CC BY 4.0 |
| Parakeet TDT 0.6B v2 (int8) | 2025-04 | 8.4 | 7.3 to 9.7 | 13.8 | 1567 | 661 | no | CC BY 4.0 |
| Parakeet Unified EN 0.6B (int8) | 2026-04 | 8.4 | 7.2 to 9.7 | 13.0 | 1572 | 633 | not tested | NVIDIA Open Model |
| Qwen3-ASR 0.6B (int8) | 2026-01 | 9.8 | 8.6 to 11.0 | 3.6 | 3251 | 983 | no | Apache 2.0 |
| Parakeet TDT-CTC 110M (q8) | n/a | 10.0 | 8.8 to 11.3 | 29.0 | 359 | 170 | no | CC BY 4.0 |
| Nemotron Speech Streaming EN 0.6B (int8) | 2025-12 | 10.3 | 9.2 to 11.4 | 3.4 | 969 | 662 | yes | NVIDIA Open Model |
| Parakeet TDT 0.6B v3 (int8, sherpa-onnx) | 2025-08 | 10.7 | 9.0 to 12.5 | 13.0 | 1579 | 670 | no | CC BY 4.0 |
| SenseVoice Small (int8) | 2024-07 | 10.8 | 9.7 to 12.0 | 32.8 | 433 | 239 | no | FunASR model licence |
| FUTO asr4all large | 2026-08 | 11.1 | 9.8 to 12.6 | 5.9 | 607 | 378 | yes | FUTO, ethical-use limits |
| Parakeet Realtime EOU 120M (q8) | 2025-10 | 11.9 | 10.5 to 13.3 | 4.8 | 238 | 168 | yes | NVIDIA Open Model |
| Whisper base.en (int8) | 2022 | 13.3 | 11.9 to 14.8 | 8.2 | 776 | 160 | no | Apache 2.0 |
| Moonshine base v2 | 2026-02 | 14.0 | 12.0 to 16.5 | 24.0 | 563 | 250 | no | MIT (English) |
| FUTO asr4all small | 2026-08 | 14.3 | 12.8 to 15.7 | 15.8 | 288 | 111 | yes | FUTO, ethical-use limits |
| Nemotron 3.5 ASR Streaming 0.6B (int8) | 2026-05 | 15.5 | 13.8 to 17.4 | 3.2 | 983 | 682 | yes | OpenMDW 1.1 |
| Cactus Whistle | 2026-09 | 15.9 | 14.2 to 17.5 | 7.1 | 121 | 17 | not tested | Apache 2.0 |
| Whisper tiny.en (int8) | 2022 | 16.9 | 15.1 to 18.7 | 15.3 | 504 | 103 | no | Apache 2.0 |
| Moonshine tiny v2 | 2026-02 | 18.5 | 15.8 to 22.0 | 38.3 | 412 | 74 | no | MIT (English) |
| Streaming Zipformer EN (int8) | 2023-06 | 29.4 | 27.6 to 31.3 | 6.3 | 172 | 71 | yes | Apache 2.0 |

Whistle's size is the publisher's figure.

### WER % by test set

| Model | LibriSpeech (read books) | AMI (meetings) | Earnings22 (calls) | VoxPopuli (parliament) | Urgent2024 (noisy, degraded) |
|---|---|---|---|---|---|
| Cohere 2 Nano | 2.2 | 5.5 | 8.4 | 6.5 | 13.2 |
| Parakeet Ultra | 2.1 | 6.4 | 9.3 | 5.5 | 12.9 |
| Phonon 2.5 | 2.4 | 5.7 | 9.5 | 6.0 | 15.6 |
| Parakeet v3 (parakeet.cpp) | 2.0 | 6.5 | 9.3 | 6.0 | 16.9 |
| Phonon 2.5 English | 2.2 | 6.5 | 9.3 | 6.8 | 16.0 |
| Parakeet Redux | 2.6 | 6.1 | 9.3 | 6.1 | 17.6 |
| Parakeet v2 | 2.0 | 6.8 | 11.5 | 5.5 | 16.2 |
| Parakeet Unified EN | 2.0 | 6.1 | 11.7 | 5.8 | 16.6 |
| Qwen3-ASR 0.6B | 3.1 | 8.3 | 12.0 | 7.4 | 18.2 |
| Parakeet TDT-CTC 110M | 2.2 | 10.8 | 11.6 | 6.8 | 18.8 |
| Nemotron Speech Streaming EN | 2.6 | 10.1 | 12.0 | 7.8 | 19.0 |
| Parakeet v3 (sherpa-onnx) | 2.3 | 7.3 | 13.8 | 6.4 | 23.8 |
| SenseVoice Small | 3.2 | 7.6 | 13.5 | 9.3 | 20.5 |
| asr4all large | 3.2 | 8.4 | 11.9 | 8.1 | 24.2 |
| Parakeet Realtime EOU 120M | 3.5 | 8.6 | 13.5 | 9.0 | 24.8 |
| Whisper base.en | 3.8 | 14.1 | 14.4 | 9.3 | 24.9 |
| Moonshine base | 3.5 | 9.7 | 18.9 | 9.6 | 28.3 |
| asr4all small | 4.1 | 10.9 | 14.7 | 10.8 | 30.8 |
| Nemotron 3.5 | 3.4 | 21.5 | 16.6 | 8.8 | 27.4 |
| Whistle | 4.5 | 16.4 | 17.4 | 9.5 | 31.5 |
| Whisper tiny.en | 5.7 | 14.9 | 19.4 | 11.9 | 32.4 |
| Moonshine tiny | 4.8 | 13.5 | 19.8 | 12.7 | 41.7 |
| Streaming Zipformer | 2.9 | 40.0 | 44.8 | 20.4 | 39.0 |

LibriSpeech alone ranks Zipformer above Cactus Whistle and Whisper base.en. Choose on the other four sets.

## How it was tested

- **Data and scoring:** test sets from the [Open ASR Leaderboard](https://huggingface.co/datasets/hf-audio/open-asr-leaderboard)
  and its English text normaliser ([repo](https://github.com/huggingface/open_asr_leaderboard)). 100 clips of 30 s or
  less from the first shard of each set, drawn with seed 0: 91 minutes in all. These are subsets, so the numbers are
  not comparable with leaderboard figures.
- **Machine:** the Windows computer (Xeon W-2135, WSL Ubuntu 24.04), each model alone in a cgroup with 4 physical
  cores, 4 GB, no swap, no GPU and no network.
- **Runtime:** `sherpa-onnx` 2.0.4. Exceptions: Cohere (source build at `6e9c7559`), asr4all (publisher's ONNX
  script, default latency tier), Whistle (publisher's engine 4.3.1), and Ultra, Redux, Phonon, TDT-CTC 110M, Realtime
  EOU and the second v3 row (`parakeet.cpp` at `01abde80`, 4 threads).
- **Streaming:** the `sherpa-onnx` streaming models and Realtime EOU were fed 100 ms at a time, as fast as they would
  take it.
- **Harness:** `tools/stt_bench/`.

## What this does not tell us

- **Raspberry Pi speed.** The limits cap cores and memory, not the speed of a core. The Xeon keeps AVX-512 and its
  large cache, so expect lower RTFx on a Pi or an N100. Nemotron streaming (3.4x) and Qwen3 (3.6x) have the least room.
- **Caption delay.** RTFx shows whether a model keeps up, not how long a word takes to appear or how often partial
  text changes.
- **Church audio.** None of the sets is a sermon or a worship service.
- **Other languages.** Only English was tested. This matters most for Nemotron 3.5, Parakeet v3, Ultra, Redux, Cohere
  and Qwen3.
- **Close ranks.** Overlapping intervals often mean a tie. Paired differences, clip by clip (95%):

| Comparison | WER difference, points | Verdict |
|---|---|---|
| Ultra minus Cohere | 0.05 (-0.36 to 0.46) | tie |
| Ultra minus v3 (parakeet.cpp) | -0.93 (-1.61 to -0.32) | Ultra is better |
| Phonon 2.5 minus v3 (parakeet.cpp) | -0.29 (-0.86 to 0.23) | tie |
| Redux minus v3 (parakeet.cpp) | 0.19 (-0.44 to 0.78) | tie |
| v3 parakeet.cpp minus v3 sherpa-onnx int8 | -2.56 (-3.90 to -1.35) | the build matters more than most model choices |
| TDT-CTC 110M minus SenseVoice | -0.79 (-1.39 to -0.19) | 110M is better |

## Not tested

| Model | Why |
|---|---|
| [v3 static int8](https://huggingface.co/gvij/parakeet-tdt-0.6b-v3-onnx-static-qdq-pc) | Gibberish (96% WER on 25 clips), then a decoder crash, also on the author's pinned versions. The standard export works with the same loader |
| [v3 selective int8](https://huggingface.co/lwittich/parakeet-tdt-0.6b-v3-onnx-int8-cpu) | Gibberish (90% WER on 152 clips; stopped), also on older library versions |
| Phonon-Nano (2026-12) | Its package refused to run on Linux: "Apple silicon Macs in this release" |
| VoxNexus ASR EN 24M (2026-11), Paxa PoopeyASR 50M (2026-11) | Download needs a signed-in account that accepts terms |
| TranscribePsy2 250M (2026-12) | NeMo format only |
| Ribbon 1 (2026-12) | Parakeet v3 fine-tune under AGPL 3.0 |
| Moonshine streaming | Not included in this round |
| Whisper small.en | Dropped to save time |

## Next steps for Relay

Relay's captions use cloud transcription today (`native/relay-captions/src/transcribe.rs`). Before adding an offline
backend:

1. Run Nemotron streaming, Realtime EOU, Ultra and Cohere (the last two cut into phrases by voice detection) on
   recorded service audio.
2. Measure word delay and partial-text stability for the streaming two.
3. Repeat the speed test on the actual target computer.
4. Test the source language or languages churches use besides English.

---
title: "Choosing an offline caption model: LibriSpeech alone misleads, and the released sherpa-onnx returns empty text for Cohere 2 Nano"
author: Justin
date: 2026-12-14
branch: stt-offline-spike
cost: { minutes: 111, tokens: 343567 }
id: l-3a2de8a9
scope: repo
status: active
src: agent
touches:
  - tools/stt_bench/bench.py
  - tools/stt_bench/run.sh
  - tools/stt_bench/setup.sh
  - tools/stt_bench/README.md
  - docs/stt-offline-models-spike.md
  - tools/stt_bench/prep.py
  - tools/stt_bench/score.py
---

## Decided
Spike of 2026-12-13, results in docs/stt-offline-models-spike.md. Compare speech models on the meeting, earnings-call, parliament and noisy sets, not LibriSpeech alone.

In the code: tools/stt_bench/bench.py and tools/stt_bench/score.py.
Compare Parakeet variants on one runtime. The same v3 weights scored about 2.6 WER points better as q8 on parakeet.cpp than as int8 on sherpa-onnx, mostly on noisy audio, which is more than the gap between most variants. Ultra tied Cohere Transcribe for most accurate; TDT-CTC 110M was the best under 500 MB.

## Tried and ruled out
- 2023 streaming Zipformer: 2.9% WER on LibriSpeech but 40-45% on AMI and Earnings22 with the same harness.
- Cohere Transcribe 2 Nano on sherpa-onnx 2.0.4: every clip came back as empty text while the process exited 0; only the log shows a decoder cache dimension error. It needed a source build (commit 6e9c7559).
- Phonon-Nano: the package refused to run on Linux.
The community "static QDQ" and "selective int8" ONNX packs of v3 produced gibberish (about 90% WER), also on older onnx-asr and onnxruntime, while the standard export worked through the same loader.

## Watch out
An empty-output run looks very fast and scores 100% WER, so check the transcripts before trusting a speed figure.
In the code: tools/stt_bench/bench.py calls parakeet.cpp's mangled set_num_threads because the C API cannot set threads for streams and the default is 8, which oversubscribes a 4-core limit. A detached (nohup) run on the Windows computer's WSL is stopped when the last terminal closes; keep the ssh session open.

---
title: Issue 96 voice matching will run a small speaker model in pure Rust; CAM++ from 3D-Speaker tested best on low-spec CPU
author: Justin
date: 2026-12-07
branch: main
cost: { minutes: 1, tokens: 1694 }
id: l-e1856118
scope: repo
status: active
src: agent
touches:
  - native/modules/talkback/src/speakers.rs
  - native/relay-core/src/caps.rs
  - native/relay-server/src/modcaps.rs
---

## Decided
Justin chose full scope for #96: add an audio tap to core's session request and run a local speaker-embedding ONNX model. Runtime is `tract-onnx` (pure Rust, no native libs; `ort` would download onnxruntime). The model file is not committed; the operator installs it in the module data folder. Leading candidate: 3D-Speaker CAM++ en VoxCeleb (29 MB, ~20 ms/clip on one thread).

## Tried and ruled out
Measured on 10 synthetic macOS voices (enroll 3 clips, test 3, clean and 15 dB noise), via sherpa-onnx in Python:
- 3D-Speaker CAM++, 3D-Speaker ERes2Net, NeMo TitaNet-small: EER 1.9%, same under noise.
- NeMo SpeakerNet (23 MB, 6 ms): EER 4.6%.
- WeSpeaker CAM++ and ResNet34-LM: collapsed on noisy clips (EER 35-47%), probably feature normalisation in the wrapper, not a verdict on the models.
A hand-rolled MFCC embedder was rejected as too weak.

## Watch out
Synthetic voices rank models but say nothing about the false-match rate between two real people, which the issue requires; measure with real recordings. NeMo models are CC-BY-4.0; check each licence. `Session` gives modules no audio: the tap goes in the server's transcription capability via a second `add_consumer()` on the lane's 24 kHz feed.

In the code: native/modules/talkback/src/speakers.rs, native/relay-core/src/caps.rs (SessionRequest), native/relay-server/src/modcaps.rs.

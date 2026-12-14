# Offline speech-to-text benchmark

Backs `docs/stt-offline-models-spike.md`. Linux with systemd (run on WSL Ubuntu 24.04), as root, about 10 GB of disk.

1. Copy `setup.sh`, `prep.py`, `bench.py`, `score.py` and `run.sh` to `/root/stt-spike/`.
2. `bash setup.sh` downloads the models and test sets, builds the runtimes and draws the 500 clips. It needs the network.
3. `bash run.sh <kind>:<model> ...` runs each model alone on 4 cores and 4 GB with no GPU and no network.
4. `venv/bin/python score.py` prints the table (tab separated).

The models in the report:

```bash
bash run.sh moonshine:moonshine-tiny-en-quantized-2026-02-27 moonshine:moonshine-base-en-quantized-2026-02-27 \
  whisper:whisper-tiny.en whisper:whisper-base.en cactus:whistle asr4all:asr4all-s asr4all:asr4all-l \
  stream:streaming-zipformer-en-2023-06-26 sensevoice:sense-voice-zh-en-ja-ko-yue-int8-2024-07-17 \
  nemo:nemo-parakeet-tdt-0.6b-v2-int8 nemo:nemo-parakeet-tdt-0.6b-v3-int8 \
  stream:nemotron-speech-streaming-en-0.6b-560ms-int8-2026-04-25 \
  stream:nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11 \
  cohere:cohere-transcribe-2.0-nano-int8 qwen3:qwen3-asr-0.6B-int8-2026-03-25
```

`asr4all:*` runs the model publisher's own `onnx/asr4all_onnx.py`, and `cactus:*` runs the publisher's binary engine.
`run.sh` skips a model that already has a result in `results/`.

The Parakeet variants:

```bash
bash run.sh pcpp:tdt-0.6b-v3-q8_0 pcpp:ultra-q8_0 pcpp:redux-packed pcpp:phonon-2.5-packed \
  pcpp:phonon-2.5-english-packed pcpp:tdt_ctc-110m-q8_0 pcppstream:realtime_eou_120m-v1-q8_0 \
  nemo:nemo-parakeet-unified-en-0.6b-int8 onnxasr:v3-static@int8 onnxasr:v3-selective
```

The two `onnxasr:*` community packs produce gibberish here. Keep the machine's WSL session open for the whole run:
WSL shuts down, and stops a detached run, once no terminal is attached.

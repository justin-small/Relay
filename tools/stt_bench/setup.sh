#!/bin/bash
set -e
mkdir -p /root/stt-spike/{models,data} && cd /root/stt-spike
[ -d venv ] || python3 -m venv venv
./venv/bin/pip -q install sherpa-onnx==2.0.4 numpy soundfile scipy pyarrow jiwer regex onnxruntime tokenizers huggingface_hub 2>&1 | tail -3
[ -d open_asr_leaderboard ] || git clone -q --depth 1 https://github.com/huggingface/open_asr_leaderboard
cd data
for f in librispeech/test.clean-00000-of-00001 ami/test-00000-of-00015 earnings22/test-00000-of-00005 voxpopuli/test-00000-of-00004 urgent2024/test-00000-of-00001; do
  n=${f%%/*}; [ -s $n.parquet ] || curl -sfL https://huggingface.co/datasets/hf-audio/open-asr-leaderboard/resolve/main/$f.parquet -o $n.parquet; done
cd ../models; for t in *.tar.bz2; do [ -e "$t" ] && rm -rf "$t" "sherpa-onnx-${t%.tar.bz2}"; done
B=https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models
for m in whisper-tiny.en whisper-base.en whisper-small.en moonshine-tiny-en-quantized-2026-02-27 moonshine-base-en-quantized-2026-02-27 streaming-zipformer-en-2023-06-26 nemo-parakeet-tdt-0.6b-v2-int8 nemo-parakeet-tdt-0.6b-v3-int8 nemotron-speech-streaming-en-0.6b-560ms-int8-2026-04-25 nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11 sense-voice-zh-en-ja-ko-yue-int8-2024-07-17 cohere-transcribe-2.0-nano-int8 qwen3-asr-0.6B-int8-2026-03-25; do
  [ -d sherpa-onnx-$m ] || { curl -sfL $B/sherpa-onnx-$m.tar.bz2 -o $m.tar.bz2 && tar xjf $m.tar.bz2 && rm $m.tar.bz2; } || echo FAIL $m; done
cd ..
./venv/bin/python - <<'P'
from huggingface_hub import snapshot_download
for r in ["futo-org/asr4all-s","futo-org/asr4all-l"]:
    snapshot_download(r, local_dir="models/"+r.split("/")[1], allow_patterns=["onnx/*","*.json","merges.txt","vocab*","*.md","LICENSE"])
P

# Cactus Whistle: its own venv; one transcription with the network on fetches engine and weights.
[ -d venv-vendor ] || python3 -m venv venv-vendor
./venv-vendor/bin/pip -q install cactus-compute==4.3.1 numpy soundfile
CACTUS_TELEMETRY=0 ./venv-vendor/bin/python -c 'import numpy, cactus
cactus.Whistle().transcribe(numpy.zeros(16000, dtype=numpy.float32))'

# Cohere Transcribe 2 Nano needs sherpa-onnx newer than 2.0.4, so build it from source.
apt-get -qq update && apt-get -qq install -y cmake g++ python3-dev libasound2-dev >/dev/null
[ -d sherpa-src ] || git clone -q https://github.com/k2-fsa/sherpa-onnx sherpa-src
git -C sherpa-src checkout -q 6e9c75597a1719092acef96c9fe39bca98bf9cdc
[ -d venv-master ] || python3 -m venv venv-master
./venv-master/bin/pip -q install numpy soundfile
MAKEFLAGS=-j8 ./venv-master/bin/pip -q install ./sherpa-src
./venv/bin/python prep.py

# Parakeet variants: parakeet.cpp for the GGUF builds, onnx-asr for the two community int8 packs.
./venv/bin/python - <<'P'
from huggingface_hub import hf_hub_download, snapshot_download
for f in ["tdt-0.6b-v3-q8_0", "ultra-q8_0", "redux-packed", "phonon-2.5-packed", "phonon-2.5-english-packed",
          "tdt_ctc-110m-q8_0", "realtime_eou_120m-v1-q8_0"]:
    hf_hub_download("mudler/parakeet-cpp-gguf", f + ".gguf", revision="07a08a3a405d20c5434b9a1442f6e6cf571f57ad",
                    local_dir="models/gguf")
for repo, name, rev in [
    ("gvij/parakeet-tdt-0.6b-v3-onnx-static-qdq-pc", "v3-static", "ae0426eef8a8376b10cda1f6ca989cb778799ad8"),
    ("lwittich/parakeet-tdt-0.6b-v3-onnx-int8-cpu", "v3-selective", "005a8bf89ec98b1822ea8a5ca3b1d901715816d3"),
    ("csukuangfj2/sherpa-onnx-nemo-parakeet-unified-en-0.6b-int8-non-streaming",
     "sherpa-onnx-nemo-parakeet-unified-en-0.6b-int8", "8c3a10fb13408c7a7054f6898958bf1c64a8d6c7")]:
    snapshot_download(repo, local_dir="models/" + name, revision=rev)
P
[ -d pcpp ] || git clone -q --recursive https://github.com/mudler/parakeet.cpp pcpp
git -C pcpp checkout -q 01abde80dd018570f7590bf59fcb46a495e8c0c2
git -C pcpp submodule -q update --init --recursive
cmake -S pcpp -B pcpp/build -DCMAKE_BUILD_TYPE=Release -DPARAKEET_SHARED=ON >cmake.log
cmake --build pcpp/build -j8 >>cmake.log
[ -d venv-onnx ] || python3 -m venv venv-onnx
./venv-onnx/bin/pip -q install 'onnx-asr[cpu]==0.13.0' onnxruntime==1.32.0 numpy soundfile

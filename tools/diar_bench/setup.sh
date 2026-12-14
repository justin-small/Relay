#!/bin/bash
# Fetches the models and test audio and builds the runtimes, in /root/diar-spike. Needs the network.
set -e
R=/root/diar-spike
mkdir -p $R/{models,data,raw,results} && cd $R
export PIP_DISABLE_PIP_VERSION_CHECK=1
command -v uv >/dev/null || { python3 -m venv .uv && .uv/bin/pip -q install uv && ln -sf $R/.uv/bin/uv /usr/local/bin/uv; }
apt-get -qq install -y ffmpeg cmake g++ pkg-config libssl-dev >/dev/null

venv() { [ -d $1 ] || uv venv -q -p $2 $1; }
venv venv 3.12
uv pip -q install -p venv numpy soundfile scipy pyarrow huggingface_hub pyannote.metrics==4.0.0 meeteval==0.4.3 sherpa-onnx==2.0.4 onnxruntime librosa
venv venv-pyannote 3.12
uv pip -q install -p venv-pyannote --index https://download.pytorch.org/whl/cpu --index-strategy unsafe-best-match pyannote.audio==4.0.1 torch torchaudio soundfile

echo "== parakeet.cpp"
[ -d pcpp ] || git clone -q --recursive https://github.com/mudler/parakeet.cpp pcpp
cmake -S pcpp -B pcpp/build -DCMAKE_BUILD_TYPE=Release -DPARAKEET_SHARED=ON >cmake.log
cmake --build pcpp/build -j8 >>cmake.log

echo "== sherpa models"
S=https://github.com/k2-fsa/sherpa-onnx/releases/download
mkdir -p models/emb models/seg
for f in 3dspeaker_speech_campplus_sv_en_voxceleb_16k 3dspeaker_speech_eres2net_sv_en_voxceleb_16k 3dspeaker_speech_eres2netv2_sv_zh-cn_16k-common nemo_en_titanet_small nemo_en_titanet_large nemo_en_speakerverification_speakernet 'wespeaker_en_voxceleb_CAM++' 'wespeaker_en_voxceleb_CAM++_LM' wespeaker_en_voxceleb_resnet34_LM wespeaker_en_voxceleb_resnet152_LM; do
  [ -s "models/emb/$f.onnx" ] || curl -sfL "$S/speaker-recongition-models/$f.onnx" -o "models/emb/$f.onnx" || echo "FAIL $f"; done
for f in pyannote-segmentation-3-0 reverb-diarization-v1 reverb-diarization-v2; do
  [ -d models/seg/sherpa-onnx-$f ] || curl -sfL $S/speaker-segmentation-models/sherpa-onnx-$f.tar.bz2 | tar xj -C models/seg || echo "FAIL $f"; done

echo "== hugging face models"
venv/bin/python - <<'P'
from huggingface_hub import hf_hub_download, snapshot_download
def get(repo, **kw):
    try:
        return snapshot_download(repo, **kw)
    except Exception as e:
        print("FAIL", repo, type(e).__name__)
for f in ["nemotron-3-diarization-f16.gguf", "nemotron-3-diarization-q8_0.gguf"]:
    hf_hub_download("mudler/Nemotron-3-Diarization-GGUF", f, local_dir="models/gguf")
for f in ["ultra-q8_0", "redux-packed", "tdt_ctc-110m-q8_0"]:
    hf_hub_download("mudler/parakeet-cpp-gguf", f + ".gguf", revision="07a08a3a405d20c5434b9a1442f6e6cf571f57ad", local_dir="models/gguf")
get("pyannote-community/speaker-diarization-community-1", local_dir="models/community-1")
get("GradientDescent2718/LS-EEND-ONNX", local_dir="models/ls-eend", ignore_patterns=["*.pyc", "*.DS_Store"])
for repo, name in [("nvidia/diar_streaming_sortformer_4spk-v2.1", "sf4"), ("mago-ai/ultra_diar_streaming_sortformer_8spk_v1", "sf8-mago")]:
    get(repo, local_dir="models/nemo/" + name, allow_patterns=["*.nemo", "README.md"])
P

echo "== test audio"
[ -f /root/stt-spike/data/librispeech.parquet ] && ln -sf /root/stt-spike/data/librispeech.parquet raw/librispeech.parquet
venv/bin/python - <<'P'
from huggingface_hub import snapshot_download, HfApi, hf_hub_download
import json
snapshot_download("diarizers-community/voxconverse", repo_type="dataset", local_dir="raw/voxconverse", allow_patterns=["data/test-*"])
# NOTSOFAR eval meetings with 5 or more people: one single-channel device each.
repo, base = "microsoft/NOTSOFAR", "benchmark-datasets/eval_set/240825.1_eval_full_with_GT/MTG"
api, taken = HfApi(), 0
for m in api.list_repo_tree(repo, base, repo_type="dataset"):
    meta = hf_hub_download(repo, m.path + "/gt_meeting_metadata.json", repo_type="dataset", local_dir="raw/notsofar")
    if json.load(open(meta))["NumParticipants"] < 5:
        continue
    sc = sorted(x.path for x in api.list_repo_tree(repo, m.path, repo_type="dataset") if "/sc_" in x.path)
    hf_hub_download(repo, sc[0] + "/ch0.wav", repo_type="dataset", local_dir="raw/notsofar")
    hf_hub_download(repo, m.path + "/gt_transcription.json", repo_type="dataset", local_dir="raw/notsofar")
    taken += 1
    if taken == 12:
        break
print("notsofar meetings", taken)
P
echo SETUP DONE

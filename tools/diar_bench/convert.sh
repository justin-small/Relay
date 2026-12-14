#!/bin/bash
# The NeMo Sortformer checkpoints as GGUF for parakeet.cpp. `convert.sh <name under models/nemo> ...`
set -e
cd /root/diar-spike
export PIP_DISABLE_PIP_VERSION_CHECK=1
[ -d venv-nemo ] || uv venv -q -p 3.12 venv-nemo
uv pip -q install -p venv-nemo --index https://download.pytorch.org/whl/cpu --index-strategy unsafe-best-match torch torchaudio 'nemo_toolkit[asr]' gguf pyyaml
for name in "$@"; do
  src=$(ls models/nemo/$name/*.nemo | head -1)
  venv-nemo/bin/python pcpp/scripts/convert_parakeet_to_gguf.py --model "$src" --output models/gguf/$name-q8_0.gguf --dtype q8_0 || echo "FAIL $name"
done

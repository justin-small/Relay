#!/bin/bash
# Round 2's models: 4, 5 and 6-bit quantizations from the 16-bit file, and the telephone retrain (CC BY-NC) downloaded
# for conversion. The download is only unpacked and read here, never loaded as code.
set -e
cd /root/diar-spike
g=models/gguf/nemotron-3-diarization
for q in q4_k q5_k q6_k; do
  [ -f $g-$q.gguf ] || pcpp/build/examples/cli/parakeet-cli quantize $g-f16.gguf $g-$q.gguf $q
done
mkdir -p models/nemo/phone raw/phone
repo=Scicom-intl/Who-Spoke-When-Over-the-Phone-Nemotron-3-Diarization
[ -f models/nemo/phone/phone.nemo ] || curl -sfL -o models/nemo/phone/phone.nemo "https://huggingface.co/$repo/resolve/main/Who-Spoke-When-Over-the-Phone-Nemotron-3-Diarization.nemo"
echo MEMBERS
tar -tf models/nemo/phone/phone.nemo
tar -xf models/nemo/phone/phone.nemo -C raw/phone
echo TARGETS
grep -rhE '_target_|^target' raw/phone --include=*.yaml | sort | uniq -c
echo WEIGHTS
venv-nemo/bin/python -c 'import glob,torch; s=torch.load(glob.glob("raw/phone/**/*.ckpt",recursive=True)[0],map_location="cpu",weights_only=True); print(len(s),"tensors load as plain weights")'
echo CONVERTER
grep -nE 'torch\.load|restore_from|instantiate|extractall|weights_only' pcpp/scripts/convert_parakeet_to_gguf.py
ls -l $g-*.gguf

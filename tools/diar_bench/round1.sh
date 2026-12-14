#!/bin/bash
# Round 1: every candidate. Words from the offline transcription models first, then end-to-end models, whole pipelines,
# speaker embeddings (same segmentation) and segmentation models (same embedding).
cd /root/diar-spike
bash run.sh stt:ultra-q8_0 stt:redux-packed stt:tdt_ctc-110m-q8_0
bash run.sh pk:nemotron-3-diarization-q8_0 pk:nemotron-3-diarization-f16 pk:nemotron-3-diarization-q8_0@model \
  pk:nemotron-3-diarization-q8_0@very_low nemo:sf4 nemo:sf8-mago \
  lseend:AMI lseend:CALLHOME lseend:DIHARD_II lseend:DIHARD_III pyannote:community-1
SEG=sherpa-onnx-pyannote-segmentation-3-0/model.onnx
CAM=3dspeaker_speech_campplus_sv_en_voxceleb_16k
combos=()
for e in $CAM 3dspeaker_speech_eres2net_sv_en_voxceleb_16k 3dspeaker_speech_eres2netv2_sv_zh-cn_16k-common nemo_en_titanet_small \
  nemo_en_titanet_large nemo_en_speakerverification_speakernet wespeaker_en_voxceleb_CAM++ wespeaker_en_voxceleb_CAM++_LM \
  wespeaker_en_voxceleb_resnet34_LM wespeaker_en_voxceleb_resnet152_LM; do combos+=("$SEG+$e"); done
for s in sherpa-onnx-pyannote-segmentation-3-0/model.int8.onnx sherpa-onnx-reverb-diarization-v1/model.onnx \
  sherpa-onnx-reverb-diarization-v1/model.int8.onnx sherpa-onnx-reverb-diarization-v2/model.int8.onnx; do combos+=("$s+$CAM"); done
for c in "${combos[@]}"; do
  best=$(venv/bin/python tune.py "$c" 2>>tune.log)
  [ -n "$best" ] && bash run.sh "$best"
  venv/bin/python score.py > scores.tsv 2>score.err
done
venv/bin/python score.py > scores.tsv 2>score.err
echo ROUND1 DONE

#!/bin/bash
# Round 2, Nemotron 3 only: the telephone retrain, then threshold and pause tuning of NVIDIA's weights, then the 1.04 s
# streaming profile on the two short sets (it runs slower than real time on 4 cores). Run prep2.sh and
# `convert.sh phone` first.
cd /root/diar-spike
score() { venv/bin/python score.py > scores.tsv 2> score.err || tail -n 4 score.err; }
bash run.sh pk:phone-q8_0@model
score
venv/bin/python tune3.py
bash run.sh pk:nemotron3-tuned@model
venv/bin/python tune3.py apply pk__nemotron3-tuned@model pk__nemotron-3-diarization-q8_0@model pk__phone-q8_0@model
score
SETS="party comms" bash run.sh pk:nemotron-3-diarization-q8_0@low
venv/bin/python tune3.py apply pk__nemotron-3-diarization-q8_0@low
score
echo ROUND2 DONE "$(date +%T)"

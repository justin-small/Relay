#!/bin/bash
# Each model runs alone: 4 physical cores, 4 GB, no swap, no GPU, no network.
cd /root/stt-spike
LIMITS="-p MemoryMax=4G -p MemorySwapMax=0 -p AllowedCPUs=0,2,4,6"
ENVS="env CUDA_VISIBLE_DEVICES= OMP_NUM_THREADS=4 CACTUS_TELEMETRY=0 DO_NOT_TRACK=1 HF_HUB_OFFLINE=1"
systemd-run --scope -q $LIMITS bash -c 'echo "cpus=$(nproc) memory.max=$(cat /sys/fs/cgroup$(cut -d: -f3 /proc/self/cgroup)/memory.max)"'
for m in "$@"; do
  f=results/${m/:/__}.jsonl
  [ -s $f ] && continue
  py=venv/bin/python; case $m in cactus:*) py=venv-vendor/bin/python;; cohere:*) py=venv-master/bin/python;; onnxasr:*) py=venv-onnx/bin/python;; esac
  echo "== $m $(date +%T)"
  systemd-run --scope -q $LIMITS unshare -n $ENVS timeout 3600 $py bench.py $m > log-${m/:/__}.txt 2>&1
  rc=$?; [ $rc -eq 0 ] || { echo "FAILED $m exit $rc"; tail -5 log-${m/:/__}.txt; echo $rc > ${f%.jsonl}.failed; }
done
echo DONE $(date +%T)

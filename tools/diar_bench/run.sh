#!/bin/bash
# Each engine runs alone on 4 physical cores and 4 GB, with no swap, GPU or network. `run.sh <engine> ...`; SETS picks test sets.
cd /root/diar-spike
LIMITS="-p MemoryMax=4G -p MemorySwapMax=0 -p AllowedCPUs=0,2,4,6"
ENVS="env CUDA_VISIBLE_DEVICES= OMP_NUM_THREADS=4 PARAKEET_DEVICE=cpu HF_HUB_OFFLINE=1"
for e in "$@"; do
  py=venv/bin/python; case $e in pyannote:*) py=venv-pyannote/bin/python;; nemo:*) py=venv-nemo/bin/python;; esac
  log=log-$(echo "$e" | tr ':/' '__').txt
  echo "== $e $(date +%T)"
  systemd-run --scope -q $LIMITS unshare -n $ENVS timeout 7200 $py bench.py "$e" $SETS > "$log" 2>&1 || { echo "FAILED $e exit $?"; tail -4 "$log"; }
done
echo DONE $(date +%T)

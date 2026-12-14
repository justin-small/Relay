"""Picks each sherpa pipeline's clustering threshold by DER on the tuning set, so no pipeline is judged on a bad default.
`tune.py <seg>+<embedding> ...` prints the engine name to run on the test sets."""

import subprocess
import sys

from pyannote.metrics.diarization import DiarizationErrorRate

from score import ROOT, annotation, rttm

THRESHOLDS = ["0.5", "0.6", "0.7", "0.8", "0.9"]


def der(engine):
    metric = DiarizationErrorRate()
    for ref in sorted((ROOT / "data/tune").glob("*.rttm")):
        heard = ROOT / "results" / engine / "tune" / ref.name
        if not heard.exists():
            return None
        metric(annotation(rttm(ref)), annotation(rttm(heard)))
    return abs(metric)


for combo in sys.argv[1:]:
    scored = {}
    for t in THRESHOLDS:
        spec = f"sherpa:{combo}+{t}"
        subprocess.run(["bash", str(ROOT / "run.sh"), spec], env={"SETS": "tune", "PATH": "/usr/sbin:/usr/bin:/sbin:/bin"}, stdout=sys.stderr, check=True)
        value = der(spec.replace(":", "__").replace("/", "~"))
        print(combo, t, value, file=sys.stderr, flush=True)
        if value is not None:
            scored[t] = value
    if scored:
        print(f"sherpa:{combo}+{min(scored, key=scored.get)}", flush=True)

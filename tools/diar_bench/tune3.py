"""Tunes Nemotron 3 Diarization on the tuning set: the speech threshold, then filling short pauses and padding turns.
`tune3.py` picks them; `tune3.py apply <results dir> ...` writes `<dir>+clean` with the chosen pause filling and padding."""

import json
import shutil
import subprocess
import sys
from itertools import groupby

from pyannote.core import Annotation, Segment
from pyannote.metrics.diarization import DiarizationErrorRate

from score import ROOT, annotation, rttm

GGUF = ROOT / "models/gguf"
BASE = GGUF / "nemotron-3-diarization-q8_0.gguf"
BEST = ROOT / "results-best.json"
THRESHOLDS = [0.15, 0.25, 0.35, 0.5, 0.65]
FILLS = [0.0, 0.25, 0.5, 1.0]
PADS = [0.0, 0.1, 0.2]


def clean(turns, fill, pad, length):
    """Each speaker's turns widened by `pad`, then joined across pauses of at most `fill` seconds."""
    out = []
    for who, mine in groupby(sorted(turns), key=lambda t: t[0]):
        joined = []
        for _, s, e in mine:
            s, e = max(0.0, s - pad), min(length, e + pad)
            if joined and s - joined[-1][1] <= fill:
                joined[-1][1] = max(joined[-1][1], e)
            else:
                joined.append([s, e])
        out += [(who, s, e) for s, e in joined]
    return out


def span(result):
    return json.loads(result.with_suffix(".json").read_text())["audio_s"]


def score(engine, fill, pad):
    metric = DiarizationErrorRate()
    for ref in sorted((ROOT / "data/tune").glob("*.rttm")):
        heard = ROOT / "results" / engine / "tune" / ref.name
        length = span(heard)
        uem = Annotation()
        uem[Segment(0, length)] = "u"
        metric(annotation(rttm(ref)), annotation(clean(rttm(heard), fill, pad, length)), uem=uem.get_timeline())
    return abs(metric)


def tune():
    scored = {}
    for value in THRESHOLDS:
        name = f"nemotron3-t{round(value * 100):02d}"
        subprocess.run([str(ROOT / "venv-nemo/bin/python"), str(ROOT / "thresh.py"), str(value), str(BASE), str(GGUF / f"{name}.gguf")], check=True)
        subprocess.run(["bash", str(ROOT / "run.sh"), f"pk:{name}@model"], env={"SETS": "tune", "PATH": "/usr/sbin:/usr/bin:/sbin:/bin"}, check=True)
        for fill in FILLS:
            for pad in PADS:
                der = score(f"pk__{name}@model", fill, pad)
                scored[value, fill, pad] = der
                print(f"tune threshold={value} fill={fill} pad={pad} DER={100 * der:.2f}", flush=True)
    value, fill, pad = min(scored, key=scored.get)
    shutil.copyfile(GGUF / f"nemotron3-t{round(value * 100):02d}.gguf", GGUF / "nemotron3-tuned.gguf")
    BEST.write_text(json.dumps({"threshold": value, "fill": fill, "pad": pad, "tune_der": 100 * scored[value, fill, pad], "default_der": 100 * scored[0.5, 0.0, 0.0]}))
    print("BEST", BEST.read_text(), flush=True)


def apply(engines):
    best = json.loads(BEST.read_text())
    for engine in engines:
        source, target = ROOT / "results" / engine, ROOT / "results" / f"{engine}+clean"
        for heard in source.glob("*/*.rttm"):
            out = target / heard.parent.name
            out.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(heard.with_suffix(".json"), out / f"{heard.stem}.json")
            turns = clean(rttm(heard), best["fill"], best["pad"], span(heard))
            (out / heard.name).write_text("".join(f"SPEAKER {heard.stem} 1 {s:.3f} {e - s:.3f} <NA> <NA> {who} <NA> <NA>\n" for who, s, e in turns))


if __name__ == "__main__":
    if sys.argv[1:2] == ["apply"]:
        apply(sys.argv[2:])
    else:
        tune()

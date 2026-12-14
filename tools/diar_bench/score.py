"""Scores every results/<engine>/<set>/<id>.rttm: DER and JER (pyannote.metrics), speaker-count error, and, where there
is a transcript, cpWER (meeteval) after giving each offline STT word to the speaker the engine heard."""

import json
import re
import sys
from collections import defaultdict
from pathlib import Path

from meeteval.wer import cp_word_error_rate
from pyannote.core import Annotation, Segment
from pyannote.metrics.diarization import DiarizationErrorRate, JaccardErrorRate

ROOT = Path("/root/diar-spike")
STT = ["ultra-q8_0", "redux-packed", "tdt_ctc-110m-q8_0"]


def rttm(path):
    turns = []
    for line in path.read_text().splitlines():
        p = line.split()
        if p and p[0] == "SPEAKER" and float(p[4]) > 0:
            turns.append((p[7], float(p[3]), float(p[3]) + float(p[4])))
    return turns


def annotation(turns):
    a = Annotation()
    for i, (who, s, e) in enumerate(turns):
        a[Segment(s, e), i] = who
    return a


def plain(word):
    return re.sub(r"[^a-z0-9' ]", "", word.lower()).strip()


def attribute(words, turns):
    """Each recognised word goes to the turn it overlaps most, else to the nearest."""
    out = defaultdict(list)
    for word, s, e in words:
        word = plain(word)
        if not word:
            continue
        if turns:
            who = max(turns, key=lambda t: (min(e, t[2]) - max(s, t[1]), -abs((s + e) - (t[1] + t[2]))))[0]
        else:
            who = "nobody"
        out[who].append(word)
    return {k: " ".join(v) for k, v in out.items()}


def main():
    rows = []
    for engine in sorted((ROOT / "results").iterdir()):
        if not engine.is_dir() or engine.name == "stt":
            continue
        for name in ("vox", "notsofar", "party", "comms"):
            refs = sorted((ROOT / "data" / name).glob("*.rttm"))
            done = [r for r in refs if (engine / name / r.name).exists()]
            if not done:
                continue
            der, jer, count, secs, took = DiarizationErrorRate(), JaccardErrorRate(), [], 0.0, 0.0
            errors = {m: [0, 0] for m in STT}
            for ref in done:
                truth, heard = rttm(ref), rttm(engine / name / ref.name)
                span = json.loads((engine / name / f"{ref.stem}.json").read_text())
                secs += span["audio_s"]
                took += span["wall_s"]
                uem = Annotation()
                uem[Segment(0, span["audio_s"])] = "u"
                for metric in (der, jer):
                    metric(annotation(truth), annotation(heard), uem=uem.get_timeline())
                count.append(abs(len({t[0] for t in truth}) - len({t[0] for t in heard})))
                script = ref.with_suffix("").with_suffix(".words.json")
                if not script.exists():
                    continue
                said = defaultdict(list)
                for who, word, s, _ in sorted(json.loads(script.read_text()), key=lambda w: w[2]):
                    said[who].append(plain(word))
                said = {k: " ".join(filter(None, v)) for k, v in said.items()}
                for model in STT:
                    stt = ROOT / "results/stt" / model / name / f"{ref.stem}.json"
                    if stt.exists():
                        r = cp_word_error_rate(said, attribute(json.loads(stt.read_text()), heard))
                        errors[model][0] += r.errors
                        errors[model][1] += r.length
            parts = der[:]
            rows.append(
                [engine.name, name, f"{len(done)}/{len(refs)}", f"{100 * abs(der):.1f}",
                 f"{100 * parts['missed detection'] / parts['total']:.1f}", f"{100 * parts['false alarm'] / parts['total']:.1f}",
                 f"{100 * parts['confusion'] / parts['total']:.1f}", f"{100 * abs(jer):.1f}", f"{sum(count) / len(count):.2f}",
                 *[f"{100 * e / n:.1f}" if n else "-" for e, n in errors.values()],
                 f"{secs / took:.1f}" if took else "-",
                 f"{max(json.loads((engine / name / f'{r.stem}.json').read_text())['rss_mb'] for r in done):.0f}"]
            )
    head = ["engine", "set", "files", "DER", "miss", "false", "confusion", "JER", "count_err", *[f"cpWER_{m}" for m in STT], "x_realtime", "peak_MB"]
    print("\t".join(head))
    for row in rows:
        print("\t".join(row))


if __name__ == "__main__":
    sys.exit(main())

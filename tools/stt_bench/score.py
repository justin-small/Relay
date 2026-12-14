"""WER with the Open ASR Leaderboard's English normaliser, plus speed and memory, from results/."""
import glob, json, os, random, sys
import jiwer

sys.path.insert(0, "open_asr_leaderboard")
from normalizer import EnglishTextNormalizer

norm = EnglishTextNormalizer()
SETS = ["librispeech", "ami", "earnings22", "voxpopuli", "urgent2024"]

def errors(rows):
    out = []
    for r in rows:
        ref, hyp = norm(r["ref"]), norm(r["hyp"])
        if not ref:
            continue
        o = jiwer.process_words(ref, hyp)
        out.append((o.substitutions + o.deletions + o.insertions, o.hits + o.substitutions + o.deletions, r["set"]))
    return out

def wer(e):
    return 100 * sum(x[0] for x in e) / sum(x[1] for x in e)

table = []
for f in glob.glob("results/*.jsonl"):
    rows = [json.loads(line) for line in open(f)]
    e = errors(rows)
    per = {s: wer([x for x in e if x[2] == s]) for s in SETS}
    mean = sum(per.values()) / len(SETS)  # the leaderboard averages the sets, each weighted the same
    rng = random.Random(0)  # nosec B311 - a seed makes the interval repeatable
    by = {s: [x for x in e if x[2] == s] for s in SETS}
    boot = sorted(sum(wer(rng.choices(by[s], k=len(by[s]))) for s in SETS) / len(SETS) for _ in range(1000))
    meta = json.load(open(f + ".meta"))
    audio, spent = sum(r["seconds"] for r in rows), sum(r["decode_s"] for r in rows)
    lat = sorted(r["decode_s"] for r in rows)
    table.append(dict(model=os.path.basename(f)[:-6], wer=mean, lo=boot[25], hi=boot[974], rtfx=audio / spent,
                      p95_s=lat[int(len(lat) * 0.95)], rss_mb=meta["peak_rss_mb"], load_s=meta["load_s"], **per))
table.sort(key=lambda r: r["wer"])
cols = ["model", "wer", "lo", "hi", *SETS, "rtfx", "p95_s", "rss_mb", "load_s"]
print("\t".join(cols))
for r in table:
    print("\t".join(r[c] if c == "model" else f"{r[c]:.2f}" for c in cols))

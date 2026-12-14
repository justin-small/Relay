"""Draw a fixed, seeded subset of each Open ASR Leaderboard test set: 16 kHz wav + manifest."""
import io, json, os, random
import numpy as np, pyarrow.parquet as pq, soundfile as sf
from scipy.signal import resample_poly

SETS = ["librispeech", "ami", "earnings22", "voxpopuli", "urgent2024"]
PER_SET, SEED, MAX_S = 100, 0, 30.0
os.makedirs("data/wav", exist_ok=True)
rows = []
for name in SETS:
    pf = pq.ParquetFile(f"data/{name}.parquet")
    lengths = pf.read(columns=["audio_length_s", "text"]).to_pylist()
    ok = [i for i, r in enumerate(lengths) if 0 < r["audio_length_s"] <= MAX_S
          and r["text"].strip() and r["text"].strip() != "ignore time segment in scoring"]
    pick = set(random.Random(SEED).sample(ok, PER_SET))  # nosec B311 - a seed makes the sample repeatable
    at = 0
    for g in range(pf.num_row_groups):
        n = pf.metadata.row_group(g).num_rows
        wanted = [i for i in pick if at <= i < at + n]
        if wanted:
            table = pf.read_row_group(g, columns=["audio", "text"])
            for i in sorted(wanted):
                r = table.slice(i - at, 1).to_pylist()[0]
                x, sr = sf.read(io.BytesIO(r["audio"]["bytes"]), dtype="float32", always_2d=True)
                x = x.mean(axis=1)
                if sr != 16000:
                    x = resample_poly(x, 16000, sr).astype(np.float32)
                path = f"data/wav/{name}-{i:05d}.wav"
                sf.write(path, x, 16000, subtype="PCM_16")
                rows.append({"set": name, "path": path, "ref": r["text"], "seconds": len(x) / 16000})
        at += n
with open("data/manifest.jsonl", "w") as f:
    f.writelines(json.dumps(r) + "\n" for r in rows)
for name in SETS:
    s = [r["seconds"] for r in rows if r["set"] == name]
    print(name, len(s), "utterances", round(sum(s) / 60, 1), "min")

"""Builds the three test sets as data/<set>/<id>.wav (16 kHz mono), .rttm (who spoke when) and, where there is a
transcript, .words.json ([speaker, word, start, end]). All sets have 5 to 8 speakers."""

import io
import json
import random
from pathlib import Path

import numpy as np
import pyarrow.parquet as pq
import soundfile as sf
from scipy.signal import butter, resample_poly, sosfilt

ROOT = Path("/root/diar-spike")
RATE = 16000


def save(name, ident, audio, turns, words=None):
    out = ROOT / "data" / name
    out.mkdir(parents=True, exist_ok=True)
    sf.write(out / f"{ident}.wav", audio, RATE, subtype="PCM_16")
    lines = [f"SPEAKER {ident} 1 {s:.3f} {e - s:.3f} <NA> <NA> {who} <NA> <NA>\n" for who, s, e in sorted(turns, key=lambda t: t[1])]
    (out / f"{ident}.rttm").write_text("".join(lines))
    if words:
        (out / f"{ident}.words.json").write_text(json.dumps(words))


def decode(blob):
    audio, rate = sf.read(io.BytesIO(blob), dtype="float32", always_2d=True)
    audio = audio.mean(axis=1)
    return audio if rate == RATE else resample_poly(audio, RATE, rate)


def voxconverse(limit=12, tune=3):
    """Real broadcast and debate audio; speaker turns only."""
    taken = 0
    for shard in sorted((ROOT / "raw/voxconverse/data").glob("test-*.parquet")):
        for batch in pq.ParquetFile(shard).iter_batches(batch_size=1):
            row = batch.to_pylist()[0]
            turns = list(zip(row["speakers"], row["timestamps_start"], row["timestamps_end"]))
            if not 5 <= len({t[0] for t in turns}) <= 8:
                continue
            audio = decode(row["audio"]["bytes"])
            if len(audio) > 12 * 60 * RATE:  # keep a run to hours, not days
                continue
            # The files after the scored ones are only for choosing clustering thresholds.
            save("vox" if taken < limit else "tune", f"vox{taken:02d}", audio, turns)
            taken += 1
            if taken == limit + tune:
                return taken
    return taken


def notsofar(limit=6):
    """Real meetings on one far-field microphone, with word timings."""
    taken = 0
    for meta in sorted((ROOT / "raw/notsofar").rglob("gt_meeting_metadata.json")):
        room = meta.parent
        wav = next(room.glob("sc_*/ch0.wav"), None)
        script = room / "gt_transcription.json"
        if wav is None or not script.exists():
            continue
        lines = json.loads(script.read_text())
        audio = decode(wav.read_bytes())
        turns = [(u["speaker_id"], u["start_time"], u["end_time"]) for u in lines]
        words = [[u["speaker_id"], w, s, e] for u in lines for w, s, e in u["word_timing"] if not w.startswith("<")]
        save("notsofar", room.name, audio, turns, words)
        taken += 1
        if taken == limit:
            break
    return taken


def simulated(minutes=6, seed=0):
    """A talkback party line built from LibriSpeech: 5 to 8 known voices taking short turns, some over each other, once clean
    and once band limited with noise. The speakers and words are exact by construction."""
    table = pq.read_table(ROOT / "raw/librispeech.parquet")
    voices = {}
    for row in table.to_pylist():
        voices.setdefault(row["id"].split("-")[0], []).append(row)
    usable = sorted(v for v, rows in voices.items() if len(rows) >= 20)
    band = butter(4, [300, 3400], "bandpass", fs=RATE, output="sos")
    taken = 0
    for count in (5, 6, 7, 8):
        for trial in range(1):
            rng = random.Random(100 * count + trial + seed)
            cast = rng.sample(usable, count)
            queue = {v: rng.sample(voices[v], len(voices[v])) for v in cast}
            clips, turns, words, at, last = [], [], [], 0.5, None
            order = rng.sample(cast, count)  # everyone speaks early
            while at < minutes * 60:
                who = order.pop() if order else rng.choice([v for v in cast if v != last])
                if not queue[who]:
                    queue[who] = rng.sample(voices[who], len(voices[who]))
                row = queue[who].pop()
                audio = decode(row["audio"]["bytes"])
                audio = audio[: rng.randint(2, 9) * RATE]
                audio = audio * (0.08 * 10 ** (rng.uniform(-6, 6) / 20) / (np.sqrt(np.mean(audio**2)) + 1e-9))
                length = len(audio) / RATE
                clips.append((int(at * RATE), audio))
                turns.append((who, at, at + length))
                # LibriSpeech has no word times: spread the words over the clip, keeping those inside the cut.
                said = row["text"].lower().split()
                whole = len(decode(row["audio"]["bytes"])) / RATE
                step = whole / max(len(said), 1)
                words += [[who, w, at + i * step, at + (i + 1) * step] for i, w in enumerate(said) if (i + 1) * step <= length + 0.3]
                last = who
                at += length + (-rng.uniform(0.3, 1.5) if rng.random() < 0.15 else rng.uniform(0.2, 1.2))
            mix = np.zeros(max(start + len(a) for start, a in clips), dtype="float32")
            for start, a in clips:
                mix[start : start + len(a)] += a
            mix = np.clip(mix, -1, 1)
            save("tune" if seed else "party", f"party{count}{'ab'[trial]}{seed or ''}", mix, turns, words)
            noise = np.random.default_rng(count * 10 + trial).normal(0, 1, len(mix)).astype("float32")
            comms = sosfilt(band, mix)
            comms += noise * (np.sqrt(np.mean(comms**2)) * 10 ** (-15 / 20))
            save("tune" if seed else "comms", f"comms{count}{'ab'[trial]}{seed or ''}",np.clip(comms, -1, 1).astype("float32"), turns, words)
            taken += 2
    return taken


print("vox", voxconverse())
print("notsofar", notsofar())
print("party+comms", simulated())
print("tune party+comms", simulated(minutes=3, seed=7))

"""One engine over every test file, the model loaded once. `bench.py <engine> [sets]` writes results/<engine>/<set>/<id>.rttm
and a .json with the audio length, the time taken and the process's peak memory.

  pk:<gguf>[@model|low|very_low|ultra_low]   parakeet.cpp diarization, whole file or streaming in a latency mode
  sherpa:<seg>+<embedding>+<threshold>       sherpa-onnx segmentation, speaker embedding and clustering
  pyannote:community-1                       pyannote.audio pipeline
  lseend:<variant>                           LS-EEND streaming ONNX
  nemo:<name under models/nemo>              a Sortformer checkpoint in NeMo
  stt:<gguf>                                 word times from an offline transcription model, for cpWER
"""

import ctypes as C
import json
import resource
import sys
import tempfile
import time
from pathlib import Path

import numpy as np
import soundfile as sf

ROOT = Path("/root/diar-spike")
RATE = 16000
THREADS = 4
LATENCY = ["model", "low", "very_low", "ultra_low"]


class Turn(C.Structure):
    _fields_ = [("speaker", C.c_int), ("start", C.c_float), ("end", C.c_float)]


def parakeet(name):
    lib = C.CDLL(str(ROOT / "pcpp/build/libparakeet.so"))
    lib._ZN2pk15set_num_threadsEi(THREADS)
    lib.parakeet_capi_load.restype = C.c_void_p
    lib.parakeet_capi_load.argtypes = [C.c_char_p]
    lib.parakeet_capi_free_string.argtypes = [C.c_void_p]
    ctx = lib.parakeet_capi_load(str(ROOT / "models/gguf" / f"{name}.gguf").encode())
    if not ctx:
        raise RuntimeError(f"could not load {name}")
    return lib, ctx


def text_of(lib, pointer):
    if not pointer:
        raise RuntimeError("the engine returned nothing")
    out = json.loads(C.string_at(pointer))
    lib.parakeet_capi_free_string(pointer)
    return out


def pk(spec):
    name, _, mode = spec.partition("@")
    lib, ctx = parakeet(name)
    if not mode:
        lib.parakeet_capi_diarize_path.restype = C.c_void_p
        lib.parakeet_capi_diarize_path.argtypes = [C.c_void_p, C.c_char_p]

        def whole(audio, path):
            out = text_of(lib, lib.parakeet_capi_diarize_path(ctx, str(path).encode()))
            return [(s["speaker"], s["start"], s["end"]) for s in out["segments"]]

        return whole
    lib.parakeet_capi_diarize_stream_begin_latency.restype = C.c_void_p
    lib.parakeet_capi_diarize_stream_begin_latency.argtypes = [C.c_void_p, C.c_int]
    lib.parakeet_capi_diarize_stream_feed.argtypes = [C.c_void_p, C.POINTER(C.c_float), C.c_int, C.c_int, C.POINTER(C.POINTER(Turn)), C.POINTER(C.c_int)]
    lib.parakeet_capi_free_diar_segments.argtypes = [C.POINTER(Turn)]
    lib.parakeet_capi_diarize_stream_free.argtypes = [C.c_void_p]

    def stream(audio, path):
        session = lib.parakeet_capi_diarize_stream_begin_latency(ctx, LATENCY.index(mode))
        turns, step = [], RATE // 10
        for at in range(0, len(audio), step):
            piece = np.ascontiguousarray(audio[at : at + step])
            found, n = C.POINTER(Turn)(), C.c_int()
            samples = piece.ctypes.data_as(C.POINTER(C.c_float))
            if lib.parakeet_capi_diarize_stream_feed(session, samples, len(piece), at + step >= len(audio), C.byref(found), C.byref(n)):
                raise RuntimeError("stream feed failed")
            turns += [(found[i].speaker, found[i].start, found[i].end) for i in range(n.value)]
            lib.parakeet_capi_free_diar_segments(found)
        lib.parakeet_capi_diarize_stream_free(session)
        return turns

    return stream


def sherpa(spec):
    import sherpa_onnx

    # Embedding names hold "+" (CAM++), so split from both ends.
    seg, rest = spec.split("+", 1)
    emb, threshold = rest.rsplit("+", 1)
    config = sherpa_onnx.OfflineSpeakerDiarizationConfig(
        segmentation=sherpa_onnx.OfflineSpeakerSegmentationModelConfig(
            pyannote=sherpa_onnx.OfflineSpeakerSegmentationPyannoteModelConfig(model=str(ROOT / "models/seg" / seg)), num_threads=THREADS
        ),
        embedding=sherpa_onnx.SpeakerEmbeddingExtractorConfig(model=str(ROOT / "models/emb" / f"{emb}.onnx"), num_threads=THREADS),
        clustering=sherpa_onnx.FastClusteringConfig(num_clusters=-1, threshold=float(threshold)),
        min_duration_on=0.3,
        min_duration_off=0.5,
    )
    engine = sherpa_onnx.OfflineSpeakerDiarization(config)
    return lambda audio, path: [(s.speaker, s.start, s.end) for s in engine.process(audio).sort_by_start_time()]


def nemo(name):
    """Sortformer checkpoints parakeet.cpp cannot load, in NeMo itself with the model card's longest-chunk streaming setting."""
    import torch
    from nemo.collections.asr.models import SortformerEncLabelModel

    torch.set_num_threads(THREADS)
    model = SortformerEncLabelModel.restore_from(str(next((ROOT / "models/nemo" / name).glob("*.nemo"))), map_location="cpu", strict=False)
    model.eval()
    modules = model.sortformer_modules
    modules.chunk_len, modules.chunk_right_context, modules.fifo_len, modules.spkcache_update_period = 340, 40, 40, 300

    def run(audio, path):
        lines = model.diarize(audio=[str(path)], batch_size=1)[0]
        return [(who, float(start), float(end)) for start, end, who in (line.split() for line in lines)]

    return run


def pyannote(spec):
    import torch
    from pyannote.audio import Pipeline
    from pyannote.audio.core.task import Problem, Resolution, Specifications

    # The checkpoint pickles these classes, which torch refuses to load unless they are named.
    torch.serialization.add_safe_globals([Specifications, Problem, Resolution, torch.torch_version.TorchVersion])
    torch.set_num_threads(THREADS)
    pipeline = Pipeline.from_pretrained(str(ROOT / "models" / spec))

    def run(audio, path):
        out = pipeline({"waveform": torch.from_numpy(audio)[None], "sample_rate": RATE})
        heard = getattr(out, "speaker_diarization", out)
        return [(who, turn.start, turn.end) for turn, _, who in heard.itertracks(yield_label=True)]

    return run


def lseend(variant):
    base = ROOT / "models/ls-eend"
    sys.path[:0] = [str(base / "example"), str(base / "example/datasets")]
    import librosa
    import onnxruntime as ort
    from ls_eend_onnx_runtime import ONNXLSEENDInferenceEngine
    from scipy.signal import medfilt

    real = ort.SessionOptions

    def options():
        o = real()
        o.intra_op_num_threads = THREADS
        return o

    ort.SessionOptions = options
    engine = ONNXLSEENDInferenceEngine(next((base / variant.replace("_", " ")).glob("*.onnx")))

    def run(audio, path):
        rate = engine.target_sample_rate
        result = engine.infer_audio(librosa.resample(audio, orig_sr=RATE, target_sr=rate), rate)
        active = medfilt((result.probabilities > 0.5).astype(float), (11, 1)) > 0.5
        turns = []
        for who in range(active.shape[1]):
            edges = np.flatnonzero(np.diff(np.r_[0, active[:, who].astype(int), 0]))
            turns += [(who, a / result.frame_hz, b / result.frame_hz) for a, b in zip(edges[::2], edges[1::2])]
        return turns

    return run


def phrases(audio, longest=12, window=4):
    """Cut as the product does: at the quietest point near the end of at most `longest` seconds."""
    at, step = 0, RATE // 50
    while at < len(audio):
        if len(audio) - at <= longest * RATE:
            yield at, audio[at:]
            return
        tail = audio[at + (longest - window) * RATE : at + longest * RATE]
        energy = [np.mean(tail[i : i + step] ** 2) for i in range(0, len(tail) - step, step)]
        cut = at + (longest - window) * RATE + (int(np.argmin(energy)) + 1) * step
        yield at, audio[at:cut]
        at = cut


def stt(name):
    lib, ctx = parakeet(name)
    lib.parakeet_capi_transcribe_path_json.restype = C.c_void_p
    lib.parakeet_capi_transcribe_path_json.argtypes = [C.c_void_p, C.c_char_p, C.c_int]

    def run(audio, path):
        words = []
        with tempfile.NamedTemporaryFile(suffix=".wav") as clip:
            for start, piece in phrases(audio):
                sf.write(clip.name, piece, RATE, subtype="PCM_16")
                out = text_of(lib, lib.parakeet_capi_transcribe_path_json(ctx, clip.name.encode(), 0))
                words += [[w["w"], w["start"] + start / RATE, w["end"] + start / RATE] for w in out["words"]]
        return words

    return run


def main():
    spec = sys.argv[1]
    sets = sys.argv[2].split(",") if len(sys.argv) > 2 else ["vox", "notsofar", "party", "comms"]
    kind, _, rest = spec.partition(":")
    run = {"pk": pk, "sherpa": sherpa, "pyannote": pyannote, "lseend": lseend, "stt": stt, "nemo": nemo}[kind](rest)
    name = rest if kind == "stt" else spec.replace(":", "__").replace("/", "~")
    for group in sets:
        out = ROOT / "results" / ("stt/" + name if kind == "stt" else name) / group
        out.mkdir(parents=True, exist_ok=True)
        for wav in sorted((ROOT / "data" / group).glob("*.wav")):
            target = out / f"{wav.stem}.{'json' if kind == 'stt' else 'rttm'}"
            if target.exists():
                continue
            audio, rate = sf.read(wav, dtype="float32")
            assert rate == RATE
            began = time.monotonic()
            result = run(audio, wav)
            took = time.monotonic() - began
            if kind == "stt":
                target.write_text(json.dumps(result))
            else:
                used = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024
                (out / f"{wav.stem}.json").write_text(json.dumps({"audio_s": len(audio) / RATE, "wall_s": took, "rss_mb": used}))
                target.write_text("".join(f"SPEAKER {wav.stem} 1 {s:.3f} {e - s:.3f} <NA> <NA> {who} <NA> <NA>\n" for who, s, e in result))
            print(group, wav.stem, f"{len(audio) / RATE:.0f}s in {took:.1f}s", flush=True)


if __name__ == "__main__":
    main()

"""Transcribe the manifest with one model; write one JSON line per utterance to results/<model>.jsonl."""
import glob, json, os, resource, sys, time
import numpy as np, soundfile as sf

THREADS, SR = 4, 16000
M = "models/sherpa-onnx-"

def pick(d, stem):
    hits = sorted(glob.glob(f"{d}/*{stem}*int8*.onnx")) or sorted(glob.glob(f"{d}/*{stem}*.onnx")) or sorted(glob.glob(f"{d}/*{stem}*.ort"))
    if not hits:
        raise SystemExit(f"no {stem} in {d}")
    return hits[0]

def offline(rec):
    def run(x):
        s = rec.create_stream()
        s.accept_waveform(SR, x)
        rec.decode_stream(s)
        return s.result.text
    return run

def online(rec):
    def run(x):
        s = rec.create_stream()
        for i in range(0, len(x), SR // 10):  # 100 ms at a time, as a live capture would
            s.accept_waveform(SR, x[i:i + SR // 10])
            while rec.is_ready(s):
                rec.decode_stream(s)
        s.accept_waveform(SR, np.zeros(SR, dtype=np.float32))
        s.input_finished()
        while rec.is_ready(s):
            rec.decode_stream(s)
        return rec.get_result(s)
    return run

def pcpp(path, stream):
    """parakeet.cpp through its C API (pcpp/include/parakeet_capi.h)."""
    import ctypes as C
    lib = C.CDLL("pcpp/build/libparakeet.so")
    ptr, floats = C.c_void_p, C.POINTER(C.c_float)
    def sig(name, res, *args):
        f = getattr(lib, "parakeet_capi_" + name)
        f.restype, f.argtypes = res, list(args)
        return f
    create = sig("load", ptr, C.c_char_p)
    error = sig("last_error", C.c_char_p, ptr)
    free = sig("free_string", None, ptr)
    once = sig("transcribe_pcm", ptr, ptr, floats, C.c_int, C.c_int, C.c_int)
    begin = sig("stream_begin", ptr, ptr)
    feed = sig("stream_feed", ptr, ptr, floats, C.c_int, C.POINTER(C.c_int))
    final = sig("stream_finalize", ptr, ptr)
    end = sig("stream_free", None, ptr)
    # The C API has no thread setting for streams and the default is 8, so call the CLI's --threads setter.
    lib._ZN2pk15set_num_threadsEi(C.c_int(THREADS))
    ctx = create(path.encode())
    if not ctx:
        raise SystemExit(f"parakeet.cpp could not load {path}")
    def take(p):
        if not p:
            raise SystemExit(error(ctx).decode())
        text = C.string_at(p).decode()
        free(p)
        return text
    def whole(x):
        x = np.ascontiguousarray(x)
        return take(once(ctx, x.ctypes.data_as(floats), len(x), SR, 0))
    def live(x):
        s = begin(ctx)
        if not s:
            raise SystemExit(error(ctx).decode())
        x = np.ascontiguousarray(np.concatenate([x, np.zeros(SR, dtype=np.float32)]))
        text, eou = "", C.c_int()
        for i in range(0, len(x), SR // 10):
            piece = x[i:i + SR // 10]
            text += take(feed(s, piece.ctypes.data_as(floats), len(piece), C.byref(eou)))
        text += take(final(s))
        end(s)
        return text
    return live if stream else whole

def load(model):
    kind, _, name = model.partition(":")
    if kind == "cactus":
        import cactus
        cactus.set_threads(THREADS)
        w = cactus.Whistle()
        def run(x):
            out = w.transcribe(np.ascontiguousarray(x))
            return out if isinstance(out, str) else getattr(out, "text", None) or out["text"]
        return run
    if kind == "asr4all":
        import onnxruntime as ort
        base = ort.SessionOptions
        class Capped(base):  # the release script leaves the thread count to the runtime
            def __init__(self):
                super().__init__()
                self.intra_op_num_threads = THREADS
        ort.SessionOptions = Capped
        sys.path.insert(0, f"models/{name}/onnx")
        import asr4all_onnx
        e = asr4all_onnx.load_engine(f"models/{name}/onnx")
        return lambda x: e.decode_offline(x)

    if kind in ("pcpp", "pcppstream"):
        return pcpp(f"models/gguf/{name}.gguf", stream=kind == "pcppstream")
    if kind == "onnxasr":  # name is <dir>[@int8]
        import onnx_asr, onnxruntime as ort
        d, _, quant = name.partition("@")
        opts = ort.SessionOptions()
        opts.intra_op_num_threads = THREADS
        m = onnx_asr.load_model("nemo-parakeet-tdt-0.6b-v3", f"models/{d}", quantization=quant or None,
                                sess_options=opts, providers=["CPUExecutionProvider"])
        return lambda x: m.recognize(x, sample_rate=SR)

    import sherpa_onnx as so
    d, n = M + name, THREADS
    off, on = so.OfflineRecognizer, so.OnlineRecognizer
    if kind == "whisper":
        return offline(off.from_whisper(encoder=pick(d, "encoder"), decoder=pick(d, "decoder"), tokens=glob.glob(f"{d}/*tokens.txt")[0], num_threads=n))
    if kind == "moonshine":
        return offline(off.from_moonshine_v2(encoder=f"{d}/encoder_model.ort", decoder=f"{d}/decoder_model_merged.ort", tokens=f"{d}/tokens.txt", num_threads=n))
    if kind == "sensevoice":
        return offline(off.from_sense_voice(model=pick(d, "model"), tokens=f"{d}/tokens.txt", num_threads=n, language="en", use_itn=True))
    if kind == "nemo":
        return offline(off.from_transducer(pick(d, "encoder"), pick(d, "decoder"), pick(d, "joiner"), f"{d}/tokens.txt", num_threads=n, model_type="nemo_transducer"))
    if kind == "stream":
        return online(on.from_transducer(f"{d}/tokens.txt", pick(d, "encoder"), pick(d, "decoder"), pick(d, "joiner"), num_threads=n))
    if kind == "cohere":
        return offline(off.from_cohere_transcribe(encoder=pick(d, "encoder"), decoder=pick(d, "decoder"), tokens=f"{d}/tokens.txt", num_threads=n, language="en"))
    if kind == "qwen3":
        return offline(off.from_qwen3_asr(conv_frontend=pick(d, "conv_frontend"), encoder=pick(d, "encoder"), decoder=pick(d, "decoder"), tokenizer=f"{d}/tokenizer", num_threads=n))
    raise SystemExit(f"unknown kind {kind}")

if __name__ == "__main__":
    model = sys.argv[1]
    rows = [json.loads(line) for line in open("data/manifest.jsonl")]
    t = time.perf_counter()
    run = load(model)
    load_s = time.perf_counter() - t
    run(sf.read(rows[0]["path"], dtype="float32")[0])  # warm up, not timed
    os.makedirs("results", exist_ok=True)
    out = f"results/{model.replace(':', '__')}.jsonl"
    with open(out + ".part", "w") as f:
        for i, r in enumerate(rows):
            x = sf.read(r["path"], dtype="float32")[0]
            t = time.perf_counter()
            hyp = run(x)
            r.update(hyp=hyp, decode_s=time.perf_counter() - t)
            f.write(json.dumps(r) + "\n")
            f.flush()
            if i % 50 == 0:
                print(model, i, "of", len(rows), flush=True)
    with open(out + ".meta", "w") as f:
        json.dump({"load_s": load_s, "peak_rss_mb": resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024}, f)
    os.replace(out + ".part", out)

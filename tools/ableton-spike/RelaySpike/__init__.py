"""Relay spike: a read-only Live remote script. Newline-delimited JSON over TCP on 127.0.0.1:39200.

Requests {"id":1,"op":"..."} are queued by the socket thread and answered on Live's own thread
(update_display), so the Live API is only touched from Live's thread. Not for release."""
import json
import queue
import socket
import threading

import Live
from _Framework.ControlSurface import ControlSurface

HOST, PORT = "127.0.0.1", 39200
MAX_LINE = 65536
DEFER = object()  # the op answers later, from a scheduled callback


def create_instance(c_instance):
    return RelaySpike(c_instance)


class RelaySpike(ControlSurface):
    def __init__(self, c_instance):
        super().__init__(c_instance)
        self._q = queue.Queue(maxsize=256)
        self._stop = False
        self._srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self._srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self._srv.bind((HOST, PORT))
        self._srv.listen(2)
        self._srv.settimeout(0.5)
        threading.Thread(target=self._accept, daemon=True).start()
        self.show_message("RelaySpike: listening on %s:%d" % (HOST, PORT))

    def disconnect(self):
        self._stop = True
        try:
            self._srv.close()
        except OSError:
            pass
        super().disconnect()

    def _accept(self):
        while not self._stop:
            try:
                conn, _ = self._srv.accept()
            except socket.timeout:
                continue
            except OSError:
                return
            threading.Thread(target=self._client, args=(conn,), daemon=True).start()

    def _client(self, conn):
        conn.settimeout(3.0)
        buf = b""
        try:
            while not self._stop:
                try:
                    chunk = conn.recv(4096)
                except socket.timeout:
                    continue
                if not chunk:
                    return
                buf += chunk
                if len(buf) > MAX_LINE and b"\n" not in buf:
                    return
                while b"\n" in buf:
                    line, buf = buf.split(b"\n", 1)
                    try:
                        req = json.loads(line.decode("utf-8"))
                    except ValueError:
                        conn.sendall(b'{"ok":false,"error":"bad json"}\n')
                        continue
                    done = threading.Event()
                    box = {}
                    try:
                        self._q.put_nowait((req, box, done))
                    except queue.Full:
                        conn.sendall(b'{"ok":false,"error":"busy"}\n')
                        continue
                    if not done.wait(3.0):
                        conn.sendall(b'{"ok":false,"error":"timeout"}\n')
                        continue
                    box["id"] = req.get("id")
                    conn.sendall((json.dumps(box) + "\n").encode("utf-8"))
        except OSError:
            pass
        finally:
            conn.close()

    def update_display(self):
        super().update_display()
        for _ in range(16):
            try:
                req, box, done = self._q.get_nowait()
            except queue.Empty:
                return
            try:
                data = self._run(req.get("op"), req.get("args") or {}, box, done)
                if data is DEFER:
                    continue
                box["ok"] = True
                box["data"] = data
            except Exception as e:  # noqa: BLE001 - spike
                box["ok"] = False
                box["error"] = "%s: %s" % (type(e).__name__, e)
            done.set()

    def _run(self, op, args, box, done):
        song = self.song()
        if op == "ping":
            return "pong"
        if op == "info":
            app = Live.Application.get_application()
            return {"live": "%d.%d.%d" % (app.get_major_version(), app.get_minor_version(), app.get_bugfix_version()),
                    "set": song.name, "path": song.file_path}
        if op == "song":
            return {"tempo": song.tempo, "is_playing": song.is_playing, "time": song.current_song_time,
                    "sig": [song.signature_numerator, song.signature_denominator], "loop": song.loop,
                    "metronome": song.metronome, "link": song.is_ableton_link_enabled,
                    "tracks": len(song.tracks), "returns": len(song.return_tracks), "scenes": len(song.scenes),
                    "cues": [[c.name, c.time] for c in song.cue_points]}
        if op == "tracks":
            out = []
            def opt(t, attr):
                try:  # Live raises RuntimeError (not AttributeError) for what a track kind lacks, e.g. master mute
                    return getattr(t, attr)
                except (RuntimeError, AttributeError):
                    return None

            for t in list(song.tracks) + list(song.return_tracks) + [song.master_track]:
                m = t.mixer_device
                out.append({"name": t.name, "mute": opt(t, "mute"), "solo": opt(t, "solo"),
                            "arm": bool(opt(t, "can_be_armed") and opt(t, "arm")),
                            "volume": m.volume.value, "pan": m.panning.value,
                            "meter": [t.output_meter_left, t.output_meter_right] if t.has_audio_output else None,
                            "devices": [d.name for d in t.devices]})
            return out
        if op == "scenes":
            return [{"name": s.name, "tempo": s.tempo if s.tempo_enabled else None} for s in song.scenes]
        if op == "snapshot":
            return {"song": self._run("song", {}, box, done), "tracks": self._run("tracks", {}, box, done),
                    "scenes": self._run("scenes", {}, box, done)}
        if op == "play":
            song.start_playing()
            return True
        if op == "stop":
            song.stop_playing()
            return True
        if op == "stop_all":
            song.stop_all_clips()
            return True
        if op == "set_tempo":
            bpm = float(args["bpm"])
            if not 20.0 <= bpm <= 999.0:
                raise ValueError("tempo out of range")
            song.tempo = bpm
            return song.tempo
        if op == "fire_scene":
            i = int(args["index"])
            if not 0 <= i < len(song.scenes):
                raise ValueError("no such scene")
            song.scenes[i].fire()
            return True
        if op == "set_mixer":
            tracks = list(song.tracks) + list(song.return_tracks) + [song.master_track]
            i = int(args["track"])
            if not 0 <= i < len(tracks):
                raise ValueError("no such track")
            t = tracks[i]
            if "volume" in args:
                t.mixer_device.volume.value = max(0.0, min(1.0, float(args["volume"])))
            if "pan" in args:
                t.mixer_device.panning.value = max(-1.0, min(1.0, float(args["pan"])))
            if "mute" in args:
                t.mute = bool(args["mute"])
            if "solo" in args:
                t.solo = bool(args["solo"])
            return True
        if op == "cues":
            return [[c.name, c.time] for c in sorted(song.cue_points, key=lambda c: c.time)]
        if op == "add_cue":
            # Live only offers a toggle at the playhead, and a playhead move lands a tick later (proved: toggling in
            # the same tick put the cue at the old position). So move now, toggle and name two ticks on, move back.
            t, name = float(args["time"]), str(args["name"])[:60]
            if any(abs(c.time - t) < 1e-6 for c in song.cue_points):
                raise ValueError("a cue already exists there")
            back = song.current_song_time
            song.current_song_time = t

            def finish():
                try:
                    song.set_or_delete_cue()
                    found = [c for c in song.cue_points if abs(c.time - t) < 1e-6]
                    song.current_song_time = back
                    if not found:
                        raise ValueError("cue not created")
                    found[0].name = name
                    box["ok"], box["data"] = True, [name, t]
                except Exception as e:  # noqa: BLE001 - spike
                    box["ok"], box["error"] = False, str(e)
                done.set()

            self.schedule_message(2, finish)
            return DEFER
        if op == "jump_to_cue":
            # A song has a Chorus more than once: the time, when sent, says which. An automation rule sends the name alone.
            t = args.get("time")
            for c in song.cue_points:
                if c.name == str(args["name"]) and (t is None or abs(c.time - float(t)) < 1e-6):
                    c.jump()
                    return True
            raise ValueError("no such cue")
        if op == "show_message":
            self.show_message(str(args.get("text", ""))[:120])
            return True
        raise ValueError("unknown op")

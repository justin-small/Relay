"""The script inside Live jumps to the marker at the time sent, so a second Chorus can be reached (the real script, with
stand-ins for the two modules only Live has)."""
import importlib.util
import sys
import types
from pathlib import Path

from _harness import check, done, eq

live = types.ModuleType("Live")
framework = types.ModuleType("_Framework")
surface = types.ModuleType("_Framework.ControlSurface")
surface.ControlSurface = type("ControlSurface", (), {})
sys.modules.update({"Live": live, "_Framework": framework, "_Framework.ControlSurface": surface})

path = Path(__file__).resolve().parent.parent / "tools" / "ableton-spike" / "RelaySpike" / "__init__.py"
spec = importlib.util.spec_from_file_location("relay_spike", path)
spike = importlib.util.module_from_spec(spec)
spec.loader.exec_module(spike)

jumped = []


class Cue:
    def __init__(self, name, time):
        self.name, self.time = name, time

    def jump(self):
        jumped.append(self.time)


class Script(spike.RelaySpike):
    def __init__(self):
        self.cue_points = [Cue("Chorus", 16.0), Cue("Verse", 32.0), Cue("Chorus", 64.0)]

    def song(self):
        return self


def jump(args):
    try:
        return Script()._run("jump_to_cue", args, {}, None)
    except ValueError as e:
        return str(e)


eq("the second Chorus is reached", (jump({"name": "Chorus", "time": 64.0}), jumped[-1:]), (True, [64.0]))
eq("a name alone takes the first", (jump({"name": "Chorus"}), jumped[-1:]), (True, [16.0]))
check("a marker that has moved is not jumped to", jump({"name": "Chorus", "time": 48.0}) == "no such cue" and len(jumped) == 2)
done()

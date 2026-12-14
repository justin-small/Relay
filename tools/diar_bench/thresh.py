"""A copy of a diarization GGUF with another speech threshold. `thresh.py <value> <source> <target>` (needs gguf)."""

import shutil
import sys

from gguf import GGUFReader

value, source, target = float(sys.argv[1]), sys.argv[2], sys.argv[3]
shutil.copyfile(source, target)
reader = GGUFReader(target, mode="r+")
for key in ("onset", "offset"):
    field = reader.fields[f"parakeet.diar.{key}_threshold"]
    field.parts[field.data[0]][0] = value

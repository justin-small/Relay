"""What tests/visual.py counts as a change (docs/visual-testing.md). The pages themselves are looked at by visual.py."""
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _harness import check, done, eq, section, skip, tmpdir  # noqa: E402

try:
    from PIL import Image
except ImportError:
    skip("pillow is not installed (tests/visual-requirements.txt)")
from _shots import ENOUGH, FAINT, compare, save  # noqa: E402

page = Image.new("RGB", (200, 100), (16, 17, 20))


def with_box(size: tuple[int, int], brighter: int) -> Image.Image:
    out = page.copy()
    out.paste((16 + brighter, 17, 20), (10, 10, 10 + size[0], 10 + size[1]))
    return out


with section("comparing two pictures"):
    check("the same picture matches", not compare(page, page.copy()))
    check("a shade fainter than the eye sees matches", not compare(page, with_box((50, 50), FAINT)))
    check("a stray dot matches", not compare(page, with_box((ENOUGH - 1, 1), 200)))
    found = compare(page, with_box((ENOUGH, 1), FAINT + 1))
    eq("a small real change is found and counted", (bool(found), found.pixels), (True, ENOUGH))
    eq("and painted red where it is", found.picture.getpixel((10, 10)), (214, 30, 30))
    check("nothing else is painted", found.picture.getpixel((100, 50)) != (214, 30, 30))
    check("a page of another height is a change", "200x100 to 200x101" in compare(page, Image.new("RGB", (200, 101))).reason)

with section("keeping a picture"):
    kept = Path(tmpdir()) / "a" / "page.webp"
    drawn = with_box((30, 30), 77)
    save(drawn, kept)
    eq("it is read back exactly", Image.open(kept).convert("RGB").tobytes(), drawn.tobytes())

done()

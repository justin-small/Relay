"""The desktop app's relay:// allow-list (#789) names every panel page and nothing else."""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from _harness import check, done, eq, section  # noqa: E402

from app.modules import discover  # noqa: E402

with section("the list matches the panel's pages"):
    rust = (ROOT / "desktop/src-tauri/src/deeplink.rs").read_text(encoding="utf-8")
    listed = re.findall(r'"([^"]+)"', re.search(r"const PAGES[^=]*= &\[(.*?)\];", rust, re.S).group(1))
    template = (ROOT / "app/templates/admin.html").read_text(encoding="utf-8")
    core = set(re.findall(r'class="page" id="page-[\w-]+" data-page="([\w-]+)"', template))
    modules = {p.id for m in discover().values() for p in m.admin_pages}
    check("core and module pages were found", len(core) > 10 and len(modules) > 10)
    eq("pages missing from deeplink.rs", sorted((core | modules) - set(listed)), [])
    eq("deeplink.rs entries with no page", sorted(set(listed) - (core | modules)), [])
    eq("no page is listed twice", len(listed), len(set(listed)))

done()

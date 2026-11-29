"""NDI (#294, ported to Rust in #658): the module lives in the Rust server (native/modules/ndi).

This is what is left of it here: the manifest, the permissions, the page, its scripts and styles (the Rust server draws /admin from these
files), and the settings and the switch kept as they are in config.json. The app starts nothing for it: finding sources, the receivers,
the viewer, multiviews, analysis, the router, test patterns, page outputs, the Bridge and the NDI sound on the audio bus are all the Rust
server's. Without that server NDI is off, and the page says so.
"""
from __future__ import annotations

from typing import Any

from .. import AdminPage, Health, Manifest, Module, Traffic
from ...users import Permission


class Ndi(Module):
    manifest = Manifest(
        id="ndi",
        name="NDI",
        summary="Finds NDI video sources on the network (cameras, converters, software) and shares one receiver per "
                "source with everything in Relay that uses NDI.",
        settings_key="ndi",
        section="Show",
        guide="/docs/ndi",
        version="1.0.0",
        traffic=(Traffic("ndi", "NDI discovery (multicast DNS) and video"),),
        uses=("blackmagic", "obs", "tally_arbiter"),     # their tally state gives the viewer its on-air border
    )
    defaults = {"servers": [], "mdns": True, "extra_ips": [], "groups": [], "interval": 15, "view_fps": 15,
                "view_quality": 60, "view_width": 1280, "view_max": 4, "view_bandwidth": "high", "tally": {}, "multiviews": [],
                "out_on": [], "out_size": "1280x720", "out_fps": 30, "router_outputs": [], "tests": [], "tests_on": [],
                "watch": {"on": False, "auto": True, "sources": [], "hold": 10, "schedule": "", "sound": True}, "bridge": [],
                "routes": [], "salvos": []}  # allow-shared: the Rust server migrates these into core routes
    admin_pages = (AdminPage(
        id="ndi", title="NDI", template="ndi.html",
        icon='<rect x="2" y="4" width="12" height="8" rx="1"/><path d="M5 7v2.5M5 7l2 2.5V7M10 7h1.5M10 9.5h1.5"/>'),)
    admin_scripts = ("ndi.js", "ndi-router.js", "ndi-analysis.js", "ndi-tests.js", "ndi-watch.js", "ndi-bridge.js")
    admin_styles = ("ndi.css",)
    route_prefixes = ("/api/admin/ndi", "/ndi")
    panel_prefixes = ("/ndi",)       # the viewer stays on the HTTPS operator port, behind ndi.view
    permissions = (
        Permission("ndi.view", "See the NDI sources found on the network", "NDI", "viewer"),
        Permission("ndi.manage", "Scan for NDI sources and set the extra addresses and groups to search",
                   "NDI", "admin"),
    )

    def clean(self, raw: Any) -> dict:
        """Kept as saved: the Rust server owns every key and limit, and cleans them when it reads them."""
        return raw if isinstance(raw, dict) else dict(self.defaults)

    def configured(self, settings: dict) -> bool:
        return False  # New: nobody had it before, so it starts off.

    def health(self) -> Health:
        return Health("warn", "NDI runs in the Rust server, which is not serving it")


MODULE = Ndi()

"""Read-only check of the Planning Center Check-Ins reads parent paging needs.

Reads planningcenter-test.env at the repo root and prints events, their rooms, and who is checked in.
Only people whose last name is --family are named; everyone else is counted. Sends GET requests only.

    python3 tools/check_checkins.py [--family Small] [--hours 12]
"""

import argparse
import base64
import http.client
import json
import pathlib
import sys
import urllib.parse
from datetime import datetime, timedelta, timezone

HOST = "api.planningcenteronline.com"
BASE = "/check-ins/v2"
ENV = pathlib.Path(__file__).resolve().parent.parent / "planningcenter-test.env"


def auth_header():
    pairs = (line.split("=", 1) for line in ENV.read_text().splitlines() if "=" in line and not line.startswith("#"))
    values = {k.strip(): v.strip() for k, v in pairs}
    if not values.get("PCO_APP_ID") or not values.get("PCO_SECRET"):
        sys.exit(f"Put PCO_APP_ID and PCO_SECRET in {ENV}")
    return "Basic " + base64.b64encode(f"{values['PCO_APP_ID']}:{values['PCO_SECRET']}".encode()).decode()


def get_all(auth, path, params=()):
    """Every page of a list, as (rows, included)."""
    rows, included = [], []
    while True:
        query = urllib.parse.urlencode([*params, ("per_page", 100), ("offset", len(rows))])
        connection = http.client.HTTPSConnection(HOST, timeout=20)
        try:
            headers = {"Authorization": auth, "X-PCO-API-Version": "2025-05-28", "User-Agent": "Relay"}
            connection.request("GET", f"{BASE}{path}?{query}", headers=headers)
            response = connection.getresponse()
            if response.status != 200:
                hint = {401: "the token was refused", 403: "the token's owner has no Check-Ins access"}.get(response.status, response.reason)
                sys.exit(f"GET {path}: {response.status}, {hint}")
            page = json.load(response)
        finally:
            connection.close()
        rows += page["data"]
        included += page.get("included", [])
        if len(page["data"]) < 100:
            return rows, included


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--family", default="Small", help="last name to show in full")
    parser.add_argument("--hours", type=int, default=12, help="how far back to look for check-ins")
    args = parser.parse_args()
    auth = auth_header()

    events, _ = get_all(auth, "/events", [("filter", "not_archived")])
    print(f"Events: {len(events)}")
    for event in events:
        print(f"  [{event['id']}] {event['attributes']['name']}")
        rooms, _ = get_all(auth, f"/events/{event['id']}/locations")
        for room in rooms:
            print(f"      room [{room['id']}] {room['attributes']['name']} ({room['attributes'].get('kind')})")

    since = (datetime.now(timezone.utc) - timedelta(hours=args.hours)).strftime("%Y-%m-%dT%H:%M:%SZ")
    checkins, included = get_all(auth, "/check_ins", [("where[created_at][gte]", since), ("include", "locations,event")])
    names = {(item["type"], item["id"]): item["attributes"].get("name") for item in included}
    shown = [c for c in checkins if (c["attributes"].get("last_name") or "").casefold() == args.family.casefold()]
    print(f"\nCheck-ins in the last {args.hours} hours: {len(checkins)}, of them {args.family}: {len(shown)}")
    for checkin in shown:
        a, links = checkin["attributes"], checkin.get("relationships", {})
        event = (links.get("event", {}).get("data") or {}).get("id")
        rooms = [names.get(("Location", r["id"]), r["id"]) for r in links.get("locations", {}).get("data") or []]
        print(
            f"  {a.get('first_name')} {a.get('last_name')}: code {a.get('security_code')}, "
            f"room {', '.join(rooms) or 'none'}, event {names.get(('Event', event), event)}, "
            f"{a.get('kind')}, in {a.get('created_at')}, out {a.get('checked_out_at') or 'no'}"
        )


if __name__ == "__main__":
    main()

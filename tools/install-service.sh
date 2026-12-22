#!/usr/bin/env bash
# Run Relay as a system service on a headless Linux machine (a small server, a Raspberry Pi in a rack).
# No desktop session. Supported: Debian 12/13, Ubuntu 24.04+, Raspberry Pi OS (64-bit).
#
#   sudo tools/install-service.sh                 install (or repair) and start
#   sudo tools/install-service.sh update          copy this release over the installed one, restart
#   sudo tools/install-service.sh uninstall       remove the service and program; keep the state folder
#   sudo tools/install-service.sh uninstall --purge   ...and delete /var/lib/relay and the relay user
#   sudo tools/install-service.sh reset-owner <username>   lockout recovery
#   sudo tools/install-service.sh setup-code      show the pending one-time setup code
#
# Run it from an unpacked server archive (Relay-server-<version>-linux-<arch>.tar.gz on the releases page), or
# from a checkout after "cargo build --release -p relay-server" in native/.
# Options for install/update: --no-apt
# Logs: journalctl -u relay        State: /var/lib/relay        Program: /opt/relay
set -euo pipefail

SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_DIR=/opt/relay
STATE_DIR=/var/lib/relay
UNIT=/etc/systemd/system/relay.service
SVC_USER=relay
# The files beside the program; the server's templates and static files are copied from app/.
SHIP=(app blocklist.txt config.example.json)

say()  { printf '  %s\n' "$*"; }
die()  { printf '\n  %s\n\n' "$*" >&2; exit 1; }

need_root() { [ "$(id -u)" -eq 0 ] || die "Run this with sudo: sudo $0 ${CMD:-}"; }

find_binary() {
  local cand
  for cand in "$SRC/relay-server" "$SRC/native/target/release/relay-server"; do
    [ -f "$cand" ] && { echo "$cand"; return; }
  done
  return 1
}

install_packages() {
  [ "$NO_APT" = 1 ] && return
  command -v apt-get >/dev/null 2>&1 || { say "No apt: install the ALSA library (libasound2) and CA certificates yourself."; return; }
  say "Installing system packages (libasound2, ca-certificates)"
  # A new machine may have no package lists yet. A failure here (offline) still lets an install from cached lists work.
  apt-get update >/dev/null 2>&1 || say "Couldn't refresh the package lists; going on with the ones here."
  # Debian 13 and Ubuntu 24.04 call it libasound2t64.
  local alsa=libasound2
  apt-cache show libasound2t64 >/dev/null 2>&1 && alsa=libasound2t64
  DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "$alsa" ca-certificates >/dev/null
}

make_user() {
  if ! id "$SVC_USER" >/dev/null 2>&1; then
    say "Creating the unprivileged user '$SVC_USER'"
    useradd --system --home-dir "$STATE_DIR" --no-create-home --shell /usr/sbin/nologin --user-group "$SVC_USER"
  fi
  # audio: the sound card. dialout: serial ports.
  local group
  for group in audio dialout; do
    getent group "$group" >/dev/null || groupadd --system "$group"
    id -nG "$SVC_USER" | tr ' ' '\n' | grep -qx "$group" || usermod -aG "$group" "$SVC_USER"
  done
  install -d -m 0700 -o "$SVC_USER" -g "$SVC_USER" "$STATE_DIR"
}

copy_program() {
  local binary item folder
  binary="$(find_binary)" || die "No relay-server here. Download the server archive for this machine from the releases page
  and run this from inside it (or, from a checkout: cd native && cargo build --release -p relay-server)."
  for item in "${SHIP[@]}"; do
    [ -e "$SRC/$item" ] || die "$SRC/$item is missing: run this from a complete Relay archive or checkout."
  done
  install -d -m 0755 "$APP_DIR"
  # What an earlier, Python version of Relay installed here.
  rm -rf "${APP_DIR:?}/venv" "${APP_DIR:?}/tools" "${APP_DIR:?}/run.py" "${APP_DIR:?}/requirements.txt"
  rm -rf "${APP_DIR:?}/app"
  (cd "$SRC/app" && for folder in templates static modules/*/templates modules/*/static; do
    [ -d "$folder" ] || continue
    mkdir -p "$APP_DIR/app/$(dirname "$folder")"
    cp -R "$folder" "$APP_DIR/app/$folder"
  done)
  cp "$SRC/blocklist.txt" "$SRC/config.example.json" "$APP_DIR/"
  # Moved into place, so a running service keeps its old file until it restarts.
  # The program being replaced is kept, so a bad update can be undone by hand.
  [ -f "$APP_DIR/relay-server" ] && cp -p "$APP_DIR/relay-server" "$APP_DIR/relay-server.previous"
  install -m 0755 "$binary" "$APP_DIR/relay-server.new"
  mv -f "$APP_DIR/relay-server.new" "$APP_DIR/relay-server"
  chown -R root:root "$APP_DIR"
  chmod -R go-w "$APP_DIR"
}

fetch_cloudflared() {
  # For the Remote access module (#50). A server archive carries a pinned, checksum-checked cloudflared; from a
  # checkout it is fetched now, because Relay never downloads anything while it runs. Without it Relay still works.
  install -d -m 0755 "$APP_DIR/bin"
  if [ -f "$SRC/bin/cloudflared" ]; then
    install -m 0755 "$SRC/bin/cloudflared" "$APP_DIR/bin/cloudflared"
  elif command -v python3 >/dev/null 2>&1 && [ -f "$SRC/tools/fetch_cloudflared.py" ]; then
    say "Fetching cloudflared for Remote access"
    python3 "$SRC/tools/fetch_cloudflared.py" --dest "$APP_DIR/bin" >/dev/null \
      || say "Couldn't fetch cloudflared: Relay works, but Remote access won't until you run 'sudo $0 update'."
  else
    say "No cloudflared here: Relay works, but Remote access won't."
  fi
  chown -R root:root "$APP_DIR/bin"
}

write_unit() {
  install -m 0644 "$SRC/tools/relay.service" "$UNIT"
  systemctl daemon-reload
}

wait_for_code() {
  # The service writes the code to the state folder as soon as it starts, while no account exists.
  for _ in $(seq 1 40); do
    [ -s "$STATE_DIR/setup-code" ] && return 0
    sleep 0.5
  done
  return 1
}

fingerprint() {
  runuser -u "$SVC_USER" -- env RELAY_HOME="$STATE_DIR" "$APP_DIR/relay-server" --fingerprint 2>/dev/null | tail -1 || true
}

# The port a start-up line names ("Operator panel -> https://... port 443"), from this start of the service.
port_of() {
  journalctl -u relay -o cat --no-pager _SYSTEMD_INVOCATION_ID="$(systemctl show -p InvocationID --value relay)" 2>/dev/null \
    | sed -n "s/.*$1 *-> .* port \([0-9][0-9]*\).*/\1/p" | tail -1
}

# /healthz on the viewer port, with no curl needed.
healthy() {
  timeout 3 bash -c 'exec 3<>"/dev/tcp/127.0.0.1/$1" && printf "GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n" >&3 && head -1 <&3 | grep -q " 200"' \
    _ "$1" 2>/dev/null
}

wait_until_up() {
  local port
  for _ in $(seq 1 60); do
    port="$(port_of 'Viewer pages')"
    if [ -n "$port" ] && systemctl is-active --quiet relay && healthy "$port"; then
      return 0
    fi
    sleep 0.5
  done
  return 1
}

report() {
  local host ip fp code port
  if ! wait_until_up; then
    journalctl -u relay -n 30 --no-pager >&2 || true
    die "Relay did not come up. Its last log lines are above; more with: journalctl -u relay"
  fi
  host="$(hostname -f 2>/dev/null || hostname)"
  ip="$(hostname -I 2>/dev/null | awk '{print $1}')"
  fp="$(fingerprint)"
  port="$(port_of 'Operator panel')"
  [ "$port" = 443 ] && port=""
  echo
  say "Relay is running as the 'relay' service and starts at boot."
  say "Open the operator panel from another device:  https://${ip:-$host}${port:+:$port}/admin"
  [ -n "$fp" ] && say "The certificate is self-signed. Its SHA-256 fingerprint is: $fp"
  if wait_for_code; then
    code="$(cat "$STATE_DIR/setup-code")"
    echo
    say "One-time setup code (creates the first Owner; stops working once they exist):"
    say "    $code"
    say "Show it again with: sudo $0 setup-code   (or: journalctl -u relay | grep -A1 'setup code')"
  else
    echo
    say "No setup code is pending: an Owner already exists. If you are locked out: sudo $0 reset-owner <username>"
  fi
  echo
  say "Logs: journalctl -u relay -f      Check: systemd-analyze security relay"
}

do_install() {
  need_root
  [ -d /run/systemd/system ] || die "This machine is not running systemd."
  install_packages
  make_user
  copy_program
  fetch_cloudflared
  write_unit
  systemctl enable relay >/dev/null 2>&1
  systemctl restart relay
  report
}

do_uninstall() {
  need_root
  systemctl disable --now relay >/dev/null 2>&1 || true
  rm -f "$UNIT"
  systemctl daemon-reload
  rm -rf "$APP_DIR"
  if [ "$PURGE" = 1 ]; then
    rm -rf "$STATE_DIR"
    id "$SVC_USER" >/dev/null 2>&1 && userdel "$SVC_USER" 2>/dev/null || true
    say "Relay, its settings and its accounts are removed."
  else
    say "Relay is removed. Its settings and accounts are kept in $STATE_DIR (add --purge to delete them)."
  fi
}

do_reset_owner() {
  need_root
  [ -n "${1:-}" ] || die "Usage: sudo $0 reset-owner <username>"
  [ -x "$APP_DIR/relay-server" ] || die "Relay is not installed."
  # Stop first so the running service and this command never write the database together.
  systemctl stop relay
  runuser -u "$SVC_USER" -- env RELAY_HOME="$STATE_DIR" "$APP_DIR/relay-server" --reset-owner "$1" || {
    systemctl start relay; exit 1; }
  systemctl start relay
}

do_setup_code() {
  need_root
  [ -s "$STATE_DIR/setup-code" ] && { say "Setup code: $(cat "$STATE_DIR/setup-code")"; return; }
  say "No setup code is pending: an Owner already exists (sudo $0 reset-owner <username> if you are locked out)."
}

CMD=install; NO_APT=0; PURGE=0; REST=()
while [ $# -gt 0 ]; do
  case "$1" in
    install|update|uninstall|reset-owner|setup-code) CMD="$1" ;;
    --no-apt) NO_APT=1 ;;
    --purge) PURGE=1 ;;
    -h|--help) sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) die "Unknown option $1 (see --help)." ;;
    *) REST+=("$1") ;;
  esac
  shift
done

case "$CMD" in
  install|update) do_install ;;
  uninstall)      do_uninstall ;;
  reset-owner)    do_reset_owner "${REST[0]:-}" ;;
  setup-code)     do_setup_code ;;
esac

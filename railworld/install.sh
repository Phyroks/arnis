#!/bin/sh
# Installs the world generator service of Railworld Studio on a Linux server with systemd:
#
#   curl -fsSL https://raw.githubusercontent.com/Phyroks/arnis/rail-network-generator/railworld/install.sh | sudo sh
#
# What it does: installs Java 21 if there is none, fetches railworld and railgen from the release railworld-latest,
# keeps its jobs and worlds in /var/lib/railworld (owned by a user railworld of its own), and runs it as the systemd
# service railworld on port 7878 with a token. At the end it prints the address and the token to enter in the app.
# Run it again to update; the token and the worlds stay.
#
# Settings, given before the command (`curl ... | sudo RAILWORLD_PORT=8080 sh`):
#   RAILWORLD_TOKEN     the token (default: kept from an earlier install, else made new)
#   RAILWORLD_PORT      the port (default 7878)
#   RAILWORLD_PARALLEL  how many worlds are built at a time (default: 1 per 16 GB of memory)
#   RAILWORLD_REPO      where the release comes from (default Phyroks/arnis)
#   RAILWORLD_TARBALL   a railworld-linux-<arch>.tar.gz on this machine instead of the release (offline installs)
#
# The same as arguments, which sudo passes on where it drops variables:
#   curl -fsSL .../install.sh | sudo sh -s -- --token <token> --port 7878 --parallel 2
set -eu

while [ $# -gt 0 ]; do
  case "$1" in
    --token) RAILWORLD_TOKEN=$2; shift 2 ;;
    --port) RAILWORLD_PORT=$2; shift 2 ;;
    --parallel) RAILWORLD_PARALLEL=$2; shift 2 ;;
    --repo) RAILWORLD_REPO=$2; shift 2 ;;
    --tarball) RAILWORLD_TARBALL=$2; shift 2 ;;
    *) printf 'railworld: unbekannte Option %s\n' "$1" >&2; exit 1 ;;
  esac
done

REPO=${RAILWORLD_REPO:-Phyroks/arnis}
PORT=${RAILWORLD_PORT:-7878}
PREFIX=/opt/railworld
DATA=/var/lib/railworld
CONF=/etc/railworld

say() { printf '\033[1;31m==>\033[0m %s\n' "$*"; }
die() { printf '\033[1;31mrailworld:\033[0m %s\n' "$*" >&2; exit 1; }

[ "$(id -u)" = 0 ] || die "bitte als root ausführen (mit sudo)"
[ "$(uname -s)" = Linux ] || die "das Script ist für Linux; sonst den Dienst der App oder Docker nehmen"
command -v systemctl >/dev/null 2>&1 || die "systemd fehlt; ohne systemd bitte Docker nehmen"
case "$(uname -m)" in
  x86_64 | amd64) ARCH=x86_64 ;;
  aarch64 | arm64) ARCH=aarch64 ;;
  *) die "für $(uname -m) gibt es keinen Build" ;;
esac
command -v curl >/dev/null 2>&1 || die "curl fehlt"

# Java 21: the distribution's, else Eclipse Temurin into $PREFIX/java.
java_ok() { "$1" -version 2>&1 | grep -Eq 'version "(2[1-9]|[3-9][0-9])'; }
JAVA=""
for candidate in "$PREFIX/java/bin/java" "$(command -v java 2>/dev/null || true)"; do
  if [ -n "$candidate" ] && [ -x "$candidate" ] && java_ok "$candidate"; then JAVA=$candidate; break; fi
done
if [ -z "$JAVA" ]; then
  say "installiere Java 21"
  if command -v apt-get >/dev/null 2>&1; then
    apt-get update -q && apt-get install -yq openjdk-21-jre-headless >/dev/null 2>&1 || true
  elif command -v dnf >/dev/null 2>&1; then
    dnf install -yq java-21-openjdk-headless >/dev/null 2>&1 || true
  fi
  for candidate in $(command -v java 2>/dev/null || true) /usr/lib/jvm/*21*/bin/java; do
    if [ -x "$candidate" ] && java_ok "$candidate"; then JAVA=$candidate; break; fi
  done
fi
if [ -z "$JAVA" ]; then
  say "lade Java 21 (Eclipse Temurin)"
  mkdir -p "$PREFIX/java"
  curl -fsSL "https://api.adoptium.net/v3/binary/latest/21/ga/linux/$( [ $ARCH = x86_64 ] && echo x64 || echo aarch64 )/jre/hotspot/normal/eclipse" \
    | tar -xz -C "$PREFIX/java" --strip-components=1
  JAVA=$PREFIX/java/bin/java
  java_ok "$JAVA" || die "Java 21 ließ sich nicht installieren"
fi

mkdir -p "$PREFIX"
if [ -n "${RAILWORLD_TARBALL:-}" ]; then
  say "railworld aus $RAILWORLD_TARBALL"
  tar -xzf "$RAILWORLD_TARBALL" -C "$PREFIX"
else
  say "lade railworld für $ARCH aus $REPO"
  curl -fsSL "https://github.com/$REPO/releases/download/railworld-latest/railworld-linux-$ARCH.tar.gz" | tar -xz -C "$PREFIX"
fi
chmod 755 "$PREFIX/railworld" "$PREFIX/railgen"

id railworld >/dev/null 2>&1 || useradd --system --home-dir "$DATA" --shell /usr/sbin/nologin railworld
mkdir -p "$DATA/mods" "$CONF"
chown -R railworld:railworld "$DATA"

# The token: given, else the earlier one, else a new one.
TOKEN=${RAILWORLD_TOKEN:-}
if [ -z "$TOKEN" ] && [ -s "$CONF/env" ]; then
  TOKEN=$(sed -n 's/^RAILWORLD_TOKEN=//p' "$CONF/env")
fi
[ -n "$TOKEN" ] || TOKEN=$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')
umask 077
printf 'RAILWORLD_TOKEN=%s\n' "$TOKEN" > "$CONF/env"
umask 022

MEMORY_GB=$(awk '/MemTotal/ { printf "%d", $2 / 1048576 }' /proc/meminfo)
PARALLEL=${RAILWORLD_PARALLEL:-$(( MEMORY_GB / 16 > 1 ? MEMORY_GB / 16 : 1 ))}

cat > /etc/systemd/system/railworld.service <<EOF
[Unit]
Description=railworld: rail network worlds for Railworld Studio
After=network-online.target
Wants=network-online.target

[Service]
User=railworld
EnvironmentFile=$CONF/env
ExecStart=$PREFIX/railworld serve --root $DATA --mods $DATA/mods --railgen $PREFIX/railgen --java $JAVA --listen 0.0.0.0:$PORT --parallel $PARALLEL
Restart=on-failure
RestartSec=5
# Stopping cancels the running jobs; their Minecraft servers need up to a minute to save and stop.
TimeoutStopSec=120
KillMode=control-group

[Install]
WantedBy=multi-user.target
EOF
systemctl daemon-reload
systemctl enable railworld >/dev/null 2>&1
systemctl restart railworld

# Up? It answers its health check within a few seconds.
for _ in 1 2 3 4 5 6 7 8 9 10; do
  if curl -fsS -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:$PORT/health" >/dev/null 2>&1; then UP=1; break; fi
  sleep 1
done
[ "${UP:-0}" = 1 ] || die "der Dienst startet nicht; siehe: journalctl -u railworld"

# The address the app reaches it at: the one of the default route, the way out of this machine.
IP=$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{ for (i = 1; i < NF; i++) if ($i == "src") print $(i + 1) }' | head -1)
[ -n "$IP" ] || IP=$(hostname -I 2>/dev/null | awk '{ print $1 }')

say "railworld läuft: $PARALLEL Welt(en) gleichzeitig, Java $("$JAVA" -version 2>&1 | head -1 | cut -d'"' -f2)"
echo
echo "  In Railworld Studio unter Einstellungen > Server hinzufügen eintragen:"
echo
echo "    Adresse:  http://${IP:-<Adresse dieses Servers>}:$PORT"
echo "    Token:    $TOKEN"
echo
echo "  Port $PORT muss von deinem Rechner aus erreichbar sein (Firewall, z. B. ufw allow $PORT/tcp)."
echo "  Über http geht der Token unverschlüsselt: im Internet den Dienst hinter HTTPS stellen (z. B. Caddy)."
echo "  Logs: journalctl -u railworld -f    Update: denselben Befehl noch einmal ausführen."

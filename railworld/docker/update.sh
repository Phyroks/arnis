#!/bin/sh
# Updates a railworld container to the newest image, with the settings it runs with now (port, volume, token, jobs at
# a time) read from it, so nothing has to be typed again:
#
#   curl -fsSL https://raw.githubusercontent.com/Phyroks/railworld/main/railworld/docker/update.sh | sh
#   curl -fsSL .../update.sh | sh -s -- <container name>      (default: railworld)
#
# Jobs running in it are cancelled; worlds and finished jobs stay in its volume.
set -eu
NAME=${1:-railworld}
IMAGE=ghcr.io/phyroks/railworld:latest

say() { printf '\033[1;31m==>\033[0m %s\n' "$*"; }
die() { printf '\033[1;31mrailworld:\033[0m %s\n' "$*" >&2; exit 1; }

command -v docker >/dev/null 2>&1 || die "docker fehlt"
docker inspect "$NAME" >/dev/null 2>&1 || die "kein Container namens $NAME (Name als Argument angeben)"

# What it runs with now.
PORT=$(docker inspect "$NAME" --format '{{range $p, $b := .HostConfig.PortBindings}}{{if eq $p "7878/tcp"}}{{range $b}}{{.HostIp}}:{{.HostPort}}{{end}}{{end}}{{end}}' | sed 's/^://')
VOLUME=$(docker inspect "$NAME" --format '{{range .Mounts}}{{if eq .Destination "/data"}}{{if .Name}}{{.Name}}{{else}}{{.Source}}{{end}}{{end}}{{end}}')
RESTART=$(docker inspect "$NAME" --format '{{.HostConfig.RestartPolicy.Name}}')
ENVFILE=$(mktemp)
trap 'rm -f "$ENVFILE"' EXIT
docker inspect "$NAME" --format '{{range .Config.Env}}{{println .}}{{end}}' | grep -E '^RAILWORLD_' > "$ENVFILE" || true
[ -n "$PORT" ] || die "$NAME gibt den Port 7878 nicht nach außen frei"
[ -n "$VOLUME" ] || die "$NAME hat kein Volume unter /data: seine Welten gingen verloren"

say "lade das neue Image"
docker pull -q "$IMAGE" >/dev/null
say "lege $NAME neu an (Port $PORT, Volume $VOLUME)"
docker rm -f "$NAME" >/dev/null
docker run -d --name "$NAME" --restart "${RESTART:-unless-stopped}" -p "$PORT:7878" --env-file "$ENVFILE" -v "$VOLUME:/data" "$IMAGE" >/dev/null
sleep 3
docker ps --filter "name=^/$NAME$" --format '{{.Names}}: {{.Status}}'
say "fertig: die App zeigt den neuen Stand beim nächsten Abruf"

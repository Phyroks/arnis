#!/bin/sh
# Starts the service on all addresses with a token: the one given in RAILWORLD_TOKEN, else one made on the first
# start and kept in the volume.
set -e
mkdir -p /data/mods
if [ -z "$RAILWORLD_TOKEN" ]; then
  if [ ! -s /data/token ]; then
    head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n' > /data/token
  fi
  RAILWORLD_TOKEN=$(cat /data/token)
fi
export RAILWORLD_TOKEN
echo "railworld: in Railworld Studio unter Einstellungen > Server hinzufügen eintragen:"
echo "railworld:   Adresse  http://<Adresse dieses Servers>:<Port, den docker -p freigibt>"
echo "railworld:   Token    $RAILWORLD_TOKEN"
exec railworld serve --root /data --mods /data/mods --railgen /usr/local/bin/railgen --java java \
  --listen 0.0.0.0:7878 --parallel "${RAILWORLD_PARALLEL:-1}"

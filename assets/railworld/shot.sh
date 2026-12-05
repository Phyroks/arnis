#!/bin/sh
# Renders a page of this folder to a PNG with headless Chrome, at twice the size for sharpness:
#   sh shot.sh banner.html banner.png [width height]
cd "$(dirname "$0")"
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless=new --disable-gpu --hide-scrollbars \
  --force-device-scale-factor=2 --window-size="${3:-1280},${4:-400}" --virtual-time-budget=4000 \
  --allow-file-access-from-files --screenshot="$PWD/$2" "file://$PWD/$1" 2>/dev/null

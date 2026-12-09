#!/bin/sh
# Copy the official Immich v3.4.2 web bundle into this directory.
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
image=ghcr.io/immich-app/immich-server:v3.4.2
cid=$(docker create "$image")
docker cp "$cid:/build/www/." "$root/"
docker rm "$cid" >/dev/null
echo "web bundle copied to $root"

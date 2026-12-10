#!/usr/bin/env bash
# Build a Debian package from a compiled lightbox-server binary.
# Usage: build-deb.sh <version> <binary> [output-dir]
set -euo pipefail

version="${1:?version, without a leading v}"
binary="${2:?path to lightbox-server}"
outdir="${3:-dist}"
root="$(cd "$(dirname "$0")" && pwd)"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

mkdir -p \
    "$stage/DEBIAN" \
    "$stage/usr/bin" \
    "$stage/lib/systemd/system" \
    "$stage/usr/share/lightbox"

install -m 755 "$binary" "$stage/usr/bin/lightbox-server"
install -m 644 "$root/lightbox.service" "$stage/lib/systemd/system/lightbox.service"
install -m 644 "$root/lightbox.env" "$stage/usr/share/lightbox/lightbox.env"
install -m 755 "$root/postinst" "$stage/DEBIAN/postinst"
install -m 755 "$root/prerm" "$stage/DEBIAN/prerm"
install -m 755 "$root/postrm" "$stage/DEBIAN/postrm"

cat >"$stage/DEBIAN/control" <<EOF
Package: lightbox
Version: ${version}
Section: net
Priority: optional
Architecture: amd64
Maintainer: Lightbox contributors <JaredScar@users.noreply.github.com>
Homepage: https://github.com/JaredScar/Lightbox
Depends: ffmpeg, libimage-exiftool-perl, adduser, ca-certificates
Recommends: libvips-tools
Description: Immich v3.4.2 compatible server
 AGPL Rust server that speaks the Immich v3.4.2 HTTP API.
 Not affiliated with the Immich project.
 Postgres, the library folder, and the machine-learning container stay outside this package.
EOF

mkdir -p "$outdir"
out="$outdir/lightbox_${version}_amd64.deb"
dpkg-deb --root-owner-group --build "$stage" "$out"
echo "wrote $out"

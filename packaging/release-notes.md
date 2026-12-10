Installers for the Lightbox server at __TAG__.

Lightbox speaks the Immich v3.4.2 HTTP API. It is not an Immich release and it is not affiliated with the Immich project.

- `Lightbox-Setup-*-windows-x64.exe` installs the Windows server binary, a library folder under `C:\ProgramData\Lightbox`, and a `.env` beside the executable when one is not already there.
- `lightbox_*_amd64.deb` installs the binary, a `lightbox` system user, `/etc/lightbox.env`, and a systemd unit that is not enabled.
- `lightbox-*-linux-x64.tar.gz` is the Linux binary on its own.

The Windows installer does not include Postgres, ffmpeg, exiftool, or vips. The Debian package depends on ffmpeg and exiftool. Edit the installed env file before starting the server. `SHA256SUMS` lists every file in this release.

No official Immich client was logged in against this build.

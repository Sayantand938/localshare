# localshare

Fast file sharing between devices on the same Wi-Fi / LAN, from the command line.

- **Computer ↔ computer**: direct TCP transfer, BLAKE3-verified.
- **Computer ↔ phone**: no app needed on the phone — scan a QR code and download/upload in the browser.

## Install

Download the archive for your platform from the [latest release](https://github.com/Sayantand938/localshare/releases/latest), extract it, and put `localshare` (`localshare.exe` on Windows) somewhere on your `PATH`.

| Platform | Archive |
|---|---|
| Linux x86_64 | `x86_64-unknown-linux-musl.tar.gz` |
| Linux ARM64 | `aarch64-unknown-linux-musl.tar.gz` |
| Windows | `x86_64-pc-windows-msvc.zip` |
| macOS Apple Silicon | `aarch64-apple-darwin.tar.gz` |
| macOS Intel | `x86_64-apple-darwin.tar.gz` |

macOS may block the unsigned binary on first run; allow it with `xattr -d com.apple.quarantine localshare`.

Or build from source: `cargo install --git https://github.com/Sayantand938/localshare localshare`

## Usage

```sh
# Computer -> computer (localshare on both)
localshare receive -o ~/Downloads             # on the receiver
localshare send ./video.mp4 --to 192.168.0.50 # on the sender

# Computer -> phone: scan the QR code, tap to download
localshare share ./video.mp4 photo.jpg

# Phone -> computer: scan the QR code, choose files to upload
localshare share --receive -o ~/Downloads
```

`localshare guide` prints the full reference (also meant for scripts and AI agents).

## Network notes

- Both devices must be on the same network; guest/public Wi-Fi often blocks device-to-device traffic.
- The listening device's firewall must allow TCP **53317** (`receive`) and **53318** (`share`), e.g.
  `sudo ufw allow from 192.168.0.0/24 to any port 53318 proto tcp`.
- Traffic is not encrypted; share mode is protected only by the random token in its URL.

## License

MIT

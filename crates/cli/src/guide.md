# localshare — usage guide for scripts and AI agents

localshare sends files between devices on the same local network (Wi-Fi/LAN).
There are two ways to transfer:

1. **Direct** (`send` / `receive`): localshare runs on BOTH devices. Fastest. One file per run.
2. **Browser** (`share`): localshare runs on ONE device only. The other device (usually a
   phone) opens a URL in its web browser to download and/or upload files.

## Choosing a command

| Goal | Command |
|---|---|
| Computer → computer, both have localshare | receiver: `localshare receive -o DIR`; sender: `localshare send FILE --to RECEIVER_IP` |
| This computer → phone / device without localshare | `localshare share FILE...` then open the printed URL on the phone |
| Phone / device without localshare → this computer | `localshare share --receive -o DIR` then open the printed URL on the phone |
| Both directions with a phone | `localshare share FILE... --receive -o DIR` |

## Behaviour that matters when automating

### `receive`
- Blocks until exactly ONE file arrives, then exits 0. Run it again for the next file.
- Start it BEFORE the sender runs `send`, or `send` fails with "connection refused".
- stdout: `Waiting for a file on port <PORT>...` then `Saved <PATH>` on success.
- An existing file with the same name in the output directory is OVERWRITTEN.

### `send`
- Exits 0 only after the receiver has verified the BLAKE3 hash of the data.
- `--to` takes an IP (`192.168.1.20`, default port 53317 is added) or `IP:PORT`.
  Hostnames are not accepted, and there is no automatic device discovery yet:
  you must know the receiver's IP (e.g. from `ip -4 addr` on the receiver).
- Only regular files; directories are not supported yet (archive them first, e.g. `tar`).

### `share`
- Runs until interrupted. Start it in the BACKGROUND and stop it with SIGINT
  (`kill -INT <pid>`, equivalent to Ctrl+C); it then prints `Stopped sharing.` and exits 0.
- Pass `--no-qr` to omit the terminal QR code when output is read by a program.
- The URL is printed on a line of the form:
  `Scan with your phone, or open: http://<LAN_IP>:<PORT>/<TOKEN>`
  Extract it with e.g. `grep -o 'http://[^ ]*'`. The random TOKEN is the only access
  control; the URL changes on every run.
- Events are printed to stdout as they happen, one per line:
  - `↓ <IP> is downloading <NAME>`
  - `↑ Received <PATH> (<SIZE>) from <IP>`
  - stderr: `✗ Upload of <NAME> from <IP> failed: <ERROR>`
- Uploaded files never overwrite: a duplicate name is saved as `name (1).ext`, `name (2).ext`, ...
- HTTP endpoints (for programmatic use, e.g. `curl`), all relative to the printed URL:
  - `GET  <URL>` — HTML page
  - `GET  <URL>/files/<INDEX>` — download the INDEX-th shared file (0-based, in argument order)
  - `PUT  <URL>/upload?name=<URL-ENCODED NAME>` — raw request body is the file (needs `--receive`)
    e.g. `curl -T photo.jpg "<URL>/upload?name=photo.jpg"`

### General
- Exit code 0 = success, non-zero = failure; the error message is on stderr as `Error: ...`.
- Progress bars are drawn on stderr only when it is a terminal.
- Both devices must be on the same network. Guest/public Wi-Fi often blocks device-to-device
  traffic ("client isolation"), which shows up as timeouts.
- Incoming ports must be allowed by the firewall of the device that listens:
  TCP 53317 for `receive`, TCP 53318 for `share` (override with `--port`).
  Example (ufw): `sudo ufw allow from 192.168.0.0/24 to any port 53318 proto tcp`
- Traffic is not encrypted. Do not use on untrusted networks for sensitive files.

## Examples

```sh
# Laptop -> PC (both have localshare)
pc$     localshare receive -o ~/Downloads
laptop$ localshare send ./report.pdf --to 192.168.0.50

# Laptop -> phone, scripted: start in background, read URL, stop later
localshare share ./video.mp4 --no-qr > /tmp/share.log 2>&1 &
pid=$!; sleep 1; grep -o 'http://[^ ]*' /tmp/share.log
# ... give the URL to the user, wait for "↓ ... is downloading" in the log ...
kill -INT "$pid"

# Phone -> laptop
localshare share --receive -o ~/Downloads --no-qr
```

## Command reference

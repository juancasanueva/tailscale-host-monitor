<h1><img src="docs/icon.png" alt="Tailscale Host Monitor icon" width="128" height="128" align="middle"> Tailscale Host Monitor</h1>

A native macOS app for watching the machines on your [Tailscale](https://tailscale.com) tailnet.
It is a normal app with a window and a Dock icon, not a menu-bar panel.
It finds machines through your local Tailscale client and reads live health data from Linux
hosts over one read-only SSH command. Nothing is installed on the hosts.

Built in Rust with [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui), the UI framework from the Zed editor.

![Tailscale Host Monitor: Host view with an embedded SSH terminal tab (privacy mode on)](docs/screenshot.png)

## Features

- **Host**: a per-host dashboard that starts with a list of alerts you can act on. Then
  gauges for CPU, memory, swap, and disks, sparklines for CPU and network history, storage
  pools, workloads, failed systemd units, OS and kernel, CPU temperature, uptime, and SSH
  round-trip time.
- **Fleet**: a table of every monitored host, sortable by your own order, alerts, CPU,
  memory, or the fullest disk. Click a row to open it in Host, or open SSH from the row.
- **Nodes**: the tailnet machine list. Search by hostname, DNS name, IP, OS, or tag. Filter
  by `All`, `Selected`, `Online`, `Linux`, or `Other`. Turn monitoring on or off for each
  machine. A `SELF` badge marks this Mac, and saved hosts that are no longer on the tailnet
  can be removed.
- **About**: Tailscale status and version, fleet counts, refresh interval settings, the
  config file path, and the shortcut list.
- **Tailscale data**: whether the connection is direct or uses a DERP relay, exit node,
  tunnel traffic, tags, and key expiry. Key expiry shows a warning within 14 days and turns
  red once the key has expired.
- **Host data** over one SSH command: load, uptime, CPU % (from the change in `/proc/stat`
  between reads), memory and swap, network rates, OS and kernel, CPU temperature, and
  failed systemd units.
- **Storage**: `df` runs with a timeout so a stuck mount can't freeze it. Btrfs subvolumes
  and ZFS datasets are grouped into one card that shows the fullest member. Pseudo
  filesystems are hidden.
- **Workloads**: Docker, Podman, KVM/libvirt (system and session), Proxmox `qm` VMs, and
  Proxmox `pct` LXCs. A stopped Proxmox guest shows as a quiet `idle`, not an alert.
- **Health rules**:
  - CPU is judged by `load5 / cpuCount`: warning at `0.7`, critical at `1.0`.
  - Memory: warning at 75 %, critical at 85 %.
  - Disks: warning at 70 %, critical at 80 %.
  - CPU temperature: warning at 85 °C.
  - Failed systemd units, SSH errors, and missing or offline Tailscale nodes also raise
    alerts.
- **Mutes**: mute a whole host or a single alert. A muted card still shows its real numbers;
  it just doesn't count as an alert. In `config.json`, an entry ending in `*` (for example
  `container-docker-*`) mutes every alert whose id starts with that prefix. A bare `*` is
  ignored, so a disk-full alert can't be hidden by accident.
- **Privacy mode** (`P`): hides hostnames, IPs, DNS names, mount paths, workload names,
  unit names, and remote error text, so screenshots are safe to share.
- **Partial telemetry**: if a slow command times out on the host, the app keeps the data it
  did get and labels the snapshot "Partial telemetry" ("workloads may be incomplete")
  instead of discarding it. A single partial snapshot is shown as information; two in a
  row raise a warning, so a briefly slow Docker daemon does not flood you with
  notifications.
- **Notifications**: macOS notifications when a host becomes unhealthy, can't be reached, or
  recovers.
- **Refresh intervals**: the selected host every 30 s, the tailnet every 5 min, and every
  monitored host every 5 min. All three can be changed in About or in `config.json`.

## Requirements

- macOS 13 Ventura or later.
- Tailscale, either the Mac app or the CLI. The app looks for the CLI in this order:
  `TAILSCALE_BIN`, then `/Applications/Tailscale.app/Contents/MacOS/Tailscale`, then
  `tailscale` on `PATH`, then the Homebrew locations (`/opt/homebrew/bin`,
  `/usr/local/bin`).
- Passwordless, key-based SSH from this Mac to each Linux host you monitor. The app runs
  `ssh -o BatchMode=yes`, so it never prompts for a password or passphrase. Use an SSH agent
  or an unencrypted key, and add any needed `User`/`HostName` entries to `~/.ssh/config`.
  The app also passes `ConnectTimeout=8`, `ServerAliveInterval=10`, and
  `ServerAliveCountMax=3` on the command line. Command-line options take precedence over
  `~/.ssh/config`, so these settings can't be changed there.
- To build: Rust **1.100 or newer** and the Xcode command-line tools (`strip`, `codesign`,
  `swift`, `sips`, `iconutil`).

## Install

With [Homebrew](https://brew.sh), on an Apple silicon Mac:

```sh
brew install --cask juancasanueva/tap/tailscale-host-monitor
```

Or download `Tailscale-Host-Monitor-<version>-macos-arm64.zip` from the
[latest release](https://github.com/juancasanueva/tailscale-host-monitor/releases/latest),
unzip it and drag **Tailscale Host Monitor.app** into Applications. Releases from 1.1.1 on
are signed with a Developer ID and notarized by Apple, so they open without Gatekeeper
warnings.

## Build from source

```sh
make bundle   # release build → "dist/Tailscale Host Monitor.app"
make run      # build the bundle, then open it
```

Copy `dist/Tailscale Host Monitor.app` to `/Applications` to install it.

A local `make bundle` is signed ad hoc, which means it has a local signature but no
Developer ID. When you copy it to another Mac, Gatekeeper may block it the first time.
Right-click the app, choose **Open**, then confirm.

| Target | What it does |
|---|---|
| `make build` | Debug build of the workspace |
| `make test` | `cargo test --workspace` |
| `make lint` | `cargo clippy --workspace --all-targets -- -D warnings` |
| `make bundle` | Release build. Strips the binary with `strip -x`, builds the `.app`, and signs it ad hoc |
| `make release` | Signs `bundle` with a Developer ID and the hardened runtime, notarizes and staples it, and writes `dist/Tailscale-Host-Monitor-<version>-macos-arm64.zip` plus its SHA-256. Needs `ASC_KEY_PATH`, `ASC_KEY_ID` and `ASC_ISSUER_ID` (an App Store Connect API key); `SIGN_IDENTITY` overrides the signing identity |
| `make run` | Runs `bundle`, then opens the app |
| `make icon` | Rebuilds `packaging/AppIcon.icns` from `scripts/make-icon.swift` |
| `make clean` | `cargo clean` and deletes `dist/` |

Set `CARGO=/path/to/cargo` if `cargo` isn't on your `PATH`.
`SKIP_BUILD=1 scripts/bundle.sh` rebuilds the bundle from an existing `target/release/thm-app`.

The release profile keeps `strip = false` because `rust-objcopy` in Rust 1.100 doesn't work
on macOS. The bundle script strips the binary with the system `strip` instead.

The first build (debug or release) downloads the official prebuilt libghostty-vt
XCFramework (`ghostty-vt-1.0.1.xcframework.zip`) from `release.files.ghostty.org` and checks
it against the sha256 pinned in the `ghostty-vt-sys` crate; no Zig toolchain is needed.
To build offline, download that zip once and set `GHOSTTY_RELEASE_DIR` to the directory
that holds it.

## Usage

1. Open the app. It reads your tailnet from the local Tailscale client.
2. In **Nodes**, turn on monitoring for the machines you want to watch. Linux machines
   report full health data. Other machines show only Tailscale status.
3. Use **Host** for one machine and **Fleet** for all of them. The SSH and btop buttons
   open a terminal tab in a pane below the main area. Each session gets its own tab; drag
   the divider to resize the pane, and close a tab to end its session. Closing the last tab
   hides the pane. The terminal is built on libghostty-vt, Ghostty's terminal emulator.

### Keyboard shortcuts

| Key | Action |
|---|---|
| `1` – `9` | Select monitored host |
| `←` / `→` | Previous / next view |
| `r` | Refresh selected host (`⌘R` works even while typing) |
| `R` | Refresh every host |
| `T` | Open SSH in a terminal tab |
| `B` | Run btop › htop › top in a terminal tab |
| `P` | Toggle privacy mask |
| `/` | Search nodes |
| `E` | Open config.json |
| `Esc` | Back to Host |
| `⌘W` | Close the focused terminal tab |

While a text field has focus, single-letter shortcuts type into the field. `Esc` leaves the
field. While a terminal tab has focus, every key except `⌘` shortcuts goes to the terminal.
Typed text, Option characters, dead keys and input methods go through macOS text input, so
any keyboard layout works. Click the page above it to use the single-letter shortcuts again.

## Configuration

The config file is `~/.config/TailscaleHostMonitor/config.json`. Versions up to 1.0.1 kept it in
`~/Library/Application Support/TailscaleHostMonitor/`; on first launch the app moves an existing
file there to the new location (it never overwrites a config already in `~/.config`).
`$XDG_CONFIG_HOME` is not used, because apps opened from Finder don't see shell variables.
The app writes it safely (it never leaves a half-written file) and picks up changes you make
in an editor while it's running. Press `E` to open it.

```json
{
  "version": 1,
  "monitoredHosts": ["web-1", "nas"],
  "activeHost": "web-1",
  "mutedHosts": ["lab-box"],
  "mutedWarnings": {
    "nas": ["disk-/mnt/backup", "container-docker-*"],
    "__tailnet__": ["tailnet-error"]
  },
  "hostScanSecs": 30,
  "tailnetScanSecs": 300,
  "allHostsScanSecs": 300,
  "privacyMode": false
}
```

| Key | Meaning |
|---|---|
| `version` | Must be `1`. Any other value resets the config to defaults. |
| `monitoredHosts` | SSH targets in your Fleet order. Must be an array, or the config resets to defaults. |
| `activeHost` | The host shown in Host. If it isn't in `monitoredHosts`, the first entry is used. |
| `mutedHosts` | Hosts whose alerts are all muted. Their numbers stay visible. |
| `mutedWarnings` | Host → list of muted alert ids or `prefix*` patterns. `__tailnet__` holds tailnet-wide mutes (`tailnet-error`). |
| `hostScanSecs` | Refresh interval for the selected host: 10 – 3600 s (default 30). |
| `tailnetScanSecs` | Tailnet scan interval: 30 – 3600 s (default 300). |
| `allHostsScanSecs` | Refresh interval for all hosts: 60 – 86400 s (default 300). |
| `privacyMode` | Whether privacy mode is on at launch. |

The app is lenient when reading this file. Values outside a range are clamped to the
nearest limit, and a malformed optional field falls back to its default.

Alert ids include `cpu`, `mem`, `net`, `uptime`, `systemd-failed`, `ssh-error`,
`no-telemetry`, `partial-telemetry`, `not-on-tailnet`, `tailscale-key-expiry`,
`disk-<mount>`, and `container-<runtime>-<name>`. Older `container-<name>` mutes from the
original plugin still apply to Docker containers.

### Cache

The last snapshot of each host is saved to `~/Library/Caches/TailscaleHostMonitor/snapshots.json`,
so the window has data right away at launch. The file is written safely, 500 ms after the
last change, with mode `0600` (only you can read it).

## Security

- **Read-only, one SSH command.** Each refresh runs one fixed shell script on the host
  (it is built into the app as `crates/thm-core/src/remote_script.sh`). The script only
  reads `/proc`, `/sys`, `df`, and the container/VM CLIs. Each slow command inside it has
  its own timeout. The script is always run with POSIX `sh -c`, so it behaves the same
  whether the remote login shell is bash, dash, or zsh.
- **Nothing is installed or changed on the hosts.** No agent, no files, no services.
- **Output size is capped.** SSH output is limited to 1 MiB and Tailscale JSON to 4 MiB.
  Lists are limited to 256 workloads, 64 disks, 16 failed units, and 512 tailnet nodes. A
  host that times out has its SSH process killed.
- **Host names can't be read as SSH options.** The app runs
  `ssh -o BatchMode=yes -o ConnectTimeout=8 -o ServerAliveInterval=10 -o ServerAliveCountMax=3 -- <host>`.
  The `--` ends the option list, so a host name from the tailnet or the config is always
  treated as a host.
- **No SSH process outlives the app.** Each fetch is limited to 15 s. When you quit, the app
  kills any `ssh` still running and starts no new ones. The keepalive (`ServerAliveInterval=10`,
  `ServerAliveCountMax=3`) makes an `ssh` left behind by a crash exit within about 30 s once
  the host stops answering. Because these options are passed on the command line, they take
  precedence over `~/.ssh/config` and can't be overridden there. Terminal tabs
  run `ssh -t -- <host>` directly on a local pseudo-terminal, with no shell in between.
  Closing a tab kills its `ssh`; quitting closes the pseudo-terminals, which hangs up the
  rest.
  Notification text passed to AppleScript is an argument, never pasted into the script text.
- The app uses your own SSH keys, agent, and `~/.ssh/config`. It never stores or asks for
  credentials.

## `thm-probe` (developer CLI)

`thm-probe` uses the same collectors as the app and prints JSON:

```sh
cargo run -p thm-core --bin thm-probe -- tailnet            # discover tailnet nodes
cargo run -p thm-core --bin thm-probe -- status --host web-1 # one host snapshot
cargo run -p thm-core --bin thm-probe -- status --host web-1 --compact
```

`--host` is required for `status` and not allowed for `tailnet`.

## Architecture

| Crate | Role |
|---|---|
| `crates/thm-core` | Plain Rust with no UI and full test coverage. Covers Tailscale discovery and parsing, the remote script, the SSH command runner (timeouts, process-group kill, output caps), output parsers, health rules and summaries, CPU and network rates, sparkline history, config, mutes, and the snapshot cache. |
| `crates/thm-ui` | Widgets built by hand on GPUI 0.2.2: theme, Lucide icons, buttons, tooltips, switch, progress, skeleton, tabs, scroll area, toasts, splitter, and a text input. |
| `crates/thm-app` | The GPUI window app: shell (sidebar, toolbar, views), app state, refresh scheduler, keyboard shortcuts, privacy mode, the embedded terminal pane (libghostty-vt), and macOS notifications. |

Packaging lives in `packaging/` (the Info.plist template and the app icon) and `scripts/`
(`bundle.sh`, `make-icon.sh`).

## Credits

- Ported from [omarchy-server-status](https://github.com/nixfred/omarchy-server-status) by
  **nixfred** (Fred Nix and contributors), MIT License. The SSH collector that needs no
  agent is based on the core by **Ryu**. The UI, health rules, and mute rules follow that
  project.
- UI built with [GPUI](https://github.com/zed-industries/zed) 0.2.2 by Zed Industries (Apache-2.0) and [Lucide](https://lucide.dev) icons (ISC).
- See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

This project is not affiliated with or endorsed by Tailscale Inc. "Tailscale" is a trademark
of Tailscale Inc.

## License

[MIT](LICENSE) © 2026 Juan Casanueva

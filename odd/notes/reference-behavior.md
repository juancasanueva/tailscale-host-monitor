# Reference behavior (from Panel.qml / ui/*.qml of nixfred/omarchy-server-status)

Line refs are `Panel.qml:` unless another file is named. Extracted by explorer, 2026-12-11.

## 1. Thresholds (`levelFor(f, warn, fail)`, `>=` comparisons, non-finite → "unknown", :990)
- CPU: `load5 / cpuCount` (0 if cpuCount=0), warn 0.7, fail 1.0 (:1063-1068). Live CPU % is displayed, never judged.
- Memory: `(total - available) / total`, warn 0.75, fail 0.85 (:1071). Swap shown in text only.
- Disk (per filesystem): `used / total`, warn 0.7, fail 0.8; row id `disk-<mount>` (:1078-1089).
- Failed systemd units > 0 → warn, id `systemd-failed` (:1110-1120).
- Network and uptime: always pass. Temperature: display only; `cpuTempC >= 85` colours text warn (:2857). Container restarts: display only.
- Tailscale rows (:1124-1161): offline → fail (`tailscale-status`); relay (DERP) link → warn (`tailscale-link`); key expiry (:768-778): `keyExpired` or `ceil(days) <= 0` → fail, days ≤ 14 → warn (`tailscale-key`); no matching device → `not-on-tailnet` fail.
- `containerState` (:1163-1180), first match wins: oomKilled → fail; running+unhealthy → fail; running+starting → "running"; running → pass; restarting → fail; paused → warn; (pve|lxc)+exited → "idle"; exited|dead → warn; else unknown.
- Container warning id: `container-<runtime|docker>-<name>` (:725).

## Host roll-up `summaryFor` (:1300-1337)
1. Host muted → pass.
2. No device → fail if the tailnet scanned cleanly (no error), else unknown (muting `not-on-tailnet` → pass).
3. Offline → fail.
4. Key fail → fail; key warn → worst = warn.
5. Not Linux (`!supportsMetrics`) → return worst.
6. SSH error (fetch failed or `snap.error`) → fail.
7. No snapshot → unknown.
8. Else first fail among host rows/containers wins, any warn → warn. Every step skips muted ids.

- Indicator returns "pass" until the startup sweep completes (:1531).
- Fleet worst (:1515): fail > warn > unknown > pass; tailnet error → unknown; no hosts → unknown.
- Notifications on state transition (:1776-1809), skipped before sweep finished or without a previous snapshot:
  → fail "Server alert"; pass→warn "Server warning"; fail/warn→pass "Server recovered"; →unknown "Server unreachable". Dedupe on `host|state|body`.

## 2. Rates and history
- Live CPU (:997-1008): `1 - Δidle/Δtotal` vs previous snapshot; null if Δtotal ≤ 0, Δidle < 0, or Δidle > Δtotal; fallback `min(1, load5/cores)`.
- Net rates: `(rx - prev.rx) / elapsed` where elapsed is the `generatedAt` difference; sample kept only if both rx and tx rates ≥ 0.
- History: 24 samples per series (cpu, mem, rx, tx); seeded with one sample from the cache.

## 3. Config
- Selection file `{version:1, monitoredHosts:[..], activeHost, mutedHosts:[..], mutedWarnings:{host:[ids]}}`. version ≠ 1 or monitoredHosts not array → defaults. File watched/re-read on change.
- Mute matching (:606-639): exact id; legacy `container-<name>` matches `container-docker-<name>`; trailing `*` = prefix pattern; bare `*` ignored. Tailnet-wide mute: pseudo-host `__tailnet__`, id `tailnet-error`. Toggling never records an id already covered by a pattern.
- Snapshot cache `{version:1, savedAt, snapshots:{host:snap}}`, written 500 ms debounced, chmod 600.

## 4. Views
- Fleet sort modes (FleetView.qml:17): Order, Alerts, CPU, RAM, Disk. Alerts: fail<warn<unknown<pass then name. CPU/RAM/Disk: descending cpuFrac/memFrac/diskFrac, tie name.
- Fleet columns: HOST, LINK · RTT, CPU, MEMORY, MAX DISK, WORKLOADS, ACTIONS. SELF and MUTED chips on rows.
- Per-host summary: cpuFrac = live CPU else load/core; disk = worst disk; workloads split containers vs VMs (kvm/pve); unmuted alert count.
- Nodes filters (NodesView.qml): All; Selected (monitored); Online; Linux (supportsMetrics); Other (!supportsMetrics). Search: case-insensitive substring over name, hostName, dnsName, kind, os, relay, ips, tags. `/` focuses search.

## 5. Terminal
- SSH: `ssh -t -- <host> [cmd]`, only for online hosts. btop: cmd `btop || htop || top`, requires supportsMetrics. (macOS port: Terminal.app via osascript.)

## 6. Cadence
- Selected host 30 s (custom 10–3600); tailnet 5 min (30–3600), also on start; all hosts 5 min (60–86400). Presets 15s, 30s, 1m, 5m, 15m, 30m, 1h, Custom.
- One SSH fetch at a time, deduplicated queue.
- Startup sweep after config + first tailnet scan: only online Linux monitored hosts, 2 s pacing; status text "Startup scan n/N".

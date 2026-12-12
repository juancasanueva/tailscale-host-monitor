# Tailscale Host Monitor — native macOS app (Rust + gpui-kit)

Port of the MIT-licensed Omarchy plugin `nixfred/omarchy-server-status` to a standalone macOS windowed app.
Branch `feat/app-v1`. Workspace: `crates/thm-core` (pure logic, tested) and `crates/thm-app` (gpui-kit UI).

## Specs

- **S1** — "I want to implement in Rust with GPUI https://gpui-kit.com/" → Rust, UI built with the `gpui-kit` crate (0.13.x).
- **S2** — "an app for MAcOS" → runs as a regular macOS app, bundled as `.app`.
- **S3** — "a clone of https://github.com/nixfred/omarchy-server-status" → reproduce the reference's capabilities (from its README):
  - **S3a** Tailscale discovery from local `tailscale status --json`: Direct vs DERP relay, exit node, tunnel traffic, tags, key-expiry warnings ("warns within 14 days, red when expired").
  - **S3b** Agentless host vitals over "one read-only SSH round trip" (`ssh -o BatchMode=yes -o ConnectTimeout=8 -- <host>`): load, uptime, CPU % from `/proc/stat` deltas, memory and swap, network rates, OS/kernel, CPU temperature, failed systemd units, SSH RTT.
  - **S3c** Storage pools: hang-safe `df`, btrfs subvolumes and ZFS datasets grouped into one card reporting the fullest member, pseudo filesystems filtered.
  - **S3d** Workloads: Docker, Podman, KVM/libvirt (system + session), Proxmox `qm` VMs and `pct` LXCs; stopped Proxmox guests are calm `idle`.
  - **S3e** Views: `Host` cockpit (gauges, sparklines, disks, workloads), `Fleet` matrix (sortable by custom order, alerts, CPU, memory, worst disk; click → Host; SSH), `Nodes` manager (search by hostname, DNS name, IP, OS, tag; filters `All`, `Selected`, `Online`, `Linux`, `Other`; `SELF` indicator; remove stale "not on tailnet" targets), `About` (daemon version, fleet counts, shortcut reference).
  - **S3f** Alerts judge `load5 / cpuCount` ("warn at `0.7`, critical at `1.0`"); per-host and per-item muting, prefix wildcards; cards keep real numbers when muted.
  - **S3g** Privacy mode (`P`) masks hostnames, IPs, DNS names, mount paths, workload names, unit names, remote errors.
  - **S3h** Shortcuts: `1`-`9` hosts, `Left`/`Right` tabs, `r` refresh selected, `R` refresh all, `T` SSH terminal, `B` btop/htop/top, `P` privacy, `/` node search, `E` open config, `Esc` back to Host.
  - **S3i** Cadences: selected host 30 s, tailnet 5 min, all-hosts sweep 5 min; bounded output (1 MiB SSH stdout, 4 MiB tailscale JSON, 256 workloads, 64 disks, 16 failed units, 512 nodes).
- **S4** — "But I want is as an app, not a menubar panel." → a normal titled window with Dock icon; no status-bar item.
- **S6** — Visual spec: artboard `design/tailscale-host-monitor/01-source-list.html` ("Source list (Mac sidebar + cockpit)"): persistent left sidebar of monitored hosts with status glyphs plus Fleet/Nodes/About navigation, toolbar (refresh, SSH, privacy), Host cockpit leading with an actionable alert list. Map its parts to gpui-kit components; do not copy the HTML.
- **S5** — "Its to manage Tailscale machines." → the tailnet node list drives which machines are monitored.

- **Notes** — detailed reference rules: `odd/notes/reference-behavior.md` (authoritative for S3e/S3f/S3i details); gpui-kit API: `odd/notes/gpui-kit-api.md`.

## Tasks

| ID | Specs | Route | Status | Commit |
|----|-------|-------|--------|--------|
| TD | S3e S4 S5 | worker (gentle-design) | done — chose 01 | b75be8a |
| T1 | S1 S2 S4 | worker | done | 82fd675 |
| T2 | S3a S5 S3i | worker | done | 1f1d708 |
| T3 | S3b S3c S3d S3i | worker | done | 1f1d708 |
| T3b | S3b S3i | worker | verifier: S3b unmet (B1) | 4e2dbf9 |
| T3c | S3b S3i | worker | done (verifier: S3b met, S3i met) | ac4e9d6 |
| T3d | S3b S3f | worker | done (verifier: S3b met, S3f met) | 8c6920e |
| T3e | S3b S3f S3i | worker | done (verifier: S3b, S3f, S3i met) | f93524c, 325985a |
| T4 | S3f S3b | worker | done | 2065a37 |
| T5 | S4 S3e S3i S6 | worker | done | d2ae0dc |
| T5b | S3b S3f S3i | worker | done (verifier: S3b, S3f, S3i met) | b511a62 |
| T5c | S3i S3b | worker + inline | done (verifier: S3b, S3i met) | e967703, HEAD |
| T6 | S6 S3e S5 | worker | done | d8b7add |
| T7 | S6 S3e S3f | worker | done | b45c797 |
| T8 | S6 S3e | worker | done | 500fb71 |
| T9 | S6 S3e S3g S3h | worker | done | e8cfb07 |
| T11 | S6 | worker | done | see L30 |
| T10 | S2 S4 | worker | done | 78ec5cc |

- TD — Three design directions in `design/tailscale-host-monitor/` (gentle-design); the chosen artboard drives T5–T9.
- T1 — Workspace scaffold; gpui-kit window opens (build proves toolchain).
- T2 — core: model types, `tailscale status --json` parsing, macOS CLI discovery (`/Applications/Tailscale.app/Contents/MacOS/Tailscale` fallback), bounded runner.
- T3 — core: remote script, SSH runner, section splitter, host/disk/net/sys/container parsers (port of `backend/collect.ts` + its tests).
- T3b — fix native-review advisories on the runner/collector: process-group kill, pipe-holder grace, keep partial vitals on timeout, per-probe `timeout 5`, per-stream overflow messages, untested paths and caps, thm-probe `--host` misuse.
- T3c — verifier B1 (keep partial output only after `@@NET@@`), W1 (second group kill), S1 (`timeout -k 2 5`), review R1-001 (private temp dirs), R1-002/S2 (no group kill after reap), R3-002/S3 (reap zombies), R3-003 (execute the probe timeout).
- T3d — partial-snapshot marker; plus review-3 advisories: shared bounded reaper (R3-002/R4-002), ps-failure fallback kill when the child was not yet reaped / log it (R3-001/R4-001), deterministic test of the skip path (R3-003); on the model (review R3-001/R4-001/R4-002, verifier W2), surfaced in health roll-up.
- T3e — remote script runs under any login shell (zsh no-match glob, dash `set -o pipefail` abort): execute it via `sh` explicitly.
- T3e also covers review lineage review-0deff28cd627718f advisories: busybox 143 status, reaper Err drop, non-blocking reaper fallback, behavioral tests for podman/virsh/qm/pct skip paths, partial-warn hysteresis (two consecutive partial snapshots).
- T4 — core: health rules and roll-up, CPU %/net rate derivation, sparkline history, config + mutes persistence.
- T5 — app: window, tab shell, app state, refresh scheduler, dark theme.
- T6 — app: Nodes tab.
- T7 — app: Host cockpit.
- T8 — app: Fleet tab.
- T9 — app: About tab, keyboard shortcuts, privacy mode, SSH terminal / btop launch, notifications.
- T11 — control heights match the artboard: `.btn` 28 px, `.btn.sm` 24 px, `.ib` icon buttons 28×28, `.pill` 24 px (gpui-kit `.small()` is 1.5 rem ≈ 19.5 px at the 13 px rem).
- T10 — `.app` bundle script, README, LICENSE, third-party notice for the MIT reference.

## Log

- **L1** (user, verbatim): "I want to implement in Rust with GPUI https://gpui-kit.com/ an app for MAcOS that is a clone of https://github.com/nixfred/omarchy-server-status. But I want is as an app, not a menubar panel. Its to manage Tailscale machines."
- **L2** (evidence): reference cloned locally; backend is `backend/{model,tailnet,collect}.ts`; UI is `Panel.qml` + `ui/*.qml`. `gpui-kit` 0.13.0 on crates.io. Tailscale 1.104 installed at `/Applications/Tailscale.app`, no `tailscale` on PATH. Prior gotchas (other gpui project): gpui needs `runtime_shaders` (no Metal toolchain); rust 1.100 `rust-objcopy` broken → release `strip = false`.
- **L3** (decision, defaults chosen without asking): SSH terminal opens in Terminal.app via `osascript`; config at `~/Library/Application Support/TailscaleHostMonitor/config.json`; snapshot cache `0600` in `~/Library/Caches/TailscaleHostMonitor/`; notifications via `osascript display notification`.
- **L4** (evidence): explorer extracted reference thresholds/roll-up/config/views/cadence into `odd/notes/reference-behavior.md` and gpui-kit 0.13 API into `odd/notes/gpui-kit-api.md`.
- **L5** (user, verbatim): "can we do the app design with gentle-design?" → added TD; UI tasks T5–T9 wait for the chosen direction.
- **L6** (evidence): T2+T3 committed 1f1d708 (62 tests, clippy clean, probe vs real tailnet: Running, 10 devices). Native review lineage review-d43905f771cd9fe4 approved and acknowledged; 11 advisory findings → T3b. Slice boundary: 559ef8e..1f1d708 is one review slice (~3.2k lines, port of reference + its tests).
- **L7** (evidence): T1 committed 82fd675: window opens (screenshot: tabs, Running, 10 devices · 4 online, SELF tag). Click/keys not exercised (gentle-screen needs Accessibility permission). API corrections appended to odd/notes/gpui-kit-api.md. Slice boundary: 82fd675 alone.
- **L8** (evidence): T3b committed 4e2dbf9 (thm-core suites green, clippy clean). Escalated risk item 4 (concurrency) → independent verifier launched. Native review lineage review-7a2ce1f91c1b4ea0 approved and acknowledged; 7 advisories (R1-001 predictable test temp dir, R1-002 group kill after reap, R3-001/R4-001 partial snapshot unmarked on timeout, R3-002 zombie after kill grace, R3-003 probe timeout untested by execution, R4-002 per-probe timeout swallowed) → T3c with verifier findings. Slice boundary: 4e2dbf9 alone.
- **L9** (design): `design/tailscale-host-monitor/` — 01-source-list, 02-pulse-cockpit, 03-fleet-inspector (TD alternatives; user chooses one to drive T5–T9). Checked: node --check OK, 20/20 headless interaction checks per artboard.
- **L10** (evidence): independent verifier on 4e2dbf9: S3b unmet — B1 timeout after HOST but before vitals returns zero vitals with empty error (regression vs 82fd675); S3i met with W1 (fork/killpg race leaves 12/100 orphans). 10/10 test runs green, no fd/thread leaks under 20-way stress. → T3c, T3d.
- **L11** (evidence): T4 committed 2065a37: health/rates/config aligned with Panel.qml (row ids `cpu`,`mem`,`net`,`tailscale-key-expiry`…; summaryFor mutes incl. ssh-error/no-telemetry/tailnet-error; notifications "Server alert · <host>", unreachable critical). 80 tests, clippy clean. Native assess: medium, not due. Known deviations: tz-less timestamps read as UTC; last_seen localized by UI; undeserializable cache entries dropped; cadences stored in config.json. Slice boundary: 2065a37 alone.
- **L12** (user, verbatim): "Implement the design artboard design/tailscale-host-monitor/01-source-list.html … Use the artboard as the visual spec: map its parts to the project's existing components and styles, and do not copy the artboard HTML verbatim." → chosen artboard 01-source-list; 02-pulse-cockpit and 03-fleet-inspector are alternatives. Handoff reported in_progress. Added S6; T5–T9 follow it.
- **L13** (evidence): T3c committed ac4e9d6 (thm-core green; runner 5×, W1 test 20× clean). Native review lineage review-a886e7113db8acae approved and acknowledged; 5 advisories (R3-001/R4-001 ps-failure leaves holders alive, R3-002/R4-002 unbounded reaper threads, R3-003 probabilistic test) → T3d. Verifier re-check launched. Slice boundary: ac4e9d6 alone.
- **L14** (evidence): verifier re-check on ac4e9d6: S3b met (B1 fixed, df-hang case too), S3i met (W1 0/100 leftovers, 20/20 test), 173 thm-core tests green, no fd/thread/process leaks. Suggestions only (reaper cap → T3d, ps cost, cosmetic 'Killed: 9'). Optional test `ssh_timeout_while_df_hangs_is_still_a_timeout` → T3d.
- **L15** (evidence): T3d committed 8c6920e; verifier: S3b met, S3f met, 189 tests, stress clean; pre-existing P1 (dash aborts on `set -o pipefail`) and P2 (zsh login shell aborts on unmatched hwmon glob) → T3e. Native review START for 8c6920e failed (untracked inventory changed while T5 wrote files) — rerun after T5 commit.
- **L16** (evidence): T5 committed d2ae0dc: shell matches artboard (sidebar glyph rows, badges, toolbar, privacy), keys exercised live (1,2,←,→,p,R,b,/,Esc), 22 tests, clippy clean. Gaps: toasts top-right vs bottom-centre, toolbar buttons ~24px vs 28px. Untested live: SSH fetch to an online Linux host (none online), notifications, window drag. View contract in crates/thm-app/src/views/mod.rs. T6–T9 launched in parallel on disjoint view files.
- **L17** (evidence): native review of 8c6920e alone (worktree, since HEAD had moved) lineage review-0deff28cd627718f approved and acknowledged; 7 advisories → T3e. T5 (d2ae0dc) assess: medium, not due. T6–T9 launched in parallel (one view file each); T3e running in linked worktree branch feat/t3e-shell-portability.
- **L18** (evidence): views committed — About e8cfb07, Fleet 500fb71, Nodes d8b7add, Host b45c797; integration ec0fcf1 (placeholder removed, clippy --all-targets clean, 54 app tests). Each worker compared its view with the artboard (headless Chrome) in normal and privacy mode; parent launched the integrated app and confirmed Nodes in privacy mode (host-NN, 100.x.x.x, SELF, DERP warn, filters with counts), then restored privacyMode=false. Remaining gaps: kit controls ~24 px vs 28 px (font_size 13), toasts top-right, dark switch thumb, DERP link not an alert (matches reference summaryFor). Untested live: telemetry from an online Linux host (none online), notifications. Design handoff reported implemented (no loopback URL: desktop app).
- **L19** (evidence): T3e reviewed alone in its worktree (be6db8a) — lineage review-b1197d57a351e693 approved and acknowledged; 5 advisories (R3-001 csh/tcsh/fish untested; R3-002 *_with not wired — fixed in 325985a; R3-003 shell tests skip silently; R3-004 weak no-glob check; R3-005 harness falls through to real docker/virsh). Cherry-picked as f93524c; app switched to *_with in 325985a (54 app tests, clippy clean). T10 committed 78ec5cc: `make bundle` → 22 MB ad-hoc signed `.app`, codesign verify OK, launches as Foreground app with bundle id. README updated for sh -c and partial hysteresis.
- **L20** (user, verbatim): "I have switched on some of my linux machines" → live check with a scratch HOME config monitoring the two online Linux hosts: beelink fetched over real SSH (Direct, ~350 ms RTT, 16 cores, load5/core 0.04, mem 14%, btrfs `/ +3` 20%, `/boot` 33%, no workloads, status OK, sidebar CPU/RAM summary, Fleet matrix with bars); macpro shows FAIL "SSH error" because `Host key verification failed` (its host key is not in known_hosts; BatchMode cannot prompt) — environmental, displayed correctly. Not yet seen live: workloads, sparklines over many samples, notifications.
- **L21** (evidence): verifier on be6db8a: S3b, S3f, S3i met — remote_command round-trips byte-exactly under zsh/dash/bash/ksh/sh; 24/24 login×inner-shell runs reach @@END@@; 211 tests; stress clean; legacy health fns identical to 6c82ba0. Pre-existing: csh/tcsh login shells unsupported; fish untested. Added its zsh round-trip regression test. T3e worktree and branch removed (content kept in f93524c).
- **L22** (evidence): verifier on app scheduler at 696e531 could not execute (scratch clone + job deleted); static read: Transition wiring correct; W1 config saves can land out of order; S: removed host still fetched once during sweep; orphan ssh on quit (no ServerAliveInterval); hosts wait 5 min if first tailnet scan failed. Parent ran the checks in the warm tree: cargo test --workspace all green (thm-core 212, thm-app 54), runner ×3 green, clippy --workspace --all-targets clean. Fixes → T5b.
- **L23** (evidence): T5b committed b511a62: serialized config saves (SaveState), can_fetch requires monitored, prune/Sweep::remove/dedupe, sweep re-run after tailnet recovery, process-group registry + kill_all_in_flight on quit, ssh ServerAlive 5×2. cargo test --workspace 278 passed, clippy clean; live smoke: fds flat at 40, ≤1 ssh at a time. Native review lineage review-8181f0f9b9c0417b approved and acknowledged; 7 advisories (save loop stuck busy on early return, Sweep::remove of in-flight target, register-after-spawn window, keepalive overrides ssh_config, can_fetch for non-monitored refresh, sweep reset after prune) → T5c with verifier findings.
- **L24** (evidence): verifier on b511a62 executed in main tree: 278 tests, runner ×3, clippy clean; live quit proof with a hanging fake ssh: Cmd-Q and window close both killed it within 2 s. Unverified: Dock quit via on_app_quit. Suggestions only. T5c launched (review advisories + verifier tests); R3-can-fetch-requires-monitored dismissed: every can_fetch caller is on monitored targets.
- **L25** (evidence): T5c committed e967703 (285 tests, clippy clean). Verifier: S3b, S3i met; live Cmd-Q and close button killed the in-flight fake ssh; app-menu Quit = same Quit action; Dock quit (on_app_quit) still unobserved live. Native review lineage review-428725efbe791c4c approved and acknowledged; advisories R3-001 (registry closed for good — correct: only called on irreversible quit), R3-002 + R3-003 (fixed inline: ErrorKind::Other, test proves pre-spawn refusal with a nonexistent program, RED observed), R3-004 (benign reload churn, accepted), R4-001 (sweep targets skipped during an outage wait for the all-hosts cadence — pre-existing behaviour, accepted). Verifier suggestion (spurious outage notification at quit) fixed inline: apply_snapshot ignores results once runner::is_quitting().
- **L26** (evidence): verifier on 7c096d9: S3b, S3i met; 285 tests, clippy clean; live Cmd-Q killed the in-flight fake ssh, no cache written from the killed result. Only a harmless in-memory tailnet_error at quit (suggestion). Feature complete on feat/app-v1; Dock quit (on_app_quit) not observable with the test tooling.
- **L27** (evidence): fresh independent verifier at f658f9b (source 7c096d9): S3b, S3f, S3i met — 285 tests, runner ×3 (test + lib), clippy clean; 70 s live run against the real hosts: fds flat 40–42, ≤1 ssh child, Cmd-Q left nothing; fake hanging ssh gone 0.055 s after Cmd-Q; static review of 696e531..7c096d9 found no deadlock, stuck flag, stale overwrite or reaped-pgid signal. Suggestions only (descendant holder after reap at quit; kill under lock). Added its regression test (removed in-flight host). Unverifiable with tooling: Dock quit.
- **L28** (evidence): verifier on c8e1001 (test-only): S3i met, 286 tests, clippy clean. Added its A2 assertions (sweep not completed, last_all_hosts unset); parent ran the mutation it could not: disabling the unmonitored guard in store_snapshot makes the test fail at state.rs:672, restored → passes.
- **L29** (user, verbatim): "Controls are about 24 px tall instead of 28." → T11 on branch fix/control-heights.
- **L30** (evidence): T11: ControlSize helpers (28 / 24 / 24 segment / 28×28 icon, search 32) at every Button; measured in the debug build vs the artboard: toolbar 19→28, sm/mute/seg 19→24, Fleet icons 26→28×28, search 36→32. 287 tests, clippy clean. Remaining: button label 11.4 px vs 12.5 px, icon gap 3 vs 6 px.

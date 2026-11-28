# Jevil Deck

**Your spare phone becomes a live window into your PC: not a grid of buttons, but a console that shows what your PC is doing and streams any screen or window, without draining the phone's battery.**

<p align="center"><a href="https://github.com/j4jevil/jevil-deck/releases/download/v1.0.0/jevil_deck_features.mp4"><img src="docs/media/demo.gif" width="100%" alt="Jevil Deck streaming a PC game and a code window to the phone"></a></p>

<p align="center"><b><a href="https://github.com/j4jevil/jevil-deck/releases/download/v1.0.0/jevil_deck_features.mp4">▶ Watch the 68-second feature video (with sound)</a></b> · <a href="https://github.com/j4jevil/jevil-deck/releases/download/v1.0.0/brag.mp4">20-second teaser</a></p>

Most "phone as a deck" apps give you shortcut buttons. Jevil Deck is a live console: one small Rust program on the PC
(`jevil_deck.exe`) and an Android app that shows your PC's state, controls it, and watches it, over your own Wi-Fi.

## What makes it different

**Stream the whole screen or one window, built to spare the battery.**
Pick a monitor or any single window and it appears on the phone. The PC captures with Windows Graphics Capture and sends
a frame **only when the picture actually changes**: a still code editor costs nothing, and no video stream keeps the
phone's radio and decoder busy. While a game or video is moving the cap is 25 fps; when nothing moves it drops to
10 fps. The viewer pauses itself when it is off-screen, and the PC drops a capture 3 seconds after the phone stops asking.
Each frame takes about 6.5 ms of PC time (capture, shrink on all cores, JPEG through Windows' built-in encoder),
and the hub used about 1.7% of total CPU while streaming. Slide the right edge to jump between windows.

**Live, not static.** Gauges, AI sessions, audio levels and processes update continuously. The deck notices what you
are doing (a call, a game, a video) and can switch to the right page by itself.

**Built for people who code with AI agents.** Quotas, live sessions with context and cost, the current step, and
tokens per hour for Claude Code and Codex, plus a `hook` command any other agent can call.

**Your phone becomes real PC hardware.** A trackpad with 3 and 4 finger Windows gestures, a keyboard, and a wireless
microphone with a jitter buffer that rides out Wi-Fi stalls.

**Private by design.** No cloud, no account, no telemetry. The phone pins the PC's own TLS certificate and every request
carries a pairing token; mic and trackpad packets are signed and replay-protected. See [docs/security.md](docs/security.md).

**Small and open.** One Rust exe, an APK built without Gradle, a panel you edit on the phone or in the browser, and
four themes. AGPL-3.0, so it stays open.

## All features

| | |
|---|---|
| **Stream your PC** | Watch the whole screen or a single window on the phone. Only changed frames are sent, capped at 25 fps while something moves and 10 fps otherwise, so it is light on the phone's battery. Slide the right edge to switch windows. |
| **Live system stats** | CPU, GPU, RAM, VRAM, network, disks, temperatures, fans and the top processes, at a glance. |
| **AI coding agents** | Quotas, live sessions with context and cost, and tokens per hour for Claude Code, Codex and any tool that calls `jevil_deck.exe hook`. |
| **Audio** | Per-app volume, output switching, mic controls and a media remote. The phone can also be a wireless PC microphone (with the free VB-Cable driver). |
| **Apps, processes, windows** | Launch apps, see what uses CPU and RAM, jump between windows. |
| **Trackpad and keyboard** | Tap, drag, scroll, pinch, and 3 and 4 finger Windows gestures. |
| **While you play** | GPU load, VRAM, power and temperature, with one-tap Save clip. |
| **Quick panel** | Swipe in from the left edge: mic, Watch PC, screen off, lock, and tiles you choose. |
| **Make it yours** | Pages, widgets, gestures and quick tiles are edited on the phone. Themes: Ember, Halo, Sketch and Paper. |

<p>
<img src="docs/media/theme_ember.jpg" width="49%" alt="Ember theme"> <img src="docs/media/theme_halo.jpg" width="49%" alt="Halo theme">
<img src="docs/media/theme_sketch.jpg" width="49%" alt="Sketch theme"> <img src="docs/media/theme_paper.jpg" width="49%" alt="Paper theme">
</p>

## Requirements

- Windows 10 or 11 (64-bit).
- An Android 11+ phone on the same private network (home Wi-Fi or the PC's own hotspot).
- Once, for pairing: USB or wireless debugging on the phone, [adb](https://developer.android.com/tools/releases/platform-tools) and [Node.js](https://nodejs.org) on the PC.

## Quick start

1. Download `jevil_deck_windows.zip` and `jevil_deck_console.apk` from the [latest release](https://github.com/j4jevil/jevil-deck/releases/latest) and check them against `sha256sums.txt`.
2. Unzip to a folder you keep, for example `%LOCALAPPDATA%\jevil_deck`.
3. In PowerShell in that folder: `tools\install_task.ps1` (starts it at logon), then, as administrator, `tools\firewall_rules.ps1`.
4. Install the APK on the phone: `adb install jevil_deck_console.apk`.
5. Pair once: `bash tools/pair_console.sh <adb serial> <PC LAN IP>`.

The full walk-through, with troubleshooting, is in [docs/setup.md](docs/setup.md). The browser editor is at http://127.0.0.1:8765 on the PC.

## Documentation

- [Setup](docs/setup.md): install, pair, firewall, troubleshooting
- [Building from source](docs/building.md)
- [Security model](docs/security.md): pairing, TLS, what is exposed on your network
- [Contributing](CONTRIBUTING.md) and [reporting a vulnerability](SECURITY.md)

## Licence and credit

Jevil Deck is copyright 2026 Jyoti Prakash Dutta ([j4jevil](https://github.com/j4jevil)) and is free software under the
[GNU AGPL-3.0-or-later](LICENSE) with additional attribution terms (section 7(b)): every copy and modified version must
keep the [notice](NOTICE) file and show "Jevil Deck by Jyoti Prakash Dutta (j4jevil)" with a link to this repository in
its About screen. Forks must not present themselves as the official Jevil Deck.

The panel began as a fork of an MIT-licensed project; its licence is kept in `panel/third_party_license.txt`.
Third-party product names (Steam, Discord, Claude, Codex, Spotify and others) are used only to describe compatibility.
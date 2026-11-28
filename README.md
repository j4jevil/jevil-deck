# Jevil Deck

**Turn a spare Android phone into a live control deck for your Windows PC.**

[![Jevil Deck feature video](docs/media/brag.jpg)](https://github.com/j4jevil/jevil-deck/releases/latest)

*Click the picture for the releases page; the 68-second feature video `jevil_deck_features.mp4` is attached to every release.*

Jevil Deck is two small programs: a Rust app that runs quietly on your PC (`jevil_deck.exe`), and an Android app
that shows a live, touch-first panel over your Wi-Fi. No cloud, no account, nothing leaves your network.

## Features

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

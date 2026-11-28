#!/usr/bin/env bash
# Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
# Gives the console app (over adb, once) this PC's LAN address, port, token and certificate from pairing.json
# (next to jevil_deck.exe: the release zip's root, or bin/ in a source checkout).
# Usage: pair_console.sh <adb serial> <pc lan ip>     adb is taken from PATH, or set ADB=/path/to/adb
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
adb="${ADB:-adb}"
pj="$here/pairing.json"; [ -f "$pj" ] || pj="$here/bin/pairing.json"
read -r token cert port < <(node -e "const p=require(process.argv[1]);console.log(p.token,p.cert,p.port)" "$pj")
"$adb" -s "$1" shell am start -n net.jevil.deck/.console_activity --es host "$2" --ei port "$port" --es token "$token" --es cert "$cert"

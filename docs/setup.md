# Setup

## 1. The PC app

1. Download `jevil_deck_windows.zip` from the [latest release](https://github.com/j4jevil/jevil-deck/releases/latest) and verify it:
   `Get-FileHash jevil_deck_windows.zip` must match the line in `sha256sums.txt`.
2. Unzip it to a folder you will keep (the app stores its settings and pairing keys next to the exe).
   The folder holds `jevil_deck.exe`, the panel in `www\` and the scripts in `tools\`.
3. Start it at logon, without a window: `powershell -ExecutionPolicy Bypass -File tools\install_task.ps1`.
4. Open http://127.0.0.1:8765 on the PC to see the panel and edit it in the browser.

On first start the app creates `pairing.json` (a TLS certificate and a random token) and `config.json` next to the exe.
**`pairing.json` is a secret**: anyone with it can control this PC from your network. Never share or commit it.

## 2. Firewall

The phone talks to the PC on your **private** network only. As administrator:

```powershell
powershell -ExecutionPolicy Bypass -File tools\firewall_rules.ps1
```

This allows TCP 8766 (the TLS API) and UDP 8767-8769 (discovery, phone mic, trackpad) for `jevil_deck.exe`, on the
Private profile only. Make sure your Wi-Fi is set to *Private* in Windows, not *Public*.

## 3. The phone app

1. On the phone, enable Developer options and USB debugging (or Wireless debugging).
2. `adb install jevil_deck_console.apk`
3. Pair it with this PC (needs Node.js): `bash tools/pair_console.sh <adb serial> <PC LAN IP>`
   - `adb devices` lists the serial; `ipconfig` shows the PC's IPv4 address.
   - If adb is not on PATH: `ADB=/path/to/adb bash tools/pair_console.sh ...`

The app opens straight into the panel. When the PC's address changes it finds it again by broadcast, and it only ever
trusts the certificate it was paired with.

## Optional extras

- **Wi-Fi stability** when the PC's single Wi-Fi card runs both your internet and a hotspot: `tools\wifi_tuning.ps1` (administrator).
- **AI agent tracking**: Claude Code and Codex are read from their local logs. Other tools can report with
  `jevil_deck.exe hook --tool <name> <start|busy|step|waiting|idle|end> [--session ... --title ...]`.
- **Phone as a PC microphone**: Windows has no built-in virtual microphone, so this needs the free
  [VB-Cable](https://vb-audio.com/Cable/) driver. Install it, then pick **CABLE Output** as the microphone in your call
  app (or as Windows' default). The deck streams the phone mic automatically while an app records from it.
  SteelSeries Sonar's Microphone works too, if you use Sonar.
- **Out of the box** the app changes no Windows audio settings: your default speakers and mic stay as they are.
  Only if SteelSeries Sonar is installed does it route Sonar's channels to a connected Bluetooth headset.

## Troubleshooting

| Problem | Fix |
|---|---|
| Phone shows "PC unreachable" | Same network? Wi-Fi set to Private? Firewall script run? Is `jevil_deck.exe` running (Task Manager)? |
| Pairing script fails on `pairing.json` | Start `jevil_deck.exe` once first; it creates the file next to itself. Run the script from the unzipped folder. |
| Watch PC shows nothing | Minimised windows cannot be captured by Windows; restore the window. |
| Panel changes do not appear | The phone reloads on save; pull to refresh, or restart the app. |

# Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
# Lets the phone reach jevil_deck on a private LAN: TCP 8766 (TLS API), UDP 8767 (discovery), UDP 8768 (phone mic)
# and UDP 8769 (trackpad). Run elevated.
# Expects jevil_deck.exe next to this script's folder (the layout of the release zip) unless -Exe is given.
param([string]$Exe = (Join-Path (Split-Path $PSScriptRoot -Parent) 'jevil_deck.exe'))
#Requires -RunAsAdministrator
Remove-NetFirewallRule -DisplayName 'Jevil Deck LAN', 'Jevil Deck discovery' -ErrorAction SilentlyContinue
New-NetFirewallRule -DisplayName 'Jevil Deck LAN' -Direction Inbound -Program $Exe -Protocol TCP -LocalPort 8766 -Profile Private -Action Allow | Out-Null
New-NetFirewallRule -DisplayName 'Jevil Deck discovery' -Direction Inbound -Program $Exe -Protocol UDP -LocalPort 8767-8769 -Profile Private -Action Allow | Out-Null
Get-NetFirewallRule -DisplayName 'Jevil Deck*' | Format-Table DisplayName, Enabled, Profile

# Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
# Keeps the PC's Wi-Fi radio always awake for the Jevil Deck hotspot (run elevated).
# Optional. When one Wi-Fi card is both the internet client and the hotspot, driver power saving and background
# roaming scans take the radio away for moments and the phone's mic packets drop. Property names vary by driver.
#Requires -RunAsAdministrator
param([string]$Nic = 'Wi-Fi')
$ErrorActionPreference = 'Stop'
$nic = $Nic
Set-NetAdapterAdvancedProperty -Name $nic -DisplayName 'Power Saving' -DisplayValue 'Disabled'
Set-NetAdapterAdvancedProperty -Name $nic -DisplayName 'Roaming Aggressiveness' -DisplayValue '1. Disabled'
# Power plan: Wireless Adapter Settings > Power Saving Mode = Maximum Performance (0), plugged in and on battery
$sub = '19cbb8fa-5279-450e-9fac-8a3d5fedd0c1'
$set = '12bbebe6-58d6-4636-95bb-3217ef867c1a'
powercfg /setacvalueindex SCHEME_CURRENT $sub $set 0
powercfg /setdcvalueindex SCHEME_CURRENT $sub $set 0
powercfg /setactive SCHEME_CURRENT
Get-NetAdapterAdvancedProperty -Name $nic -DisplayName 'Power Saving', 'Roaming Aggressiveness' | Format-Table DisplayName, DisplayValue -AutoSize
Write-Host 'Done. Wi-Fi reconnects in a few seconds; the hotspot comes back by itself within a minute.'
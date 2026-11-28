# Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
# Starts jevil_deck.exe at logon (no window, restarts if it stops).
# Expects jevil_deck.exe next to this script's folder (the layout of the release zip) unless -Exe is given.
param([string]$Exe = (Join-Path (Split-Path $PSScriptRoot -Parent) 'jevil_deck.exe'))
$action = New-ScheduledTaskAction -Execute $Exe -WorkingDirectory (Split-Path $Exe -Parent)
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit 0 -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)
$principal = New-ScheduledTaskPrincipal -UserId $env:USERNAME -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskName 'Jevil Deck' -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null
Start-ScheduledTask -TaskName 'Jevil Deck'
Get-ScheduledTask -TaskName 'Jevil Deck' | Format-List TaskName, State

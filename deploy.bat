@echo off
rem Developer loop: build and deploy Jevil Deck on this PC.  deploy.bat = hub + panel   deploy.bat all = also the console app on the phone
rem Needs: Rust, the "Jevil Deck" scheduled task (tools\install_task.ps1 -Exe <this folder>\bin\jevil_deck.exe), and for "all": Git Bash, adb on PATH, JAVA_HOME, ANDROID_HOME.
rem Optional: set PHONE=<ip>:<port> to adb-connect the phone first.
rem Exit code is non-zero at the first step that fails; nothing after it runs.
setlocal
set ROOT=%~dp0
if not defined ADB set ADB=adb
rem Git's bash (the bash.exe in WindowsApps is WSL's): console\build.sh needs it
if not defined BASH set BASH=%ProgramFiles%\Git\bin\bash.exe

echo == test + build hub
pushd "%ROOT%jevil_deck" || exit /b 1
cargo test --release -q || (popd & exit /b 1)
cargo build --release -q || (popd & exit /b 1)
popd

echo == restart hub with the new build and panel
schtasks /End /TN "Jevil Deck" >nul 2>&1
taskkill /F /IM jevil_deck.exe >nul 2>&1
ping -n 2 127.0.0.1 >nul
if not exist "%ROOT%bin" mkdir "%ROOT%bin"
copy /Y "%ROOT%jevil_deck\target\release\jevil_deck.exe" "%ROOT%bin\" >nul || exit /b 1
xcopy /E /Y /Q "%ROOT%panel\*" "%ROOT%bin\www\" >nul || exit /b 1
schtasks /Run /TN "Jevil Deck" >nul || exit /b 1

if /I not "%1"=="all" goto done
echo == build + install console app
"%BASH%" "%ROOT%console\build.sh" || exit /b 1
rem wireless adb resets on reboot: try PHONE, else any device already attached (Wireless debugging)
if defined PHONE "%ADB%" connect %PHONE% >nul 2>&1
rem the console keeps Wireless debugging on; its port changes each boot, so connect to whatever mDNS announces
for /f "tokens=3" %%a in ('"%ADB%" mdns services ^| findstr _adb-tls-connect') do "%ADB%" connect %%a >nul 2>&1
set SERIAL=
if defined PHONE "%ADB%" -s %PHONE% get-state >nul 2>&1 && set SERIAL=-s %PHONE%
"%ADB%" %SERIAL% install -r "%ROOT%console\jevil_deck_console.apk" || (echo Phone not reachable: turn on Wireless debugging & exit /b 1)
"%ADB%" %SERIAL% shell am start -n net.jevil.deck/.console_activity >nul

:done
echo == deployed
endlocal

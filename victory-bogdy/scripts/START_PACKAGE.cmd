@echo off
rem VIctory Bogdy V2.6: double-click start of the ZIP without the launcher (JUGAR.cmd / PLAY.cmd /
rem PREPARAR.cmd call this). %1 = es | en, %2 = play | prepare.
rem Play: checks PowerShell 7 and the x64 Visual C++ runtime, asks the game folder once and keeps it
rem in game-folder.txt beside victory-amd.exe, then starts scripts\PLAY_AMD.ps1 (no launcher switches: V2.5 no longer forces the reverb bypass).
rem Prepare: scripts\PREPARE_AMD.ps1 with the same folder (and the same, empty, switches).
rem No delayed expansion and no parenthesised blocks around paths: folder names may hold ! ( ) &.
setlocal EnableExtensions DisableDelayedExpansion
rem NoDefaultCurrentDirectoryInExePath: cmd then no longer runs an executable found in the current folder when it looks up
rem pwsh.exe / where.exe, so a pwsh.exe planted in the unzipped folder is not run. It does not change the DLL search order, and
rem "where pwsh.exe" still lists a file of the current folder (a planted one could only pass this existence check).
set "NoDefaultCurrentDirectoryInExePath=1"
set "LANG_=%~1"
set "MODE_=%~2"
if /i not "%LANG_%"=="en" set "LANG_=es"
if "%MODE_%"=="" set "MODE_=play"
set "ROOT=%~dp0.."
for %%I in ("%ROOT%") do set "ROOT=%%~fI"
set "FOLDER_FILE=%ROOT%\game-folder.txt"

if not exist "%ROOT%\victory-amd.exe" goto no_exe
rem V2.7: a missing D3D12Core.dll or FSR loader no longer stops here: PLAY_AMD.ps1 and PREPARE_AMD.ps1 run
rem CHECK_DEPS_AMD.ps1 first, which downloads them (pinned SHA-256) or says clearly what is still missing.
set "DLLS_=1"
if not exist "%ROOT%\D3D12\D3D12Core.dll" set "DLLS_=0"
if not exist "%ROOT%\fsr\amd_fidelityfx_loader_dx12.dll" set "DLLS_=0"
if "%DLLS_%"=="0" if "%LANG_%"=="es" echo Faltan D3D12\D3D12Core.dll o fsr\*.dll: se intentan descargar ahora. Si no hay internet, descomprime el ZIP completo, con sus carpetas.
if "%DLLS_%"=="0" if "%LANG_%"=="en" echo D3D12\D3D12Core.dll or fsr\*.dll is missing: trying to download it now. Offline, extract the whole ZIP with its folders.

rem V3.0: START_DEPS_PS51.ps1 runs on Windows PowerShell 5.1 (powershell.exe, which Windows has): it finds PowerShell 7 or
rem fetches the verified portable copy, and installs/updates the Visual C++ runtime (version 14.44 or newer) from Microsoft.
rem It hands back the full path of pwsh.exe in a file; nothing is asked of the player. Without it (or offline) the old check below runs.
set "PWSH_EXE="
set "PS51=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
set "PWSH_FILE=%TEMP%\victory-pwsh-%RANDOM%%RANDOM%.txt"
set "PWSH_NONE="
ver >nul
if exist "%PS51%" if exist "%ROOT%\scripts\START_DEPS_PS51.ps1" "%PS51%" -NoProfile -ExecutionPolicy Bypass -File "%ROOT%\scripts\START_DEPS_PS51.ps1" -Root "%ROOT%" -Language %LANG_% -PwshOut "%PWSH_FILE%"
rem Code 2: it tried every PowerShell 7 of this PC, none works and the portable copy could not be fetched. The first one on
rem PATH is not taken then: it is one of those that failed (32-bit, or the Store's without its licence).
if errorlevel 2 if not errorlevel 3 set "PWSH_NONE=1"
if exist "%PWSH_FILE%" set /p PWSH_EXE=<"%PWSH_FILE%"
if exist "%PWSH_FILE%" del "%PWSH_FILE%" >nul 2>nul
rem V3.0 (audit A #3): a user name with accents. The file holds ASCII ("LOCALAPPDATA|rest" for the portable copy, which
rem cmd's own Unicode %LOCALAPPDATA% turns back, or an 8.3 short path) or the console code page's bytes, never UTF-8; a
rem path that is still not there is dropped, so the "where pwsh" below is tried instead of a broken path.
if defined PWSH_EXE call :pwsh_from_file
if not defined PWSH_EXE if defined PWSH_NONE goto no_pwsh
if not defined PWSH_EXE where pwsh.exe >nul 2>nul && set "PWSH_EXE=pwsh.exe"
if not defined PWSH_EXE goto no_pwsh
rem The engine (its Discord helper) looks for pwsh.exe on PATH: give it the one found, and its full path.
set "VICTORY_PWSH=%PWSH_EXE%"
if /i not "%PWSH_EXE%"=="pwsh.exe" for %%I in ("%PWSH_EXE%") do set "PATH=%%~dpI;%PATH%"

reg query "HKLM\SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\X64" /v Installed >nul 2>nul
if not errorlevel 1 goto vc_ok
reg query "HKLM\SOFTWARE\WOW6432Node\Microsoft\VisualStudio\14.0\VC\Runtimes\X64" /v Installed >nul 2>nul
if errorlevel 1 goto no_vc
:vc_ok

rem V2.5: no VICTORY_LAUNCHER_SWITCHES here. V2.4 set REVERB_BYPASS=1, which is the probable cause of the low
rem volume in calls with the double-click start; the launcher's own AMD profile sends it separately when chosen.
if /i "%MODE_%"=="prepare" goto prepare

set "GAMEDIR="
set "ASKED=0"
if exist "%FOLDER_FILE%" set /p GAMEDIR=<"%FOLDER_FILE%"
rem V2.7: quotes taken out of the saved folder too, as from a typed one (a quote in the file broke the quoting below).
if defined GAMEDIR call :clean_gamedir
if defined GAMEDIR if exist "%GAMEDIR%\game_scarlett_master.exe" goto play

:ask
echo.
if "%LANG_%"=="es" echo Carpeta del juego: escribe o arrastra aqui la carpeta que contiene game_scarlett_master.exe y pulsa Enter.
if "%LANG_%"=="en" echo Game folder: type or drag here the folder that contains game_scarlett_master.exe and press Enter.
set "GAMEDIR="
set /p GAMEDIR=^>
set /a ASKED+=1
rem Three empty answers (input closed): give up instead of asking for ever.
if not defined GAMEDIR if %ASKED% GEQ 3 goto no_folder
if not defined GAMEDIR goto ask
call :clean_gamedir
if not defined GAMEDIR goto ask
if exist "%GAMEDIR%\game_scarlett_master.exe" goto save
if "%LANG_%"=="es" echo No se encuentra game_scarlett_master.exe en "%GAMEDIR%".
if "%LANG_%"=="en" echo game_scarlett_master.exe is not in "%GAMEDIR%".
goto ask
:save
rem Quoted, so a folder name with & or ( ) is written as it is (no newline; set /p reads it back).
<nul set /p "=%GAMEDIR%" > "%FOLDER_FILE%"
if "%LANG_%"=="es" echo Guardado en game-folder.txt (borralo para elegir otra carpeta).
if "%LANG_%"=="en" echo Saved in game-folder.txt (delete it to choose another folder).

:play
"%PWSH_EXE%" -NoProfile -ExecutionPolicy Bypass -File "%ROOT%\scripts\PLAY_AMD.ps1" -GameDirectory "%GAMEDIR%"
set "CODE=%ERRORLEVEL%"
if "%CODE%"=="0" goto end
echo.
if "%LANG_%"=="es" echo El juego termino con el codigo %CODE%. Los registros estan en %LOCALAPPDATA%\VIctoryBogdy\amd-preload-v1\logs
if "%LANG_%"=="en" echo The game ended with code %CODE%. The logs are in %LOCALAPPDATA%\VIctoryBogdy\amd-preload-v1\logs
pause
goto end

:prepare
set "GAMEDIR="
if exist "%FOLDER_FILE%" set /p GAMEDIR=<"%FOLDER_FILE%"
if defined GAMEDIR call :clean_gamedir
if defined GAMEDIR set "VICTORY_GAME_DIR=%GAMEDIR%"
"%PWSH_EXE%" -NoProfile -ExecutionPolicy Bypass -File "%ROOT%\scripts\PREPARE_AMD.ps1"
set "CODE=%ERRORLEVEL%"
pause
goto end

:no_folder
if "%LANG_%"=="es" echo No se indico la carpeta del juego.
if "%LANG_%"=="en" echo No game folder was given.
set "CODE=1"
pause
goto end

:no_exe
if "%LANG_%"=="es" echo No se encuentra victory-amd.exe junto a esta carpeta. Descomprime el ZIP completo.
if "%LANG_%"=="en" echo victory-amd.exe was not found. Extract the whole ZIP.
set "CODE=1"
pause
goto end

:no_pwsh
if "%LANG_%"=="es" echo Hace falta PowerShell 7 (pwsh). Instalalo con: winget install --id Microsoft.PowerShell
if "%LANG_%"=="es" echo o desde https://aka.ms/powershell-release?tag=stable y vuelve a abrir este archivo.
if "%LANG_%"=="en" echo PowerShell 7 (pwsh) is required. Install it with: winget install --id Microsoft.PowerShell
if "%LANG_%"=="en" echo or from https://aka.ms/powershell-release?tag=stable and open this file again.
set "CODE=1"
pause
goto end

:no_vc
if "%LANG_%"=="es" echo Hace falta Microsoft Visual C++ Redistributable x64. Instalalo con: winget install --id Microsoft.VCRedist.2015+.x64
if "%LANG_%"=="es" echo o desde https://aka.ms/vc14/vc_redist.x64.exe y vuelve a abrir este archivo.
if "%LANG_%"=="en" echo Microsoft Visual C++ Redistributable x64 is required. Install it with: winget install --id Microsoft.VCRedist.2015+.x64
if "%LANG_%"=="en" echo or from https://aka.ms/vc14/vc_redist.x64.exe and open this file again.
set "CODE=1"
pause
goto end

rem PWSH_EXE (defined) as START_DEPS_PS51.ps1 wrote it: the portable copy's "LOCALAPPDATA|rest" made whole with cmd's own
rem %LOCALAPPDATA%; unset when the file is not there. Only called with PWSH_EXE set (a substring of an unset variable is not empty).
:pwsh_from_file
if "%PWSH_EXE:~0,13%"=="LOCALAPPDATA|" set "PWSH_EXE=%LOCALAPPDATA%\%PWSH_EXE:~13%"
if not exist "%PWSH_EXE%" set "PWSH_EXE="
goto :eof

rem GAMEDIR (defined) without quotes and without a final backslash. Only called with GAMEDIR set: the
rem substitution below on an unset variable is a syntax error that ends the script.
:clean_gamedir
set "GAMEDIR=%GAMEDIR:"=%"
if not defined GAMEDIR goto :eof
if "%GAMEDIR:~-1%"=="\" set "GAMEDIR=%GAMEDIR:~0,-1%"
goto :eof

:end
endlocal & exit /b %CODE%

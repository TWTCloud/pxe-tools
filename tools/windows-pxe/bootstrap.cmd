@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "helper=%SystemRoot%\System32\pxe-winpe.exe"
set "script=%SystemRoot%\System32\pxe-install.cmd"

wpeinit.exe
wpeutil.exe WaitForNetwork
set "PXE_NETWORK=ready"
"%helper%" fetch-script "@SCRIPT_URL@" "@PUBLIC_KEY@" "@NONCE@" "%script%" || goto :failed
"%script%"

:failed
echo Echec PXE Tools : impossible de recevoir ou de verifier le script d'installation.
echo Relancez le demarrage depuis la console PXE Tools.
"%helper%" report "@FAILURE_URL@"
exit /b 1

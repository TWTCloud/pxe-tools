@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "helper=%SystemRoot%\System32\pxe-winpe.exe"
set "script=%SystemRoot%\System32\pxe-install.cmd"

wpeinit.exe
wpeutil.exe WaitForNetwork
set "PXE_NETWORK=ready"
"%helper%" fetch "@SCRIPT_URL@" "%script%" || goto :failed
"%script%"

:failed
echo Echec PXE Tools : le serveur n'a pas remis le script d'installation.
echo Verifiez dans la console que l'installation est toujours programmee.
exit /b 1

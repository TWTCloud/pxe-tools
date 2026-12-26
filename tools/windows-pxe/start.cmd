@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "helper=%SystemRoot%\System32\pxe-winpe.exe"
set "stage=W:\PXE-STAGE"
set "work=%TEMP%\pxe-install"
set "disk="
set "step=verification reseau"
set "answer=%SystemRoot%\System32\pxe-unattend.xml"

if not defined PXE_NETWORK (
  wpeinit.exe
  wpeutil.exe WaitForNetwork
)
if not "@ANSWER_URL@"=="" (
  set "step=reception securisee de la configuration Windows"
  "%helper%" answer "@ANSWER_URL@" "@TLS_PIN@" "%TEMP%\pxe-unattend.xml" || goto :failed
  set "answer=%TEMP%\pxe-unattend.xml"
)
if not "@SETUP_URL@"=="" (
  set "step=reception securisee du script SSH"
  "%helper%" answer "@SETUP_URL@" "@TLS_PIN@" "%TEMP%\pxe-tools-ssh.ps1" || goto :failed
)
if "@EXPECT_ANSWER@"=="yes" if not exist "%answer%" "%helper%" fetch "@INTERACTIVE_ANSWER_URL@" "%answer%"
if "@EXPECT_ANSWER@"=="yes" if not exist "%answer%" goto :failed
"%helper%" probe "@MEDIA_URL@" @MEDIA_SIZE@ || goto :failed

set "step=verification du disque"
if exist S:\ goto :failed
if exist W:\ goto :failed
if exist "%work%" goto :failed
md "%work%" || goto :failed
"%helper%" @DISK_LOCATE@ @DISK_MINIMUM@ > "%work%\disk-number.txt" || goto :failed
set /p disk=<"%work%\disk-number.txt"
if not defined disk goto :failed

set "step=partitionnement"
> "%work%\disk.txt" (
  echo select disk %disk%
  echo clean
  echo convert gpt
  echo create partition efi size=260
  echo format quick fs=fat32 label=@ESP_LABEL@
  echo assign letter=S
  echo create partition msr size=16
  echo create partition primary
  echo format quick fs=ntfs label=Windows
  echo assign letter=W
  echo exit
)
diskpart.exe /s "%work%\disk.txt" > "%work%\disk.log" || goto :failed
"%helper%" volume S %disk% || goto :failed
"%helper%" volume W %disk% || goto :failed

set "step=telechargement de l'image"
md "%stage%\Scratch" || goto :failed
"%helper%" download "@MEDIA_URL@" @MEDIA_SIZE@ "%stage%\@IMAGE_NAME@" @MEDIA_SHA256@ || goto :failed

set "step=application de Windows"
dism.exe /Apply-Image /ImageFile:"%stage%\@IMAGE_NAME@" /Index:@IMAGE_INDEX@ /ApplyDir:W:\ /ScratchDir:"%stage%\Scratch" /LogPath:"%work%\dism.log" || goto :failed
if not exist W:\Windows\System32\winload.efi goto :failed

if "@EXPECT_ANSWER@"=="yes" (
  set "step=preparation du premier demarrage Windows"
  if exist W:\Windows\Panther\Unattend.xml goto :failed
  if not exist W:\Windows\Panther (
    md W:\Windows\Panther || goto :failed
  )
  copy /y "%answer%" W:\Windows\Panther\Unattend.xml >nul || goto :failed
  if not "@ANSWER_URL@"=="" (
    "%helper%" protect-answer W:\Windows\Panther\Unattend.xml || (
      del /q W:\Windows\Panther\Unattend.xml >nul 2>&1
      goto :failed
    )
    del /q "%answer%" || goto :failed
  )
  copy /y "%helper%" W:\Windows\System32\pxe-winpe.exe >nul || goto :failed
)
if not "@SETUP_URL@"=="" (
  set "step=preparation de l'ouverture SSH"
  if exist W:\Windows\Setup\Scripts\SetupComplete.cmd goto :failed
  if not exist W:\Windows\Setup\Scripts (
    md W:\Windows\Setup\Scripts || goto :failed
  )
  copy /y "%TEMP%\pxe-tools-ssh.ps1" W:\Windows\Setup\Scripts\pxe-tools-ssh.ps1 >nul || goto :failed
  "%helper%" protect-answer W:\Windows\Setup\Scripts\pxe-tools-ssh.ps1 || goto :failed
  del /q "%TEMP%\pxe-tools-ssh.ps1" || goto :failed
  > W:\Windows\Setup\Scripts\SetupComplete.cmd (
    echo @echo off
    echo "%%SystemRoot%%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "%%SystemRoot%%\Setup\Scripts\pxe-tools-ssh.ps1"
    echo del /q "%%~f0"
  ) || goto :failed
)

set "step=demarrage UEFI"
W:\Windows\System32\bcdboot.exe W:\Windows /s S: /f UEFI || goto :failed
if not exist S:\EFI\Boot\bootx64.efi goto :failed
del /q "%stage%\@IMAGE_NAME@"
rd "%stage%\Scratch"
rd "%stage%"
set "step=confirmation du disque PXE"
"%helper%" report "@REPORT_URL@" || goto :failed
echo Image Windows appliquee. Redemarrage depuis le disque.
wpeutil.exe reboot
exit /b 0

:failed
echo Echec PXE Tools a l'etape %step%.
echo Les journaux du banc restent dans %work% jusqu'au redemarrage.
exit /b 1

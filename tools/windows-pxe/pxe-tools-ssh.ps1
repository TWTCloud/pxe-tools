# SPDX-License-Identifier: AGPL-3.0-only
# See LICENSE_ADDITIONAL_TERMS for the copies placed on installed machines.
# SetupComplete.cmd runs this once as SYSTEM, before the sign-in screen. It
# opens SSH to the PXE Tools server only, then tells PXE Tools over the pinned
# HTTPS channel that Ansible can connect, or which step failed.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$step = 'account'
$ssh = Join-Path $env:ProgramData 'ssh'
$report = Join-Path $env:SystemRoot 'Temp\pxe-tools-ready.txt'

function Send-Report([string] $body) {
    [IO.File]::WriteAllText($report, $body, (New-Object Text.UTF8Encoding $false))
    for ($attempt = 0; $attempt -lt 30; $attempt++) {
        & (Join-Path $env:SystemRoot 'System32\pxe-winpe.exe') ready '@READY_URL@' '@TLS_PIN@' $report
        if ($LASTEXITCODE -eq 0) { break }
        Start-Sleep -Seconds 10
    }
    Remove-Item -LiteralPath $report -Force -ErrorAction SilentlyContinue
}

# Only the PXE Tools server reaches port 22, whatever rule OpenSSH created.
function Limit-Ssh {
    Get-NetFirewallPortFilter -Protocol TCP | Where-Object { $_.LocalPort -eq '22' } |
        Get-NetFirewallRule | Where-Object { $_.Direction -eq 'Inbound' -and $_.Name -ne 'PXE-Tools-SSH' } |
        Disable-NetFirewallRule
    if (-not (Get-NetFirewallRule -Name 'PXE-Tools-SSH' -ErrorAction SilentlyContinue)) {
        New-NetFirewallRule -Name 'PXE-Tools-SSH' -DisplayName 'PXE Tools SSH' -Direction Inbound -Protocol TCP `
            -LocalPort 22 -RemoteAddress '@PXE_ADDRESS@' -Action Allow -Profile Any | Out-Null
    }
}

try {
    if (-not (Get-LocalUser -Name '@ACCOUNT@' -ErrorAction SilentlyContinue)) {
        $random = New-Object byte[] 24
        [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($random)
        # Never used: the account signs in with the Ansible key only.
        $password = ConvertTo-SecureString ([Convert]::ToBase64String($random) + 'a1A!') -AsPlainText -Force
        New-LocalUser -Name '@ACCOUNT@' -Password $password -PasswordNeverExpires -AccountNeverExpires `
            -Description 'PXE Tools Ansible' | Out-Null
    }
    try {
        Add-LocalGroupMember -SID 'S-1-5-32-544' -Member '@ACCOUNT@'
    } catch [Microsoft.PowerShell.Commands.MemberExistsException] {}

    $step = 'key'
    New-Item -ItemType Directory -Path $ssh -Force | Out-Null
    $keys = Join-Path $ssh 'administrators_authorized_keys'
    [IO.File]::WriteAllText($keys, '@PUBLIC_KEY@' + "`n", (New-Object Text.UTF8Encoding $false))
    & icacls.exe $keys /inheritance:r /grant '*S-1-5-32-544:F' '*S-1-5-18:F' | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'icacls' }

    $step = 'sshd'
    if (-not (Get-Service -Name sshd -ErrorAction SilentlyContinue)) {
        Add-WindowsCapability -Online -Name 'OpenSSH.Server~~~~0.0.1.0' | Out-Null
    }

    $step = 'shell'
    if (-not (Test-Path -LiteralPath 'HKLM:\SOFTWARE\OpenSSH')) {
        New-Item -Path 'HKLM:\SOFTWARE\OpenSSH' | Out-Null
    }
    New-ItemProperty -Path 'HKLM:\SOFTWARE\OpenSSH' -Name DefaultShell -PropertyType String -Force `
        -Value (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') | Out-Null

    $step = 'firewall'
    Limit-Ssh

    $step = 'sshd'
    Set-Service -Name sshd -StartupType Automatic
    Start-Service -Name sshd

    $step = 'firewall'
    Limit-Ssh

    $step = 'hostkey'
    $file = Join-Path $ssh 'ssh_host_ed25519_key.pub'
    for ($attempt = 0; -not (Test-Path -LiteralPath $file) -and $attempt -lt 30; $attempt++) {
        Start-Sleep -Seconds 2
    }
    $hostKey = ((Get-Content -LiteralPath $file -Raw).Trim() -split '\s+')[0..1] -join ' '
    Send-Report "ready`n$hostKey`n"
} catch {
    Send-Report "failed`n$step`n"
} finally {
    Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
}

# Windows x64, PowerShell 5.1 or newer. Run from a writable directory:
#   .\Install-TestServer.ps1
#   .\SixM-Test\Start.cmd
# Join with F8: connect 127.0.0.1:30121
# Optional temporary public test: read SHARE.txt first. No game is attached.
[CmdletBinding()]
param(
    [string]$Destination = 'SixM-Test',
    [string]$Archive,
    [ValidateRange(1024, 65535)][int]$Port = 30121
)
$ErrorActionPreference = 'Stop'
if (Test-Path -LiteralPath $Destination) {
    throw 'Choose a new -Destination. Existing installations will not be overwritten.'
}
$release = 'https://github.com/DerpyLeader/SixM/releases/download/v0.4.0'
$sha = 'f96067b639d357bcda2c5621d35e2896359d2a53e27b55ff661f987db1c575d3'
$work = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString()))
try {
    $zip = Join-Path $work.FullName 'release.zip'
    if ($Archive) {
        Copy-Item -LiteralPath $Archive -Destination $zip
    } else {
        Invoke-WebRequest "$release/sixm-0.4.0-windows-x64.zip" -OutFile $zip -UseBasicParsing
    }
    if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $sha) {
        throw 'Unexpected SixM release checksum. Installation stopped.'
    }
    Expand-Archive -LiteralPath $zip -DestinationPath $work.FullName
    $source = Join-Path $work.FullName 'sixm-0.4.0'
    $target = New-Item -ItemType Directory -Path $Destination
    foreach ($file in 'sixm-server.exe', 'sixm-client.exe', 'LICENSE', 'resources') {
        Copy-Item -LiteralPath (Join-Path $source $file) -Destination $target.FullName -Recurse
    }
    @"
endpoint_add_tcp "127.0.0.1:$Port"
sv_hostname "SixM Community Test"
sv_maxclients 8
sv_tickrate 20
sv_streamdistance 500
sets tags "test, chat"
set welcome_message "Test lobby. Try players or say hello in F8. No game attached."
set chat_max_length 160
ensure chat
ensure welcome
"@ | Set-Content -LiteralPath (Join-Path $target.FullName 'server.cfg') -Encoding ASCII
    @"
@echo off
cd /d "%~dp0"
sixm-server.exe
pause
"@ | Set-Content -LiteralPath (Join-Path $target.FullName 'Start.cmd') -Encoding ASCII
    @"
Run Start.cmd. Join locally from the launcher with F8 and connect 127.0.0.1:$Port
Check http://127.0.0.1:$Port/info.json and try players and say hello.
Type quit in the server console to stop it.

Optional public test for trusted volunteers only
This pre-alpha has no account authentication. Anyone with the URL can join.
Names and player IDs are public. Use test names and avoid private chat content.
Install cloudflared from https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/downloads/
While this server is running, run in a separate terminal:
cloudflared tunnel --url http://127.0.0.1:$Port
Verify /info.json on the generated HTTPS URL from another network.
Share the command below, replacing HOST with just the generated hostname:
connect HOST:443 secure
End the tunnel with Ctrl+C before stopping the server. Never expose SixAdmin.
The temporary URL changes on restart. Do not submit it to the permanent server list.
"@ | Set-Content -LiteralPath (Join-Path $target.FullName 'SHARE.txt') -Encoding ASCII
    Write-Output "Installed in $($target.FullName). Run Start.cmd, then connect 127.0.0.1:$Port"
} finally {
    Remove-Item -LiteralPath $work.FullName -Recurse -Force
}

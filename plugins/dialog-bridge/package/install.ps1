$ErrorActionPreference = 'Stop'
$target = Join-Path $env:LOCALAPPDATA 'WinRust\dialog-bridge'
$modRoot = Join-Path $env:APPDATA 'WinRust\mods'
$modFile = Join-Path $modRoot 'rust-dialog-picker.txt'
foreach ($name in @('winrust-dialog-native.exe','winrust-dialog-hook-v0.4.dll','rust-explorer-picker.exe')) {
    if (-not (Test-Path -LiteralPath (Join-Path $PSScriptRoot ('bin\' + $name)))) { throw ('Missing package binary: ' + $name) }
}
foreach ($name in @('winrust-dialog-bridge.exe','winrust-dialog-native.exe')) {
    $program = Join-Path $target $name
    if (Test-Path -LiteralPath $program) {
        $stop = Start-Process -FilePath $program -ArgumentList '--stop' -WindowStyle Hidden -PassThru
        if (-not $stop.WaitForExit(30000)) { throw ('Stop command timed out: ' + $name) }
        for ($attempt=0; $attempt -lt 20; $attempt++) {
            $running = @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -eq $program })
            if ($running.Count -eq 0) { break }
            Start-Sleep -Milliseconds 250
        }
        if ($running.Count -ne 0) { throw ('Previous module is still running: ' + $name) }
    }
}
New-Item -ItemType Directory -Path $target,$modRoot -Force | Out-Null
foreach ($name in @('winrust-dialog-native.exe','winrust-dialog-hook-v0.4.dll','rust-explorer-picker.exe')) {
    $source = Join-Path $PSScriptRoot ('bin\' + $name)
    $destination = Join-Path $target $name
    $same = (Test-Path -LiteralPath $destination) -and ((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -eq (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash)
    if (-not $same) { Copy-Item -LiteralPath $source -Destination $destination -Force }
    if ((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -ne (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash) { throw ('Installed binary hash mismatch: ' + $name) }
}
if (-not (Test-Path -LiteralPath (Join-Path $target 'native-apps.txt'))) { Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'bin\native-apps.txt') -Destination (Join-Path $target 'native-apps.txt') }
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'bin\Detours-LICENSE.txt') -Destination (Join-Path $target 'Detours-LICENSE.txt') -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'rust-dialog-picker.txt') -Destination $modFile -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'uninstall.ps1') -Destination (Join-Path $target 'uninstall.ps1') -Force
Start-Process -FilePath (Join-Path $target 'winrust-dialog-native.exe') -WindowStyle Hidden
Start-Sleep -Seconds 3
$running = @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -eq (Join-Path $target 'winrust-dialog-native.exe') })
if ($running.Count -ne 1) { throw 'The installed bridge did not stay running.' }
[pscustomobject]@{Status='INSTALLED';Directory=$target;ModFile=$modFile;ProcessId=$running[0].ProcessId} | ConvertTo-Json

$ErrorActionPreference = 'Stop'
$expected = [IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA 'WinRust\dialog-bridge')).TrimEnd('\')
$target = $expected
$modFile = Join-Path $env:APPDATA 'WinRust\mods\rust-dialog-picker.txt'
foreach ($name in @('winrust-dialog-bridge.exe','winrust-dialog-native.exe')) {
    $program=Join-Path $target $name
    if (Test-Path -LiteralPath $program) {
        $stop=Start-Process -FilePath $program -ArgumentList '--stop' -WindowStyle Hidden -PassThru
        if (-not $stop.WaitForExit(30000)) { throw ('Could not stop module: ' + $name) }
    }
}
Start-Sleep -Seconds 2
if (Test-Path -LiteralPath $modFile) { Remove-Item -LiteralPath $modFile -Force }
if (Test-Path -LiteralPath $target) {
    $resolved = (Resolve-Path -LiteralPath $target).ProviderPath.TrimEnd('\')
    if ($resolved -ine $expected) { throw 'Unexpected uninstall directory.' }
    $items = @(Get-Item -LiteralPath $target -Force) + @(Get-ChildItem -LiteralPath $target -Recurse -Force)
    foreach ($item in $items) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw ('Reparse point found; refusing recursive cleanup: ' + $item.FullName) }
        if ($item.FullName -ine $expected -and -not $item.FullName.StartsWith($expected + '\',[StringComparison]::OrdinalIgnoreCase)) { throw 'Item outside the module directory.' }
    }
    # A disabled DLL stays mapped until its host app exits. Check before deleting
    # anything so a second uninstall can finish after the user closes that app.
    foreach ($dll in @(Get-ChildItem -LiteralPath $target -Filter 'winrust-dialog-hook-*.dll' -File)) {
        try { $handle=[IO.File]::Open($dll.FullName,[IO.FileMode]::Open,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None); $handle.Dispose() }
        catch { 'DISABLED: close opted-in applications, then run this uninstall script again to remove the mapped DLL.'; return }
    }
    Remove-Item -LiteralPath $target -Recurse -Force
}
'UNINSTALLED: the WinRust dialog bridge and its command mod.'

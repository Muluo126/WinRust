param([ValidateSet('muluo-light')][string]$Name='muluo-light')
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$preset=Join-Path $root ('presets\'+$Name)
$destination=Join-Path $env:ProgramData 'WinRust'
$backup=Join-Path $env:LOCALAPPDATA ('WinRust\preset-backups\'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $destination,$backup -Force|Out-Null
foreach($name in @('colors.txt','font.txt','style.txt','icon-size.txt','bar-size.txt','bar-opacity.txt')){
    $target=Join-Path $destination $name
    if(Test-Path -LiteralPath $target){Copy-Item -LiteralPath $target -Destination (Join-Path $backup $name)}
    [IO.File]::WriteAllText($target,[IO.File]::ReadAllText((Join-Path $preset $name)),[Text.UTF8Encoding]::new($false))
}
Write-Host "Applied preset: $Name. Backup: $backup"
Write-Host 'Restart WinRust programs to apply the configured font. Install that font separately.'

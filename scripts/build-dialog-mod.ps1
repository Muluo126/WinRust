param([switch]$SkipRustBuild)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$native=Join-Path $root 'plugins\dialog-bridge\native'
$package=Join-Path $root 'plugins\dialog-bridge\package'
if(-not(Get-Command cl -ErrorAction SilentlyContinue) -and -not $env:WINRUST_MSVC_ENV){
    $vswhere=Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if(Test-Path -LiteralPath $vswhere){
        $vs=& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
        if($vs){$env:WINRUST_MSVC_ENV=Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'}
    }
    if(-not $env:WINRUST_MSVC_ENV){
        $portable=Join-Path (Split-Path $root) 'msvc-toolchain\msvc\setup_x64.bat'
        if(Test-Path -LiteralPath $portable){$env:WINRUST_MSVC_ENV=$portable}
    }
}
if(-not $SkipRustBuild){
    Push-Location $root
    try {
        if($env:WINRUST_MSVC_ENV){& cmd.exe /d /c ('call "'+$env:WINRUST_MSVC_ENV+'" && cargo build --release --locked -p rust-explorer')}
        else {cargo build --release --locked -p rust-explorer}
        if($LASTEXITCODE){throw 'File picker build failed'}
    }finally{Pop-Location}
}
& (Join-Path $native 'build.cmd')
if($LASTEXITCODE){throw 'Native dialog companion build failed'}
$dist=Join-Path $root 'dist'
$stage=Join-Path $dist ('.dialog-mod-'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path (Join-Path $stage 'bin') -Force|Out-Null
foreach($name in @('winrust-dialog-native.exe','winrust-dialog-hook-v0.4.dll')){
    Copy-Item -LiteralPath (Join-Path $native ('build\'+$name)) -Destination (Join-Path $stage ('bin\'+$name))
}
Copy-Item -LiteralPath (Join-Path $root 'target\release\rust-explorer.exe') -Destination (Join-Path $stage 'bin\rust-explorer-picker.exe')
Copy-Item -LiteralPath (Join-Path $native 'vendor\Detours\LICENSE') -Destination (Join-Path $stage 'bin\Detours-LICENSE.txt')
Copy-Item -LiteralPath (Join-Path $package 'native-apps.txt') -Destination (Join-Path $stage 'bin\native-apps.txt')
foreach($name in @('install.ps1','uninstall.ps1','README.txt')){Copy-Item -LiteralPath (Join-Path $package $name) -Destination (Join-Path $stage $name)}
Copy-Item -LiteralPath (Join-Path $root 'mods\rust-dialog-picker.txt') -Destination (Join-Path $stage 'rust-dialog-picker.txt')
$hashes=@{}
Get-ChildItem -LiteralPath (Join-Path $stage 'bin') -File|ForEach-Object {$hashes[$_.Name]=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash}
[ordered]@{version='0.4.0';repository='Muluo126/WinRust';architecture='Windows x64';sha256=$hashes}|ConvertTo-Json -Depth 3|Set-Content -LiteralPath (Join-Path $stage 'manifest.json') -Encoding UTF8
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip=Join-Path $dist 'WinRust-dialog-mod-v0.4.zip'
$stream=[IO.File]::Open($zip,[IO.FileMode]::Create,[IO.FileAccess]::Write,[IO.FileShare]::None)
$archive=[IO.Compression.ZipArchive]::new($stream,[IO.Compression.ZipArchiveMode]::Create)
try {
    foreach($file in Get-ChildItem -LiteralPath $stage -Recurse -File){
        $relative=$file.FullName.Substring($stage.Length+1).Replace('\','/')
        $null=[IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive,$file.FullName,$relative,[IO.Compression.CompressionLevel]::Optimal)
    }
}finally{$archive.Dispose();$stream.Dispose()}
Write-Host "Dialog mod package: $zip"

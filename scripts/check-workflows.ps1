# Pinned upstream actionlint binary, verified before execution. No repository token needed.
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$temporary=if($env:RUNNER_TEMP){$env:RUNNER_TEMP}else{[IO.Path]::GetTempPath()}
$directory=Join-Path $temporary 'winrust-actionlint-1.7.12'
New-Item -ItemType Directory -Path $directory -Force|Out-Null
$zip=Join-Path $directory 'actionlint.zip'
$expected='6E7241B51E6817EA6A047693D8E6FED13B31819C9A0DD6C5A726E1592D22F6E9'
if(-not(Test-Path -LiteralPath $zip) -or (Get-FileHash -LiteralPath $zip).Hash -ne $expected){
    Invoke-WebRequest -Uri 'https://github.com/rhysd/actionlint/releases/download/v1.7.12/actionlint_1.7.12_windows_amd64.zip' -OutFile $zip
}
if((Get-FileHash -LiteralPath $zip).Hash -ne $expected){throw 'Actionlint archive checksum mismatch'}
Expand-Archive -LiteralPath $zip -DestinationPath $directory -Force
Push-Location $root
try {
    & (Join-Path $directory 'actionlint.exe') '-shellcheck=' '-pyflakes='
    if($LASTEXITCODE){throw 'GitHub Actions workflow validation failed'}
}finally{Pop-Location}

$ErrorActionPreference = "Stop"

# Windows PowerShell script: downloads open-source rime-ice (雾凇拼音)
# dictionaries during build time and compiles them into `data\lutra.ltrd`.

$RootDir = Split-Path -Parent $PSScriptRoot
$SrcDir = Join-Path $RootDir "data\rime-ice"
$OutFile = Join-Path $RootDir "data\lutra.ltrd"

New-Item -ItemType Directory -Force -Path $SrcDir | Out-Null

$BaseUrl = "https://raw.githubusercontent.com/iDvel/rime-ice/main/cn_dicts"
$Files = @("8105.dict.yaml", "base.dict.yaml")

foreach ($f in $Files) {
    $Target = Join-Path $SrcDir $f
    if (-not (Test-Path $Target)) {
        Write-Host "Downloading rime-ice/$f ..."
        Invoke-WebRequest -Uri "$BaseUrl/$f" -OutFile $Target
    } else {
        Write-Host "Using cached $Target"
    }
}

Write-Host "Compiling binary dictionary -> $OutFile ..."
cargo run --release -p lutra-dict-builder -- `
    --output $OutFile `
    --include-builtin `
    --min-freq 0 `
    --rime (Join-Path $SrcDir "8105.dict.yaml") `
    --rime (Join-Path $SrcDir "base.dict.yaml")

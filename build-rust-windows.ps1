param (
    [string]$Cargo = "cargo",
    [string]$MediaTools = "",
    [string]$OcrTools = ""
)

$ErrorActionPreference = "Stop"
$project = $PSScriptRoot
$manifest = Join-Path $project 'rust/Cargo.toml'
$output = Join-Path $project 'dist-rust'
$tools = Join-Path $output 'tools'

& $Cargo build --locked --release --bin video-timeline --manifest-path $manifest
if ($LASTEXITCODE -ne 0) { throw "Cargo returned $LASTEXITCODE." }

New-Item -ItemType Directory -Path $output -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $project 'rust/target/release/video-timeline.exe') -Destination (Join-Path $output 'VideoTimeline.exe') -Force
Copy-Item -LiteralPath (Join-Path $project 'LICENSE') -Destination $output -Force
Copy-Item -LiteralPath (Join-Path $project 'rust/README.md') -Destination $output -Force

if ($MediaTools) {
    $suite = (Resolve-Path -LiteralPath $MediaTools).Path
    foreach ($name in @('ffmpeg.exe', 'ffprobe.exe')) {
        if (-not (Test-Path -LiteralPath (Join-Path $suite $name) -PathType Leaf)) { throw "Missing $name in $suite." }
    }
    $dest = Join-Path $tools 'ffmpeg'
    New-Item -ItemType Directory -Path $dest -Force | Out-Null
    Get-ChildItem -LiteralPath $suite -File | Where-Object { $_.Extension -eq '.dll' -or $_.Name -in @('ffmpeg.exe', 'ffprobe.exe') } |
        Copy-Item -Destination $dest -Force
    $mediaLicense = Join-Path (Split-Path -Parent $suite) 'LICENSE'
    if (Test-Path -LiteralPath $mediaLicense -PathType Leaf) {
        Copy-Item -LiteralPath $mediaLicense -Destination (Join-Path $dest 'LICENSE.txt') -Force
    }
}

if ($OcrTools) {
    $ocr = (Resolve-Path -LiteralPath $OcrTools).Path
    if (-not (Test-Path -LiteralPath (Join-Path $ocr 'tesseract.exe') -PathType Leaf)) { throw "Missing tesseract.exe in $ocr." }
    $dest = Join-Path $tools 'tesseract'
    $data = Join-Path $dest 'tessdata'
    New-Item -ItemType Directory -Path $data -Force | Out-Null
    Get-ChildItem -LiteralPath $ocr -File | Where-Object {
        $_.Extension -eq '.dll' -or $_.Name -eq 'tesseract.exe' -or $_.Name -match '^(LICENSE|COPYING|NOTICE)'
    } | Copy-Item -Destination $dest -Force
    Get-ChildItem -LiteralPath (Join-Path $ocr 'tessdata') -File -Filter '*.traineddata' |
        Copy-Item -Destination $data -Force
}

Get-Item -LiteralPath (Join-Path $output 'VideoTimeline.exe')

# Requires a previously verified D: or remote Docker builder; this script only stages files.
$ErrorActionPreference = 'Stop'
$verification = & python -B "$PSScriptRoot/local_build_paths.py"
if ($LASTEXITCODE -ne 0 -or !$verification) { throw 'Cannot resolve verification root' }
python "$PSScriptRoot/glory.py" build
if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
$stage = "$verification/container"
New-Item -ItemType Directory -Force -Path $stage | Out-Null
$stagedDist = [IO.Path]::GetFullPath((Join-Path $stage 'dist'))
if (Test-Path -LiteralPath $stagedDist) { Remove-Item -LiteralPath $stagedDist -Recurse -Force }
Copy-Item -LiteralPath "$verification/dist" -Destination $stagedDist -Recurse -Force
Copy-Item -LiteralPath "$PSScriptRoot/../Dockerfile","$PSScriptRoot/../docker-entrypoint.sh" -Destination $stage -Force
Write-Output "Container context: $stage. Verify builder storage before building."

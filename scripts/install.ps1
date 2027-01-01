# Puts engine3d into %LOCALAPPDATA%\engine3d on Windows, and that folder into your PATH:
#   irm https://raw.githubusercontent.com/samyakb32-sys/ai-blender/HEAD/scripts/install.ps1 | iex
# $env:ENGINE3D_DIR names another folder, $env:ENGINE3D_VERSION a release such as v0.1.0.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $repo = 'https://github.com/samyakb32-sys/ai-blender'
    $name = 'engine3d-x86_64-pc-windows-msvc'
    $dir = if ($env:ENGINE3D_DIR) { $env:ENGINE3D_DIR } else { Join-Path $env:LOCALAPPDATA 'engine3d' }
    $from = if ($env:ENGINE3D_VERSION) { "$repo/releases/download/$env:ENGINE3D_VERSION" } else { "$repo/releases/latest/download" }
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
    New-Item -ItemType Directory $tmp | Out-Null
    try {
        Write-Host "Fetching $name.zip"
        Invoke-WebRequest -UseBasicParsing "$from/$name.zip" -OutFile "$tmp\e.zip"
        Invoke-WebRequest -UseBasicParsing "$from/$name.zip.sha256" -OutFile "$tmp\e.sha256"
        $want = ((Get-Content "$tmp\e.sha256" -Raw) -split '\s+')[0]
        if ((Get-FileHash "$tmp\e.zip" -Algorithm SHA256).Hash -ne $want) {
            throw 'The file arrived damaged (its checksum is wrong). Nothing was installed.'
        }
        Expand-Archive "$tmp\e.zip" $tmp
        New-Item -ItemType Directory -Force $dir | Out-Null
        Copy-Item -Force "$tmp\$name\engine3d.exe" "$dir\engine3d.exe"
    } finally {
        Remove-Item -Recurse -Force $tmp
    }
    $path = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($path -split ';') -notcontains $dir) {
        [Environment]::SetEnvironmentVariable('Path', "$path;$dir".TrimStart(';'), 'User')
        $env:Path += ";$dir"
        Write-Host 'Added to your PATH; other open windows see it after a restart.'
    }
    & "$dir\engine3d.exe" --version
    Write-Host "Installed: $dir\engine3d.exe"
    Write-Host 'See it: engine3d studio'
}

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$version = '1.37.0'
$release = "https://github.com/aria2/aria2/releases/download/release-$version"
$binaryAsset = "aria2-$version-win-64bit-build1.zip"
$sourceAsset = "aria2-$version.tar.xz"
$zipHash = '67D015301EEF0B612191212D564C5BB0A14B5B9C4796B76454276A4D28D9B288'
$sourceHash = '60A420AD7085EB616CB6E2BDF0A7206D68FF3D37FB5A956DC44242EB2F79B66B'
$bundle = Join-Path $repo 'src-tauri/bin'
$licenses = Join-Path $repo 'src-tauri/licenses'
New-Item -ItemType Directory -Force -Path $bundle, $licenses | Out-Null
$archive = Join-Path ([IO.Path]::GetTempPath()) ("fast-aria2-" + [guid]::NewGuid() + '.zip')
$source = Join-Path $licenses $sourceAsset
try {
    Invoke-WebRequest -Uri "$release/$binaryAsset" -OutFile $archive
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $archive).Hash -ne $zipHash) {
        throw "El SHA-256 del ZIP oficial de Aria2 cambió."
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead($archive)
    try {
        $files = @{
            'aria2c.exe'     = Join-Path $bundle 'aria2c-x86_64-pc-windows-msvc.exe'
            'COPYING'        = Join-Path $licenses 'aria2-COPYING.txt'
            'LICENSE.OpenSSL'= Join-Path $licenses 'aria2-OpenSSL.txt'
            'README.mingw'   = Join-Path $licenses 'aria2-README.mingw.txt'
        }
        foreach ($file in $files.Keys) {
            $member = $zip.Entries | Where-Object Name -eq $file | Select-Object -First 1
            if (-not $member) { throw "Falta $file en la distribución de Aria2." }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($member, $files[$file], $true)
        }
    } finally { $zip.Dispose() }
    Invoke-WebRequest -Uri "$release/$sourceAsset" -OutFile "$source.next"
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath "$source.next").Hash -ne $sourceHash) {
        throw "El SHA-256 del código fuente oficial de Aria2 cambió."
    }
    Move-Item -LiteralPath "$source.next" -Destination $source -Force
} finally {
    Remove-Item -LiteralPath $archive, "$source.next" -ErrorAction SilentlyContinue
}



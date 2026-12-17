$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$version = '5.6.2'
$tag = "v$version"
$upstream = 'https://github.com/AdguardTeam/AdguardBrowserExtension'
$hash = '3117E310B7F50F880648B8DAE05D816BF7D4554644F88894F38E55BC1D2E1EF6'
$extension = Join-Path $repo 'src-tauri/extensions/adguard'
$licenses = Join-Path $repo 'src-tauri/licenses'
$archive = Join-Path ([IO.Path]::GetTempPath()) ("fast-aria2-adguard-" + [guid]::NewGuid() + '.zip')
$source = Join-Path $licenses "adguard-browser-extension-$version.tar.gz"
$manifestPath = Join-Path $extension 'manifest.json'
New-Item -ItemType Directory -Force -Path $extension, $licenses | Out-Null
try {
    Invoke-WebRequest -Uri "$upstream/releases/download/$tag/edge-mv3.zip" -OutFile $archive
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $archive).Hash -ne $hash) {
        throw 'El SHA-256 del paquete oficial de AdGuard no coincide con la versión fijada.'
    }
    Expand-Archive -LiteralPath $archive -DestinationPath $extension -Force
    $manifest = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json
    if ($manifest.manifest_version -ne 3 -or "$($manifest.version)" -notlike "$version*") {
        throw 'El paquete de AdGuard no contiene el manifiesto MV3 esperado.'
    }
    Invoke-WebRequest -Uri "$upstream/archive/refs/tags/$tag.tar.gz" -OutFile "$source.next"
    Move-Item -LiteralPath "$source.next" -Destination $source -Force
    Invoke-WebRequest -Uri "https://raw.githubusercontent.com/AdguardTeam/AdguardBrowserExtension/$tag/LICENSE" -OutFile (Join-Path $licenses 'adguard-LICENSE.txt')
} finally {
    Remove-Item -LiteralPath $archive, "$source.next" -ErrorAction SilentlyContinue
}


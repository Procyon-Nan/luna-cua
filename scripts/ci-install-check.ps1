param([Parameter(Mandatory)][string]$Version, [string]$TarballDirectory)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$specs = if ($TarballDirectory) {
    foreach ($name in 'win32-x64', 'core') {
        (Resolve-Path (Join-Path $TarballDirectory "lunacua-$name-$Version.tgz")).Path
    }
} else {
    "@lunacua/core@$Version"
}
$consumer = New-Item -ItemType Directory (Join-Path ([IO.Path]::GetTempPath()) ("lunacua-" + [guid]::NewGuid()))
Copy-Item -LiteralPath (Join-Path $PSScriptRoot probe-installed.mjs) -Destination $consumer.FullName
Push-Location $consumer.FullName
try {
    '{"name":"release-check","private":true}' | Set-Content -LiteralPath package.json
    npm.cmd install --registry=https://registry.npmjs.org --include=optional --ignore-scripts --no-fund --no-audit $specs
    Remove-Item Env:LUNA_HELPER_BIN, Env:NODE_PATH -ErrorAction SilentlyContinue
    node probe-installed.mjs --handshake-only
} finally {
    Pop-Location
}

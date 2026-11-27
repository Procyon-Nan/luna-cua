param([Parameter(Mandatory)][string]$VendorDirectory)

$ErrorActionPreference = 'Stop'
$packages = @(Get-ChildItem -LiteralPath $VendorDirectory -File -Filter '@chatluna-*-2.0.0-alpha.0.tgz')
if (!$packages.Count) { throw "No ChatLuna v2 packages in $VendorDirectory" }

# Use the distribution from the pinned template checkout, including its type-only imports.
$scope = New-Item -ItemType Directory -Path (Join-Path $PSScriptRoot '../node_modules/@chatluna')
foreach ($archive in $packages) {
    $name = $archive.Name -replace '^@chatluna-' -replace '-2\.0\.0-alpha\.0\.tgz$'
    $directory = New-Item -ItemType Directory -Path (Join-Path $scope.FullName $name)
    tar -xf $archive.FullName -C $directory.FullName --strip-components 1
    if ($LASTEXITCODE) { throw "Could not extract $($archive.Name)" }
}

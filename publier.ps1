# Publie la version inscrite dans Cargo.toml : tests, compilation, puis version GitHub avec Optimium.exe.
# Usage : .\publier.ps1 "Ce qui change"     (-Construire : compile sans rien publier)
param([string]$Notes = '', [switch]$Construire)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
function Invoke-Step($quoi, [scriptblock]$faire) { & $faire; if ($LASTEXITCODE) { throw "Echec : $quoi" } }

$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "([\d.]+)"').Groups[1].Value
if (-not $Construire) {
    if (git status --porcelain) { throw 'Des changements ne sont pas enregistres dans git.' }
    if (git tag --list "v$version") { throw "La version $version existe deja : augmente-la dans Cargo.toml." }
}
Invoke-Step 'tests' { cargo test }
# Les chemins de ce PC ne doivent pas se retrouver dans le programme.
$env:RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=~"
try { Invoke-Step 'compilation' { cargo build --release --target-dir target/final } } finally { $env:RUSTFLAGS = $null }
Copy-Item target/final/release/optimium.exe target/Optimium.exe -Force
if ($Construire) { return }
Invoke-Step 'etiquette' { git tag "v$version" }
Invoke-Step 'envoi' { git push origin HEAD "v$version" }
Invoke-Step 'publication' { gh release create "v$version" target/Optimium.exe --title "Optimium $version" --notes $Notes }

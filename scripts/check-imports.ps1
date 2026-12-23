# Fails when a Windows program needs a DLL that a clean Windows does not have.
# Reads the import tables, delay-loaded DLLs included, straight from the file, so
# it says the same on a build machine that happens to have those DLLs installed.
#
#   powershell -File scripts/check-imports.ps1 <program.exe> <x64|arm64>
param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][ValidateSet('x64', 'arm64')][string]$Arch
)
# Anything unexpected fails the check; it must never pass by not running.
$ErrorActionPreference = 'Stop'
trap { Write-Host "error: $_"; exit 1 }

$bytes = [IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Path).ProviderPath)
function U16($at) { [int][BitConverter]::ToUInt16($bytes, $at) }
function U32($at) { [long][BitConverter]::ToUInt32($bytes, $at) }

$pe = U32 0x3C
if ((U32 $pe) -ne 0x4550) { throw "$Path is not a Windows program" }
$machine = U16 ($pe + 4)
$wanted = @{ x64 = 0x8664; arm64 = 0xAA64 }[$Arch]
if ($machine -ne $wanted) { throw ('built for machine 0x{0:X}, not {1}' -f $machine, $Arch) }
$optional = $pe + 24
if ((U16 $optional) -ne 0x20B) { throw 'not a 64-bit program' }

$sections = $optional + (U16 ($pe + 20))
$count = U16 ($pe + 6)
# Where an address in the loaded program is in the file.
function Offset($rva) {
    for ($i = 0; $i -lt $count; $i++) {
        $s = $sections + 40 * $i
        $start = U32 ($s + 12)
        if ($rva -ge $start -and $rva -lt $start + (U32 ($s + 16))) { return $rva - $start + (U32 ($s + 20)) }
    }
    throw ('address 0x{0:X} is in no section' -f $rva)
}
function Names($directory, $size, $nameAt) {
    $rva = U32 ($optional + 112 + 8 * $directory)
    if ($rva -eq 0) { return }
    for ($at = Offset $rva; (U32 ($at + $nameAt)) -ne 0; $at += $size) {
        $from = Offset (U32 ($at + $nameAt))
        $to = [Array]::IndexOf($bytes, [byte]0, [int]$from)
        [Text.Encoding]::ASCII.GetString($bytes, $from, $to - $from).ToLower()
    }
}

# Data directory 1 holds the imports, 13 the delay-loaded ones.
$dlls = @(@(Names 1 20 12) + @(Names 13 32 4) | Sort-Object -Unique)
$dlls | ForEach-Object { Write-Host "  $_" }
if ($dlls -notcontains 'kernel32.dll') { throw 'found no import of kernel32.dll, so the imports were not read' }

# The Visual C++ runtime comes with Visual Studio and with other programs, not
# with Windows. The rest are libraries that belong inside ztorrent.exe.
$foreign = @($dlls | Where-Object { $_ -match '^(vcruntime|msvcp|msvcr|concrt|vcomp|vccorlib|ucrtbased)|torrent|libssl|libcrypto|boost' })
if ($foreign) { throw "needs DLLs a clean Windows does not have: $($foreign -join ', ')" }

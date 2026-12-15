$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$repo = Split-Path -Parent $PSScriptRoot
$release = Join-Path $repo 'target/release'
$output = Join-Path $repo 'target/dist-release'
$config = Get-Content -Raw -LiteralPath (Join-Path $repo 'src-tauri/tauri.conf.json') | ConvertFrom-Json
$version = $config.version
if ($version -cnotmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?$') {
    throw "Versão inválida para o pacote: $version"
}

$installers = @(Get-ChildItem -LiteralPath (Join-Path $release 'bundle/nsis') -Filter '*.exe' -File)
if ($installers.Count -ne 1) {
    throw "Era esperado exatamente um instalador NSIS, encontrados: $($installers.Count)."
}

$payload = [ordered]@{
    'OBD2-Scanner.exe' = Join-Path $release 'obd2-scanner.exe'
    'portable.txt'    = Join-Path $repo 'packaging/portable.txt'
    'LICENSE'         = Join-Path $repo 'LICENSE'
}
foreach ($exe in @($installers[0].FullName, $payload['OBD2-Scanner.exe'])) {
    $buffer = New-Object byte[] 2
    $fs = [System.IO.File]::OpenRead($exe)
    try {
        $read = $fs.Read($buffer, 0, 2)
    } finally {
        $fs.Dispose()
    }
    if ($read -lt 2 -or ($buffer -join ',') -ne '77,90') {
        throw "Executável Windows inválido: $exe"
    }
}

New-Item -ItemType Directory -Force -Path $output | Out-Null
$installerName = "OBD2-Scanner-$version-Windows-instalador.exe"
$zipName = "OBD2-Scanner-$version-Windows-portatil.zip"
$installerPath = Join-Path $output $installerName
$zipPath = Join-Path $output $zipName
Copy-Item -LiteralPath $installers[0].FullName -Destination $installerPath -Force

$stream = [IO.File]::Create($zipPath)
try {
    $zip = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Create, $true)
    try {
        foreach ($name in $payload.Keys) {
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $payload[$name], $name) | Out-Null
        }
    } finally {
        $zip.Dispose()
    }
} finally {
    $stream.Dispose()
}

$zip = [IO.Compression.ZipFile]::OpenRead($zipPath)
try {
    if ($zip.Entries.Count -ne $payload.Count) {
        throw 'O ZIP portátil tem uma quantidade inesperada de arquivos.'
    }
    foreach ($name in $payload.Keys) {
        $entry = $zip.GetEntry($name)
        if ($null -eq $entry) {
            throw "Falta $name no ZIP portátil."
        }
        $entryStream = $entry.Open()
        try {
            $fromZip = (Get-FileHash -InputStream $entryStream).Hash
            $source = (Get-FileHash -LiteralPath $payload[$name]).Hash
            if ($fromZip -ne $source) {
                throw "$name ficou diferente do original no ZIP portátil."
            }
        } finally {
            $entryStream.Dispose()
        }
    }
} finally {
    $zip.Dispose()
}

$checksums = foreach ($file in @($installerName, $zipName)) {
    $hash = (Get-FileHash -LiteralPath (Join-Path $output $file)).Hash.ToLowerInvariant()
    "$hash  $file"
}
[IO.File]::WriteAllText((Join-Path $output 'SHA256SUMS.txt'), ($checksums -join [char]10) + [char]10)

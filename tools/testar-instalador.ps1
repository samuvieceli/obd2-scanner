# Teste automático do instalador e do portátil (roda no CI, no Windows).
# 1) instala o .exe em silêncio numa pasta com espaços e acentos;
# 2) abre o programa e confere que a janela aparece;
# 3) desinstala em silêncio e confere que nada sobrou;
# 4) abre o .zip portátil e confere que a janela aparece e os dados ficam ao lado.
# Só lê os pacotes gerados por tools/package-windows.ps1; não publica nada.
param([string]$Dist = (Join-Path (Split-Path -Parent $PSScriptRoot) 'target/dist-release'))
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or -not $env:RUNNER_TEMP) {
    throw 'Execute este teste num runner descartável do GitHub Actions.'
}
$Dist = (Resolve-Path -LiteralPath $Dist).Path
$temp = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path
$work = Join-Path $temp "teste instalador $([guid]::NewGuid())"
New-Item -ItemType Directory -Path $work | Out-Null
$uninstallRegistry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'

function Get-ScannerUninstallKey {
    Get-ChildItem -LiteralPath $uninstallRegistry -ErrorAction SilentlyContinue |
        Where-Object { (Get-ItemProperty -LiteralPath $_.PSPath).DisplayName -eq 'OBD2 Scanner' }
}

if (Get-ScannerUninstallKey) {
    throw 'O teste precisa de um usuário sem instalação anterior do OBD2 Scanner.'
}

# O WebView2 do programa pode continuar rodando um instante depois que o programa
# fecha e travar a pasta de dados. Encerra o que sobrou (o runner é descartável).
function Stop-AppLeftovers {
    Get-Process -Name 'msedgewebview2', 'OBD2-Scanner' -ErrorAction SilentlyContinue |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 2
}

function Test-HasFiles([string]$dir) {
    [bool]@(Get-ChildItem -LiteralPath $dir -Recurse -File -Force -ErrorAction SilentlyContinue).Count
}

function Test-AppOpens([string]$exe, [string]$label, [string]$dataDir) {
    $proc = Start-Process -FilePath $exe -PassThru
    try {
        $ok = $false
        for ($i = 0; $i -lt 40; $i++) {   # até ~40 s
            Start-Sleep -Seconds 1
            $proc.Refresh()
            if ($proc.HasExited) { throw "${label}: o programa fechou sozinho (código $($proc.ExitCode))." }
            if ($proc.MainWindowHandle -ne 0) { $ok = $true; break }
        }
        if (-not $ok) { throw "${label}: a janela do programa não apareceu em 40 s." }
        Write-Host "OK: $label abriu a janela '$($proc.MainWindowTitle)'."
        # A janela aparece antes de o WebView2 gravar o primeiro arquivo. Fechar logo
        # deixava a pasta vazia às vezes; quem confere o resultado é o chamador.
        for ($i = 0; $dataDir -and $i -lt 30; $i++) {   # até ~30 s
            if (Test-HasFiles $dataDir) { break }
            if ($proc.HasExited) { throw "${label}: o programa fechou sozinho (código $($proc.ExitCode))." }
            Start-Sleep -Seconds 1
        }
    } finally {
        if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force }
        $proc.WaitForExit()
        Stop-AppLeftovers
    }
}

$markers = @()
try {
    # ---------- Instalador ----------
    $installer = @(Get-ChildItem -LiteralPath $Dist -Filter '*instalador.exe' -File)
    if ($installer.Count -ne 1) { throw "Esperado 1 instalador em $Dist, achei $($installer.Count)." }
    $installDir = Join-Path $work 'Programas Açaí ção\OBD2 Scanner'
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $installDir) | Out-Null

    Write-Host "Instalando em: $installDir"
    # /D deve ser o último argumento e sem aspas (regra do NSIS).
    $p = Start-Process -FilePath $installer[0].FullName -ArgumentList "/S /D=$installDir" -Wait -PassThru -WindowStyle Hidden
    if ($p.ExitCode -ne 0) { throw "Instalação silenciosa falhou (código $($p.ExitCode))." }

    $exe = @(Get-ChildItem -LiteralPath $installDir -Filter '*.exe' -File | Where-Object { $_.Name -notlike 'uninstall*' })
    $uninstaller = Join-Path $installDir 'uninstall.exe'
    if ($exe.Count -ne 1) { throw "Esperado 1 programa em $installDir, achei $($exe.Count)." }
    if (-not (Test-Path -LiteralPath $uninstaller)) { throw 'Falta o uninstall.exe depois da instalação.' }
    $uninstallKey = Get-ScannerUninstallKey
    if (-not $uninstallKey) { throw 'A entrada "Aplicativos instalados" não foi criada.' }
    Write-Host 'OK: instalação silenciosa criou programa, desinstalador e entrada no Windows.'

    Test-AppOpens $exe[0].FullName 'Programa instalado'

    # ---------- Desinstalação ----------
    $config = Get-Content -LiteralPath (Join-Path $PSScriptRoot '../src-tauri/tauri.conf.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    $markers = @(foreach ($root in @($env:APPDATA, $env:LOCALAPPDATA) | Select-Object -Unique) {
        $data = Join-Path $root $config.identifier
        New-Item -ItemType Directory -Path $data -Force | Out-Null
        $marker = Join-Path $data "qa-preservar-$([guid]::NewGuid()).txt"
        Set-Content -LiteralPath $marker -Value 'configuração de teste' -Encoding UTF8
        $marker
    })

    # O NSIS se copia para uma pasta temporária para remover também o próprio executável;
    # por isso aguardamos as pós-condições observáveis com deadline (sem depender de nomes de processo).
    $p = Start-Process -FilePath $uninstaller -ArgumentList '/S' -Wait -PassThru -WindowStyle Hidden
    if ($p.ExitCode -ne 0) { throw "Desinstalação silenciosa falhou (código $($p.ExitCode))." }
    $deadline = (Get-Date).AddSeconds(45)
    do {
        $shortcuts = @(Get-ChildItem -Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Recurse -Filter '*OBD2*' -ErrorAction SilentlyContinue)
        $desktop = @(Get-ChildItem -Path ([Environment]::GetFolderPath('Desktop')) -Filter '*OBD2*' -ErrorAction SilentlyContinue)
        $dirExists = Test-Path -LiteralPath $installDir
        $keyExists = [bool](Get-ScannerUninstallKey)
        if (-not $dirExists -and -not $keyExists -and ($shortcuts.Count + $desktop.Count -eq 0)) { break }
        Start-Sleep -Milliseconds 500
    } while ((Get-Date) -lt $deadline)
    if (Test-Path -LiteralPath $installDir) { throw "A pasta de instalação continuou após desinstalar: $installDir" }
    if (Get-ScannerUninstallKey) { throw 'A entrada "Aplicativos instalados" continuou depois de desinstalar.' }
    $shortcuts = @(Get-ChildItem -Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Recurse -Filter '*OBD2*' -ErrorAction SilentlyContinue)
    $desktop = @(Get-ChildItem -Path ([Environment]::GetFolderPath('Desktop')) -Filter '*OBD2*' -ErrorAction SilentlyContinue)
    if ($shortcuts.Count + $desktop.Count -gt 0) { throw "Atalhos sobraram: $(($shortcuts + $desktop).FullName -join ', ')" }
    foreach ($marker in $markers) {
        if (-not (Test-Path -LiteralPath $marker -PathType Leaf) -or (Get-Content -LiteralPath $marker -Encoding UTF8) -ne 'configuração de teste') {
            throw "A desinstalação alterou os dados do usuário: $marker"
        }
    }
    Write-Host 'OK: pasta e atalhos removidos, configurações preservadas.'

    # ---------- Portátil ----------
    $zip = @(Get-ChildItem -LiteralPath $Dist -Filter '*portatil.zip' -File)
    if ($zip.Count -ne 1) { throw "Esperado 1 zip portátil em $Dist, achei $($zip.Count)." }
    $portDir = Join-Path $work 'Portátil açaí\OBD2 Scanner'
    New-Item -ItemType Directory -Force -Path $portDir | Out-Null
    Expand-Archive -LiteralPath $zip[0].FullName -DestinationPath $portDir
    $portData = Join-Path $portDir 'OBD2-Scanner-dados'
    Test-AppOpens (Join-Path $portDir 'OBD2-Scanner.exe') 'Programa portátil' $portData
    $other = @(Get-ChildItem -LiteralPath $work -Directory -Recurse -Force | Where-Object { -not $_.FullName.StartsWith($portDir, [StringComparison]::OrdinalIgnoreCase) -and $_.Name -eq 'OBD2-Scanner-dados' })
    if ($other.Count -gt 0) { throw 'O portátil gravou dados fora da própria pasta.' }
    if (-not (Test-Path -LiteralPath $portData)) {
        throw 'O portátil não criou a pasta OBD2-Scanner-dados ao lado do programa.'
    }
    if (-not (Test-HasFiles $portData)) {
        throw 'A pasta OBD2-Scanner-dados foi criada vazia.'
    }
    Write-Host 'OK: portátil abriu e guardou os dados ao lado do programa.'
} finally {
    foreach ($marker in $markers) {
        Remove-Item -LiteralPath $marker -Force -ErrorAction SilentlyContinue
    }
    $resolvedWork = (Resolve-Path -LiteralPath $work -ErrorAction SilentlyContinue).Path
    if ($resolvedWork -and (Split-Path -Parent $resolvedWork) -eq $temp -and (Split-Path -Leaf $resolvedWork) -like 'teste instalador *') {
        Stop-AppLeftovers
        Remove-Item -LiteralPath $resolvedWork -Recurse -Force -ErrorAction SilentlyContinue
    }
}

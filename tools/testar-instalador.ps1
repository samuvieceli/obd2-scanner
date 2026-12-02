# Teste automático do instalador e do portátil (roda no CI, no Windows).
# 1) instala o .exe em silêncio numa pasta com espaços e acentos;
# 2) abre o programa e confere que a janela aparece;
# 3) desinstala em silêncio e confere que nada sobrou;
# 4) abre o .zip portátil e confere que a janela aparece e os dados ficam ao lado.
# Só lê os pacotes gerados por tools/package-windows.ps1; não publica nada.
param([string]$Dist = (Join-Path (Split-Path -Parent $PSScriptRoot) 'target/dist-release'))
$ErrorActionPreference = 'Stop'
$Dist = (Resolve-Path -LiteralPath $Dist).Path
$work = Join-Path $env:RUNNER_TEMP 'teste instalador'
if (-not $env:RUNNER_TEMP) { $work = Join-Path ([IO.Path]::GetTempPath()) 'teste instalador' }
Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $work | Out-Null

function Test-AppOpens([string]$exe, [string]$label) {
    $proc = Start-Process -FilePath $exe -PassThru
    try {
        $ok = $false
        for ($i = 0; $i -lt 40; $i++) {   # até ~40 s
            Start-Sleep -Seconds 1
            $proc.Refresh()
            if ($proc.HasExited) { throw "$label: o programa fechou sozinho (código $($proc.ExitCode))." }
            if ($proc.MainWindowHandle -ne 0) { $ok = $true; break }
        }
        if (-not $ok) { throw "$label: a janela do programa não apareceu em 40 s." }
        Write-Host "OK: $label abriu a janela '$($proc.MainWindowTitle)'."
    } finally {
        if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force }
        $proc.WaitForExit()
    }
}

# ---------- Instalador ----------
$installer = @(Get-ChildItem -LiteralPath $Dist -Filter '*instalador.exe' -File)
if ($installer.Count -ne 1) { throw "Esperado 1 instalador em $Dist, achei $($installer.Count)." }
$installDir = Join-Path $work 'Programas Açaí ção\OBD2 Scanner'
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $installDir) | Out-Null

Write-Host "Instalando em: $installDir"
# /D deve ser o último argumento e sem aspas (regra do NSIS).
$p = Start-Process -FilePath $installer[0].FullName -ArgumentList "/S /D=$installDir" -Wait -PassThru
if ($p.ExitCode -ne 0) { throw "Instalação silenciosa falhou (código $($p.ExitCode))." }

$exe = @(Get-ChildItem -LiteralPath $installDir -Filter '*.exe' -File | Where-Object { $_.Name -notlike 'uninstall*' })
$uninstaller = Join-Path $installDir 'uninstall.exe'
if ($exe.Count -ne 1) { throw "Esperado 1 programa em $installDir, achei $($exe.Count)." }
if (-not (Test-Path -LiteralPath $uninstaller)) { throw 'Falta o uninstall.exe depois da instalação.' }
$uninstallKey = Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' |
    Where-Object { (Get-ItemProperty -LiteralPath $_.PSPath).InstallLocation -like "*$($installDir.TrimEnd('\'))*" -or (Get-ItemProperty -LiteralPath $_.PSPath).DisplayName -like '*OBD2*' }
if (-not $uninstallKey) { throw 'A entrada "Aplicativos instalados" não foi criada.' }
Write-Host 'OK: instalação silenciosa criou programa, desinstalador e entrada no Windows.'

Test-AppOpens $exe[0].FullName 'Programa instalado'

# ---------- Desinstalação ----------
# _?= impede o desinstalador de copiar-se para a pasta temporária (assim dá para esperar o fim).
$p = Start-Process -FilePath $uninstaller -ArgumentList "/S _?=$installDir" -Wait -PassThru
if ($p.ExitCode -ne 0) { throw "Desinstalação silenciosa falhou (código $($p.ExitCode))." }
# Com _?= o próprio desinstalador não se apaga; o resto tem de ter sumido.
$left = @(Get-ChildItem -LiteralPath $installDir -Recurse -Force -ErrorAction SilentlyContinue | Where-Object { $_.FullName -ne $uninstaller })
if ($left.Count -gt 0) { throw "Sobraram arquivos após desinstalar: $($left.FullName -join ', ')" }
Remove-Item -LiteralPath $uninstaller -Force
$stillKey = Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' |
    Where-Object { (Get-ItemProperty -LiteralPath $_.PSPath).DisplayName -like '*OBD2*' }
if ($stillKey) { throw 'A entrada "Aplicativos instalados" continuou depois de desinstalar.' }
$shortcuts = @(Get-ChildItem -Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Recurse -Filter '*OBD2*' -ErrorAction SilentlyContinue)
$desktop = @(Get-ChildItem -Path ([Environment]::GetFolderPath('Desktop')) -Filter '*OBD2*' -ErrorAction SilentlyContinue)
if ($shortcuts.Count + $desktop.Count -gt 0) { throw "Atalhos sobraram: $(($shortcuts + $desktop).FullName -join ', ')" }
Write-Host 'OK: desinstalação silenciosa não deixou arquivos, atalhos nem registro.'

# ---------- Portátil ----------
$zip = @(Get-ChildItem -LiteralPath $Dist -Filter '*portatil.zip' -File)
if ($zip.Count -ne 1) { throw "Esperado 1 zip portátil em $Dist, achei $($zip.Count)." }
$portDir = Join-Path $work 'Portátil açaí\OBD2 Scanner'
New-Item -ItemType Directory -Force -Path $portDir | Out-Null
Expand-Archive -LiteralPath $zip[0].FullName -DestinationPath $portDir
Test-AppOpens (Join-Path $portDir 'OBD2-Scanner.exe') 'Programa portátil'
$other = @(Get-ChildItem -LiteralPath $work -Directory -Recurse -Force | Where-Object { $_.FullName -notlike "$portDir*" -and $_.Name -like 'OBD2-Scanner-dados' })
if ($other.Count -gt 0) { throw 'O portátil gravou dados fora da própria pasta.' }
if (-not (Test-Path -LiteralPath (Join-Path $portDir 'OBD2-Scanner-dados'))) {
    throw 'O portátil não criou a pasta OBD2-Scanner-dados ao lado do programa.'
}
Write-Host 'OK: portátil abriu e guardou os dados ao lado do programa.'
Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue

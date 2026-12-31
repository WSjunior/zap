# Instala ou atualiza o zap no Windows pelo último release: baixa o pacote, confere o checksum,
# para o zap que roda da pasta de instalação, troca os arquivos, põe a pasta no PATH do usuário,
# cria o atalho do menu Iniciar, liga o zapw servicos na entrada da sessão e o sobe. Na primeira
# instalação, abre a janela com o QR code.
#
# Para quem não usa o terminal, o zap-instalador-windows.exe do release (instalador/zap.iss) faz o
# mesmo na mesma pasta, com o QR code no assistente.
#
#   irm https://raw.githubusercontent.com/WSjunior/zap/main/instalar.ps1 | iex
#
# Outro lugar: $env:PREFIX (o padrão é %LOCALAPPDATA%\Programs\zap). Outro pacote (um .zip já
# baixado ou montado à mão): $env:ZAP_PACOTE, sem conferência de checksum. Sem permissão de
# administrador: tudo fica no perfil do usuário.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$repo = 'WSjunior/zap'
$pacote = 'zap-x86_64-windows'
$base = "https://github.com/$repo/releases/latest/download"

if (-not [Environment]::Is64BitOperatingSystem) {
    throw 'o pacote é só para Windows de 64 bits'
}
$destino = if ($env:PREFIX) { $env:PREFIX } else { Join-Path $env:LOCALAPPDATA 'Programs\zap' }
$bin = Join-Path $destino 'bin'
$zap = Join-Path $bin 'zap.exe'
$zapw = Join-Path $bin 'zapw.exe'
$primeira = -not (Test-Path $zap)

$pasta = Join-Path ([IO.Path]::GetTempPath()) ('zap-' + [guid]::NewGuid())
New-Item -ItemType Directory $pasta | Out-Null
try {
    $zip = Join-Path $pasta "$pacote.zip"
    if ($env:ZAP_PACOTE) {
        Copy-Item $env:ZAP_PACOTE $zip
    } else {
        Write-Host "Baixando o último release de $repo..."
        Invoke-WebRequest "$base/$pacote.zip" -OutFile $zip -UseBasicParsing
        Invoke-WebRequest "$base/$pacote.zip.sha256" -OutFile "$zip.sha256" -UseBasicParsing
        $esperado = ((Get-Content "$zip.sha256" -Raw).Trim() -split '\s+')[0]
        if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne $esperado) {
            throw 'o pacote baixado não confere com o checksum'
        }
    }
    Expand-Archive $zip -DestinationPath $pasta
    $novo = Join-Path $pasta $pacote

    try {
        # Encerramento ordenado: o vigia sai e cada serviço fecha a ligação em andamento e a
        # sessão antes de sair.
        if (-not $primeira) {
            & $zap servicos parar
            if ($LASTEXITCODE) { Write-Warning 'o zap servicos parar falhou; o que sobrou sai à força' }
        }
        # O que ainda roda desta pasta (a bandeja, a janela, o ffmpeg) sai à força. O zap que
        # chamou este script (zap atualizar) fica: o arquivo dele em uso é renomeado abaixo.
        $pai = (Get-CimInstance Win32_Process -Filter "ProcessId = $PID").ParentProcessId
        Get-Process -Name zap, zapw, zap-cliente, ffmpeg, ffprobe -ErrorAction SilentlyContinue |
            Where-Object {
                $_.Id -ne $pai -and $_.Path -and
                $_.Path.StartsWith($destino, [StringComparison]::OrdinalIgnoreCase)
            } |
            Stop-Process -Force -PassThru | Wait-Process -Timeout 15 -ErrorAction SilentlyContinue

        # Os plugins do GStreamer de outra versão não carregam com as DLLs novas: a pasta é trocada
        # inteira. A bin pode ser de uso comum (outro PREFIX): nela, os arquivos são sobrescritos.
        $plugins = Join-Path $destino 'lib\gstreamer-1.0'
        if (Test-Path $plugins) { Remove-Item -Recurse -Force $plugins }
        Get-ChildItem $bin -Filter '*.velho' -ErrorAction SilentlyContinue |
            Remove-Item -Force -ErrorAction SilentlyContinue
        # Um .exe em uso não pode ser sobrescrito nem apagado, mas pode ser renomeado: ele sai
        # na próxima instalação.
        function Tirar-Do-Caminho($caminho) {
            if (Test-Path $caminho) {
                try {
                    Remove-Item -Force $caminho
                } catch {
                    Move-Item -Force $caminho "$caminho.$([guid]::NewGuid().ToString('N')).velho"
                }
            }
        }
        $arquivos = @(Get-ChildItem $novo -Recurse -File |
            ForEach-Object { $_.FullName.Substring($novo.Length + 1) })
        # O que a instalação anterior pôs e o pacote novo não traz sai (uma DLL esquecida na bin
        # seria carregada no lugar da do sistema).
        $manifesto = Join-Path $destino 'zap.arquivos'
        if (Test-Path $manifesto) {
            Get-Content $manifesto | Where-Object { $_ -and $arquivos -notcontains $_ } |
                ForEach-Object { Tirar-Do-Caminho (Join-Path $destino $_) }
        }
        foreach ($relativo in $arquivos) {
            $alvo = Join-Path $destino $relativo
            New-Item -ItemType Directory -Force (Split-Path $alvo) | Out-Null
            Tirar-Do-Caminho $alvo
            Copy-Item (Join-Path $novo $relativo) $alvo
        }
        $arquivos | Set-Content -Encoding UTF8 $manifesto

        # O comando zap no terminal. O PATH fica como está no registro, com as variáveis sem
        # expandir (%USERPROFILE%...), e a mudança é anunciada aos programas abertos.
        $ambiente = Get-Item 'HKCU:\Environment'
        $caminhos = $ambiente.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        if (($caminhos -split ';') -notcontains $bin) {
            $caminhos = (@($caminhos -split ';' | Where-Object { $_ }) + $bin) -join ';'
            Set-ItemProperty 'HKCU:\Environment' -Name Path -Value $caminhos -Type ExpandString
            [Environment]::SetEnvironmentVariable('ZAP_INSTALADO', '1', 'User')
            [Environment]::SetEnvironmentVariable('ZAP_INSTALADO', $null, 'User')
        }

        # A versão em Aplicativos instalados, quando o zap veio pelo instalador (zap.iss).
        $registro = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\zap-WSjunior_is1'
        if (Test-Path $registro) {
            $versao = (Get-Content (Join-Path $destino 'VERSAO') -Raw).Trim().TrimStart('v')
            Set-ItemProperty $registro -Name DisplayVersion -Value $versao
            Set-ItemProperty $registro -Name DisplayName -Value "zap $versao"
        }

        # O atalho do menu Iniciar abre a janela.
        $atalho = Join-Path ([Environment]::GetFolderPath('Programs')) 'zap.lnk'
        $lnk = (New-Object -ComObject WScript.Shell).CreateShortcut($atalho)
        $lnk.TargetPath = $zapw
        $lnk.Arguments = 'abrir'
        $lnk.IconLocation = "$(Join-Path $bin 'zap-cliente.exe'),0"
        $lnk.Description = 'zap'
        $lnk.Save()
    } finally {
        # Mesmo com a troca pela metade, o vigia volta: ele sobe com a sessão e liga os serviços.
        if (Test-Path $zapw) {
            Set-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'zap' `
                -Value "`"$zapw`" servicos"
            Start-Process $zapw -ArgumentList 'servicos'
        }
    }
} finally {
    Remove-Item -Recurse -Force $pasta -ErrorAction SilentlyContinue
}

Write-Host ''
Write-Host "zap $((Get-Content (Join-Path $destino 'VERSAO') -Raw).Trim()) instalado em $bin."
if ($primeira) {
    Start-Process $zapw -ArgumentList 'abrir'
    Write-Host 'A janela abriu: leia o QR code no celular, em Dispositivos conectados.'
    Write-Host 'O comando zap vale nos terminais abertos daqui em diante.'
}

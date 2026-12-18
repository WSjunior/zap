"""Monta o pacote do zap para Windows: os executáveis, os plugins do GStreamer que a janela usa e
só as DLLs que eles importam (lidas da tabela de importação de cada arquivo PE), no layout em que
o GStreamer acha os plugins sozinho (bin/ e lib/gstreamer-1.0/ lado a lado).

    python empacotar_windows.py <prefixo do GStreamer> <pasta dos .exe> <pasta de saída> <versão>

O prefixo é o do conda-forge (o que tem Library/bin e Library/lib/gstreamer-1.0).
"""

import os
import shutil
import struct
import sys
from pathlib import Path

# Plugins da janela: tocar vídeo, GIF e áudio (playbin, decodebin, demuxers e decodificadores),
# a câmera e o codificador H.264 da chamada de vídeo (Media Foundation) e a saída de áudio.
PLUGINS = [
    "app", "audioconvert", "audiofx", "audioparsers", "audioresample", "audiorate",
    "autodetect", "coreelements", "directsound", "id3demux", "isomp4", "jpeg", "libav",
    "matroska", "mediafoundation", "ogg", "pbtypes", "playback", "rawparse",
    "typefindfunctions", "videoconvertscale", "videofilter", "videoparsersbad", "videorate",
    "volume", "vorbis", "wasapi", "wasapi2", "wavparse", "d3d11",
]
EXECUTAVEIS_GST = ["ffmpeg.exe", "ffprobe.exe"]
NOSSOS = ["zap.exe", "zapw.exe", "zap-cliente.exe"]


def importacoes(caminho: Path) -> set[str]:
    """Os nomes das DLLs importadas (normais e com carga adiada), em minúsculas."""
    dados = caminho.read_bytes()
    pe = struct.unpack_from("<I", dados, 0x3C)[0]
    if dados[pe:pe + 4] != b"PE\0\0":
        raise ValueError(f"{caminho} não é PE")
    secoes, opcional = struct.unpack_from("<H12xH", dados, pe + 6)
    inicio_opcional = pe + 24
    magico = struct.unpack_from("<H", dados, inicio_opcional)[0]
    diretorios = inicio_opcional + (112 if magico == 0x20B else 96)
    tabela_secoes = inicio_opcional + opcional

    def deslocamento(rva: int) -> int | None:
        for i in range(secoes):
            base = tabela_secoes + i * 40
            tamanho_virtual, endereco, tamanho_bruto, bruto = struct.unpack_from("<IIII", dados, base + 8)
            if endereco <= rva < endereco + max(tamanho_virtual, tamanho_bruto):
                return rva - endereco + bruto
        return None

    def texto(rva: int) -> str:
        inicio = deslocamento(rva)
        fim = dados.index(b"\0", inicio)
        return dados[inicio:fim].decode("ascii").lower()

    nomes = set()
    for indice, tamanho_registro, campo in ((1, 20, 12), (13, 32, 4)):
        rva = struct.unpack_from("<I", dados, diretorios + indice * 8)[0]
        if not rva:
            continue
        posicao = deslocamento(rva)
        while posicao is not None:
            registro = dados[posicao:posicao + tamanho_registro]
            if registro == bytes(tamanho_registro):
                break
            nome = struct.unpack_from("<I", registro, campo)[0]
            if nome:
                nomes.add(texto(nome))
            posicao += tamanho_registro
    return nomes


def do_sistema(nome: str) -> bool:
    """Se o Windows já traz a DLL com esse nome (a `icuuc.dll` da ICU do sistema, que o
    `zap-cliente` usa): a do conda, de outra versão, tomaria o lugar dela e faltariam funções. O
    runtime do VC++ vai sempre, porque pode faltar num Windows novo. As `api-ms-win-*` são nomes
    que o próprio Windows resolve, sem procurar arquivo."""
    if nome.startswith("api-ms-win-"):
        return True
    if nome.startswith(("vcruntime", "msvcp", "concrt")):
        return False
    return (Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / nome).is_file()


def fechamento(inicio: list[Path], bin_gst: Path) -> set[Path]:
    """As DLLs do GStreamer que `inicio` importa, direta ou indiretamente. As que não estão em
    `bin_gst`, ou que o Windows já traz, são do sistema e ficam de fora."""
    disponiveis = {
        p.name.lower(): p for p in bin_gst.glob("*.dll") if not do_sistema(p.name.lower())
    }
    vistas: set[Path] = set()
    pendentes = list(inicio)
    while pendentes:
        atual = pendentes.pop()
        for nome in importacoes(atual):
            dll = disponiveis.get(nome)
            if dll and dll not in vistas:
                vistas.add(dll)
                pendentes.append(dll)
    return vistas


def main() -> None:
    prefixo, exes, saida, versao = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4]
    bin_gst = prefixo / "Library" / "bin"
    plugins_gst = prefixo / "Library" / "lib" / "gstreamer-1.0"
    if saida.exists():
        shutil.rmtree(saida)
    bin_saida = saida / "bin"
    plugins_saida = saida / "lib" / "gstreamer-1.0"
    bin_saida.mkdir(parents=True)
    plugins_saida.mkdir(parents=True)

    plugins = []
    for nome in PLUGINS:
        arquivo = plugins_gst / f"gst{nome}.dll"
        if arquivo.is_file():
            plugins.append(arquivo)
        else:
            sys.exit(f"plugin {nome} ausente em {plugins_gst}")
    nossos = [exes / nome for nome in NOSSOS]
    do_gst = [bin_gst / nome for nome in EXECUTAVEIS_GST]
    dlls = fechamento(nossos + do_gst + plugins, bin_gst)

    for arquivo in nossos + do_gst + sorted(dlls):
        shutil.copy2(arquivo, bin_saida)
    for arquivo in plugins:
        shutil.copy2(arquivo, plugins_saida)
    (saida / "VERSAO").write_text(versao + "\n")
    total = sum(p.stat().st_size for p in saida.rglob("*") if p.is_file())
    print(f"{len(dlls)} DLLs, {len(plugins)} plugins, {total / 2**20:.0f} MB em {saida}")


if __name__ == "__main__":
    main()

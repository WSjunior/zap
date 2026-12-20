"""Falha se o executável importa DLL que o Windows não traz (o vcruntime140.dll, uma do GStreamer).

    python dll_fora_do_windows.py <executável>
"""

import sys
from pathlib import Path

from empacotar_windows import do_sistema, importacoes


def main() -> None:
    exe = Path(sys.argv[1])
    fora = sorted(nome for nome in importacoes(exe) if not do_sistema(nome))
    if fora:
        sys.exit(f"{exe} importa DLL fora do Windows: {', '.join(fora)}")
    print(f"{exe}: só DLLs do Windows")


if __name__ == "__main__":
    main()

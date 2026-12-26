//! HTTP/1.1 mínimo sobre qualquer `Read`/`Write`: escreve o pedido e lê a resposta, com corpo
//! por `Content-Length`, `chunked` (como o serviço manda o SSE) ou até a conexão fechar.
//!
//! Cada pedido usa uma conexão própria (`Connection: close`): sem reaproveitar conexão, não há
//! pedido reenviado por uma conexão velha que o servidor já fechou.

use std::io::{self, BufRead, Read, Write};

/// Teto da seção de cabeçalhos da resposta.
const LIMITE_CABECALHO: u64 = 64 << 10;
/// Teto de um corpo lido inteiro: a maior mídia do WhatsApp (100 MB) com folga.
pub(crate) const LIMITE_CORPO: u64 = 256 << 20;

/// Método HTTP de um pedido do cliente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Metodo {
    Get,
    Post,
}

/// O maior corpo que vai na mesma escrita do cabeçalho; mídia e foto vão à parte, sem cópia.
const CORPO_JUNTO: usize = 4096;

/// Pedido HTTP: rota com a query, tipo do corpo e corpo.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pedido<'a> {
    pub(crate) metodo: Metodo,
    pub(crate) rota: &'a str,
    /// `Content-Type` do corpo; só vai no `POST`.
    pub(crate) tipo: &'a str,
    pub(crate) corpo: &'a [u8],
}

/// Resposta lida inteira.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resposta {
    pub(crate) status: u16,
    pub(crate) corpo: Vec<u8>,
}

/// Status e forma do corpo de uma resposta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cabecalho {
    pub(crate) status: u16,
    pub(crate) enquadramento: Enquadramento,
}

/// Como o corpo da resposta termina.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Enquadramento {
    Tamanho(u64),
    Chunked,
    AteFechar,
}

/// Corpo de uma resposta, lido conforme o [`Enquadramento`]. Corpo que termina antes do
/// tamanho anunciado falha com `UnexpectedEof`.
#[derive(Debug)]
pub(crate) enum Corpo<R> {
    Tamanho { leitor: R, restante: u64 },
    Chunked { leitor: R, restante: u64, fim: bool },
    AteFechar(R),
}

impl Pedido<'_> {
    /// `GET` sem corpo.
    pub(crate) fn get(rota: &str) -> Pedido<'_> {
        Pedido {
            metodo: Metodo::Get,
            rota,
            tipo: "",
            corpo: &[],
        }
    }

    /// `POST` com corpo do tipo `tipo`.
    pub(crate) fn post<'a>(rota: &'a str, tipo: &'a str, corpo: &'a [u8]) -> Pedido<'a> {
        Pedido {
            metodo: Metodo::Post,
            rota,
            tipo,
            corpo,
        }
    }
}

impl<R: BufRead> Corpo<R> {
    /// Começa a ler o corpo que vem depois do cabeçalho.
    pub(crate) fn new(leitor: R, enquadramento: Enquadramento) -> Self {
        match enquadramento {
            Enquadramento::Tamanho(restante) => Self::Tamanho { leitor, restante },
            Enquadramento::Chunked => Self::Chunked {
                leitor,
                restante: 0,
                fim: false,
            },
            Enquadramento::AteFechar => Self::AteFechar(leitor),
        }
    }
}

impl<R: BufRead> Read for Corpo<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        match self {
            Self::Tamanho { leitor, restante } => ler_parte(leitor, restante, buf),
            Self::Chunked {
                leitor,
                restante,
                fim,
            } => {
                if *fim {
                    return Ok(0);
                }
                if *restante == 0 {
                    *restante = ler_tamanho_do_pedaco(leitor)?;
                    if *restante == 0 {
                        pular_trailer(leitor)?;
                        *fim = true;
                        return Ok(0);
                    }
                }
                let lidos = ler_parte(leitor, restante, buf)?;
                // O CRLF que fecha o pedaço vem junto com ele; o tamanho do próximo só se lê
                // no próximo `read`, para o SSE não esperar o evento seguinte.
                if *restante == 0 && !ler_linha(leitor, 2)?.is_empty() {
                    return Err(invalido("pedaço chunked sem CRLF no fim"));
                }
                Ok(lidos)
            }
            Self::AteFechar(leitor) => leitor.read(buf),
        }
    }
}

/// Escreve o pedido inteiro e esvazia o buffer.
///
/// # Errors
///
/// Erro de escrita da conexão.
pub(crate) fn escrever_pedido(saida: &mut impl Write, pedido: &Pedido<'_>) -> io::Result<()> {
    let metodo = match pedido.metodo {
        Metodo::Get => "GET",
        Metodo::Post => "POST",
    };
    let mut cabecalho = format!(
        "{metodo} {} HTTP/1.1\r\nHost: zap\r\nConnection: close\r\n",
        pedido.rota
    );
    if pedido.metodo == Metodo::Post {
        if !pedido.tipo.is_empty() {
            cabecalho.push_str(&format!("Content-Type: {}\r\n", pedido.tipo));
        }
        cabecalho.push_str(&format!("Content-Length: {}\r\n", pedido.corpo.len()));
    }
    cabecalho.push_str("\r\n");
    let mut inicio = cabecalho.into_bytes();
    // Numa escrita só: a rota que não lê o corpo pode responder e fechar assim que recebe o
    // cabeçalho, e a segunda escrita falharia com o pedido já atendido.
    let junto = pedido.corpo.len() <= CORPO_JUNTO;
    if junto {
        inicio.extend_from_slice(pedido.corpo);
    }
    saida.write_all(&inicio)?;
    if !junto {
        saida.write_all(pedido.corpo)?;
    }
    saida.flush()
}

/// Lê a resposta inteira: cabeçalho e corpo.
///
/// # Errors
///
/// Erro de leitura da conexão; `InvalidData` para resposta que não é HTTP/1.x, cabeçalho ou
/// corpo acima do teto e `chunked` malformado; `UnexpectedEof` para corpo truncado.
pub(crate) fn ler_resposta(leitor: &mut impl BufRead) -> io::Result<Resposta> {
    let cabecalho = ler_cabecalho(leitor)?;
    let mut corpo = Vec::new();
    Corpo::new(&mut *leitor, cabecalho.enquadramento)
        .take(LIMITE_CORPO + 1)
        .read_to_end(&mut corpo)?;
    if corpo.len() as u64 > LIMITE_CORPO {
        return Err(invalido("corpo da resposta acima do teto"));
    }
    Ok(Resposta {
        status: cabecalho.status,
        corpo,
    })
}

/// Lê a linha de status e os cabeçalhos, até a linha vazia.
///
/// # Errors
///
/// Os de [`ler_resposta`] para o cabeçalho.
pub(crate) fn ler_cabecalho(leitor: &mut impl BufRead) -> io::Result<Cabecalho> {
    let mut usado = 0;
    let status_linha = ler_linha_do_cabecalho(leitor, &mut usado)?;
    let status = status_linha
        .strip_prefix("HTTP/1.")
        .and_then(|resto| resto.split_whitespace().nth(1))
        .and_then(|codigo| codigo.parse::<u16>().ok())
        .ok_or_else(|| invalido("resposta não é HTTP/1.x"))?;
    let mut tamanho = None;
    let mut chunked = false;
    loop {
        let linha = ler_linha_do_cabecalho(leitor, &mut usado)?;
        if linha.is_empty() {
            break;
        }
        let Some((nome, valor)) = linha.split_once(':') else {
            return Err(invalido("cabeçalho sem dois-pontos"));
        };
        let valor = valor.trim();
        if nome.eq_ignore_ascii_case("content-length") {
            let n = valor
                .parse::<u64>()
                .map_err(|_| invalido("Content-Length inválido"))?;
            tamanho = Some(n);
        } else if nome.eq_ignore_ascii_case("transfer-encoding") {
            chunked = valor.to_ascii_lowercase().contains("chunked");
        }
    }
    let enquadramento = match (chunked, tamanho) {
        (true, _) => Enquadramento::Chunked,
        (false, Some(n)) => Enquadramento::Tamanho(n),
        (false, None) => Enquadramento::AteFechar,
    };
    Ok(Cabecalho {
        status,
        enquadramento,
    })
}

/// Lê uma linha do cabeçalho, somando o que ela gastou do teto da seção.
fn ler_linha_do_cabecalho(leitor: &mut impl BufRead, usado: &mut u64) -> io::Result<String> {
    let linha = ler_linha(leitor, LIMITE_CABECALHO.saturating_sub(*usado))?;
    *usado += linha.len() as u64 + 2;
    Ok(linha)
}

/// Lê até `restante` bytes do corpo; o fim da conexão antes disso é corpo truncado.
fn ler_parte(leitor: &mut impl Read, restante: &mut u64, buf: &mut [u8]) -> io::Result<usize> {
    if *restante == 0 {
        return Ok(0);
    }
    let maximo = buf
        .len()
        .min(usize::try_from(*restante).unwrap_or(usize::MAX));
    let lidos = leitor.read(&mut buf[..maximo])?;
    if lidos == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "a conexão fechou antes do fim do corpo",
        ));
    }
    *restante -= lidos as u64;
    Ok(lidos)
}

/// Tamanho em hexa de um pedaço `chunked`, sem as extensões depois do `;`.
fn ler_tamanho_do_pedaco(leitor: &mut impl BufRead) -> io::Result<u64> {
    let linha = ler_linha(leitor, 1024)?;
    let hexa = linha.split(';').next().unwrap_or_default().trim();
    u64::from_str_radix(hexa, 16).map_err(|_| invalido("tamanho de pedaço chunked inválido"))
}

/// Pula os cabeçalhos depois do último pedaço, até a linha vazia.
fn pular_trailer(leitor: &mut impl BufRead) -> io::Result<()> {
    while !ler_linha(leitor, LIMITE_CABECALHO)?.is_empty() {}
    Ok(())
}

/// Lê uma linha terminada em `\n`, de até `limite` bytes, sem o `\r\n` do fim.
fn ler_linha(leitor: &mut impl BufRead, limite: u64) -> io::Result<String> {
    let mut linha = Vec::new();
    leitor.by_ref().take(limite).read_until(b'\n', &mut linha)?;
    if linha.last() != Some(&b'\n') {
        if linha.len() as u64 == limite {
            return Err(invalido("linha acima do teto"));
        }
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "a conexão fechou no meio de uma linha",
        ));
    }
    linha.pop();
    if linha.last() == Some(&b'\r') {
        linha.pop();
    }
    String::from_utf8(linha).map_err(|_| invalido("linha que não é UTF-8"))
}

fn invalido(motivo: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, motivo)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn resposta(bruta: &str) -> io::Result<Resposta> {
        ler_resposta(&mut Cursor::new(bruta.as_bytes().to_vec()))
    }

    /// O servidor que responde e fecha logo depois de receber alguma coisa.
    struct FechaDepoisDaPrimeira(Vec<u8>);

    impl Write for FechaDepoisDaPrimeira {
        fn write(&mut self, dados: &[u8]) -> io::Result<usize> {
            if !self.0.is_empty() {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.0.extend_from_slice(dados);
            Ok(dados.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn pedido_pequeno_chega_inteiro_a_quem_responde_sem_ler_o_corpo() {
        let mut saida = FechaDepoisDaPrimeira(Vec::new());
        escrever_pedido(
            &mut saida,
            &Pedido::post("/api/desconectar", "application/json", b"{}"),
        )
        .expect("o servidor fechou no meio do pedido");
        assert!(saida.0.ends_with(b"\r\n\r\n{}"));
    }

    #[test]
    fn escreve_post_com_tamanho_e_get_sem_corpo() {
        let mut saida = Vec::new();
        escrever_pedido(
            &mut saida,
            &Pedido::post("/enviar", "application/json", br#"{"para":"g"}"#),
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(saida).unwrap(),
            "POST /enviar HTTP/1.1\r\nHost: zap\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: 12\r\n\r\n{\"para\":\"g\"}"
        );
        let mut saida = Vec::new();
        escrever_pedido(&mut saida, &Pedido::get("/status")).unwrap();
        assert_eq!(
            String::from_utf8(saida).unwrap(),
            "GET /status HTTP/1.1\r\nHost: zap\r\nConnection: close\r\n\r\n"
        );
    }

    #[test]
    fn le_corpo_com_content_length_e_para_no_tamanho() {
        let r = resposta(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 18\r\n\r\n{\"conectado\":true}sobra",
        )
        .unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.corpo, br#"{"conectado":true}"#);
    }

    #[test]
    fn le_corpo_chunked_com_extensao_e_trailer() {
        let r = resposta(
            "HTTP/1.1 502 Bad Gateway\r\nTransfer-Encoding: chunked\r\n\r\n4;x=y\r\n{\"er\r\nA\r\nro\":\"sem\"}\r\n0\r\nX-Fim: 1\r\n\r\n",
        )
        .unwrap();
        assert_eq!(r.status, 502);
        assert_eq!(String::from_utf8(r.corpo).unwrap(), r#"{"erro":"sem"}"#);
    }

    #[test]
    fn le_corpo_ate_fechar_sem_tamanho() {
        let r = resposta("HTTP/1.0 404 Not Found\r\n\r\nnão achei\n").unwrap();
        assert_eq!(r.status, 404);
        assert_eq!(String::from_utf8(r.corpo).unwrap(), "não achei\n");
    }

    #[test]
    fn corpo_truncado_falha() {
        let erro = resposta("HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc").unwrap_err();
        assert_eq!(erro.kind(), io::ErrorKind::UnexpectedEof);
        let erro =
            resposta("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nab").unwrap_err();
        assert_eq!(erro.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn resposta_que_nao_e_http_falha() {
        for bruta in [
            "SSH-2.0-OpenSSH\r\n\r\n",
            "HTTP/1.1 abc\r\n\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: dez\r\n\r\n",
        ] {
            let erro = resposta(bruta).unwrap_err();
            assert_eq!(erro.kind(), io::ErrorKind::InvalidData, "{bruta:?}");
        }
    }

    #[test]
    fn cabecalho_sem_fim_falha() {
        let erro = resposta("HTTP/1.1 200 OK\r\nContent-Length: 1\r\n").unwrap_err();
        assert_eq!(erro.kind(), io::ErrorKind::UnexpectedEof);
    }
}

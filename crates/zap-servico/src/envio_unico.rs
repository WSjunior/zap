//! O envio que sai uma vez só por chave, reservada no histórico antes de a mensagem sair: o
//! `POST /enviar` com `chave` e as respostas do agente.

use axum::http::StatusCode;
use axum::response::Response;
use sha2::{Digest, Sha256};

use zap_api::{PedidoEnvio, RespostaEnvio, RespostaEnvioUnico};
use zap_historico::{ErroHistorico, ReservaResposta, RespostaAgente};
use zap_regras::midia::hexadecimal;

use crate::acoes::ErroAcao;
use crate::erro::ErroServico;
use crate::servico::Servico;
use crate::servidor::erros::{self, falhar_socket, json_socket};
use crate::tarefa::aguardar;

/// Tamanho máximo, em bytes, da chave de um envio e de uma opção de aprovação.
pub(crate) const MAXIMO_CHAVE: usize = 200;

/// Caracteres da descrição de um envio guardados para o painel.
const MAXIMO_DESCRICAO: usize = 500;

/// Estado gravado do envio confirmado.
const ENVIADA: &str = "enviada";

/// Reserva a `chave` como incerta para o `pedido` e devolve o pedido com a reserva: só a reserva
/// nova envia.
///
/// # Errors
///
/// [`ErroHistorico::RespostaReutilizada`] quando a chave já serviu a outro pedido, e as falhas do
/// histórico.
pub(crate) async fn reservar(
    servico: &Servico,
    chave: &str,
    pedido: PedidoEnvio,
) -> Result<(PedidoEnvio, ReservaResposta), ErroServico> {
    // O pedido de arquivo chega a 133 MB de base64: o resumo roda fora da thread assíncrona.
    let (pedido, resumido) = aguardar(tokio::task::spawn_blocking(move || {
        let resumido = resumo(&pedido);
        (pedido, resumido)
    }))
    .await;
    let descricao = if pedido.tipo == "aprovacao" {
        "[Aprovação]".to_owned()
    } else {
        pedido.texto.chars().take(MAXIMO_DESCRICAO).collect()
    };
    let descricao = format!("{}: {} {descricao}", pedido.tipo, pedido.nome);
    let agora = servico.relogio().agora();
    let (chave, para) = (chave.to_owned(), pedido.para.clone());
    let reserva = servico
        .banco()
        .usar(move |h| h.reservar_resposta_agente(&chave, &resumido, &para, &descricao, agora))
        .await?;
    Ok((pedido, reserva))
}

/// Atende o `POST /enviar` com `chave`: reserva, envia com `enviar` e grava o resultado.
///
/// A falha que com certeza não deixou a mensagem sair solta a chave e responde 4xx ou 503; a que
/// pode ter deixado mantém a chave incerta e responde 502. O envio e a gravação rodam numa tarefa
/// própria: quem pediu pode desistir no meio sem perder o resultado.
pub(crate) async fn atender<F>(
    servico: &Servico,
    mut pedido: PedidoEnvio,
    enviar: impl FnOnce(PedidoEnvio) -> F + Send + 'static,
) -> Response
where
    F: Future<Output = Result<RespostaEnvio, ErroAcao>> + Send,
{
    let chave = std::mem::take(&mut pedido.chave);
    if chave.trim().is_empty() || chave.len() > MAXIMO_CHAVE {
        return falhar_socket(StatusCode::BAD_REQUEST, "chave de envio inválida");
    }
    let (pedido, reserva) = match reservar(servico, &chave, pedido).await {
        Ok(reservado) => reservado,
        Err(erro @ ErroServico::Historico(ErroHistorico::RespostaReutilizada)) => {
            return falhar_socket(StatusCode::CONFLICT, erro.to_string());
        }
        Err(erro) => return falhar_socket(StatusCode::SERVICE_UNAVAILABLE, erro.to_string()),
    };
    if !reserva.nova {
        return json_socket(StatusCode::OK, &repetida(servico, reserva.resposta));
    }
    let servico = servico.clone();
    aguardar(tokio::spawn(async move {
        let resultado = enviar(pedido).await;
        gravar(&servico, chave, &resultado).await;
        match resultado {
            Ok(resposta) => json_socket(
                StatusCode::OK,
                &RespostaEnvioUnico {
                    id: resposta.id,
                    em: resposta.em,
                    estado: ENVIADA.to_owned(),
                    repetida: false,
                },
            ),
            Err(erro) => falha(&erro),
        }
    }))
    .await
}

/// O primeiro envio da chave repetida.
fn repetida(servico: &Servico, resposta: RespostaAgente) -> RespostaEnvioUnico {
    if resposta.estado == ENVIADA {
        RespostaEnvioUnico {
            id: resposta.id,
            em: servico.horario(resposta.em),
            estado: resposta.estado,
            repetida: true,
        }
    } else {
        RespostaEnvioUnico {
            estado: "incerta".to_owned(),
            repetida: true,
            ..RespostaEnvioUnico::default()
        }
    }
}

/// Grava o resultado na reserva, ou a solta quando a mensagem com certeza não saiu. Se a gravação
/// falhar, a chave continua incerta e não envia de novo.
async fn gravar(servico: &Servico, chave: String, resultado: &Result<RespostaEnvio, ErroAcao>) {
    let agora = servico.relogio().agora().as_second();
    let registro = match resultado {
        Ok(resposta) => Some(RespostaAgente {
            estado: ENVIADA.to_owned(),
            id: resposta.id.clone(),
            em: segundos(&resposta.em).unwrap_or(agora),
            erro: String::new(),
        }),
        Err(erro) if erro.pode_ter_saido() => Some(RespostaAgente {
            estado: "incerto".to_owned(),
            erro: erro.to_string(),
            ..RespostaAgente::default()
        }),
        Err(_) => None,
    };
    let gravado = servico
        .banco()
        .usar(move |h| match registro {
            Some(registro) => h.registrar_resposta_agente(&chave, &registro),
            None => h.liberar_resposta_agente(&chave),
        })
        .await;
    if let Err(erro) = gravado {
        log::warn!("o resultado do envio com chave não foi gravado: {erro}");
    }
}

/// A falha do envio: 502 só quando a mensagem pode ter saído.
fn falha(erro: &ErroAcao) -> Response {
    let status = match erros::status_da_acao(erro) {
        _ if erro.pode_ter_saido() => StatusCode::BAD_GATEWAY,
        StatusCode::BAD_GATEWAY => StatusCode::SERVICE_UNAVAILABLE,
        status => status,
    };
    if status.is_server_error() {
        log::warn!("envio com chave falhou: {erro}");
    }
    falhar_socket(status, erro.to_string())
}

/// O instante RFC 3339 em segundos Unix.
pub(crate) fn segundos(horario: &str) -> Option<i64> {
    horario
        .parse::<jiff::Timestamp>()
        .ok()
        .map(jiff::Timestamp::as_second)
}

/// O SHA-256 em hexadecimal do pedido em JSON, com `<`, `>`, `&` e os separadores de linha e
/// parágrafo escapados: a mesma chave com outro pedido é recusada. O JSON vai direto ao SHA-256,
/// sem uma segunda cópia do arquivo do pedido.
fn resumo(pedido: &PedidoEnvio) -> String {
    let mut escritor = EscritorGo::default();
    // A escrita no SHA-256 não falha, e o pedido serializa sempre.
    let _ = serde_json::to_writer(&mut escritor, pedido);
    escritor.resumo()
}

/// Escreve o JSON no SHA-256 com `<`, `>`, `&`, U+2028 e U+2029 escapados em `\uXXXX`. Os
/// separadores U+2028 e U+2029 (`E2 80 A8` e `E2 80 A9`) podem vir partidos entre duas escritas:
/// o começo fica em `pendente` até a sequência se decidir.
#[derive(Default)]
struct EscritorGo {
    hash: Sha256,
    pendente: Vec<u8>,
}

impl EscritorGo {
    fn resumo(mut self) -> String {
        self.hash.update(&self.pendente);
        hexadecimal(&self.hash.finalize())
    }

    /// Continua a sequência começada por `E2`: o separador vira `\u2028` ou `\u2029`; qualquer
    /// outro caractere segue como veio (o JSON é UTF-8 válido, então o byte seguinte a `E2` é de
    /// continuação e nunca começa outra sequência).
    fn continuar(&mut self, byte: u8) {
        self.pendente.push(byte);
        match self.pendente.as_slice() {
            [0xE2, 0x80] => {}
            [0xE2, 0x80, 0xA8] => {
                self.hash.update(b"\\u2028");
                self.pendente.clear();
            }
            [0xE2, 0x80, 0xA9] => {
                self.hash.update(b"\\u2029");
                self.pendente.clear();
            }
            outros => {
                self.hash.update(outros);
                self.pendente.clear();
            }
        }
    }
}

impl std::io::Write for EscritorGo {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut resto = bytes;
        while let Some((&primeiro, depois)) = resto.split_first() {
            if !self.pendente.is_empty() {
                self.continuar(primeiro);
                resto = depois;
                continue;
            }
            let Some(posicao) = resto
                .iter()
                .position(|b| matches!(b, b'<' | b'>' | b'&' | 0xE2))
            else {
                self.hash.update(resto);
                break;
            };
            self.hash.update(&resto[..posicao]);
            match resto[posicao] {
                b'<' => self.hash.update(b"\\u003c"),
                b'>' => self.hash.update(b"\\u003e"),
                b'&' => self.hash.update(b"\\u0026"),
                inicio => self.pendente.push(inicio),
            }
            resto = &resto[posicao + 1..];
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumo_e_o_sha256_do_json_do_go() {
        let pedido = PedidoEnvio {
            para: "5511999999999@s.whatsapp.net".to_owned(),
            texto: "a<b>&c".to_owned(),
            tipo: "texto".to_owned(),
            origem: "aviso".to_owned(),
            agente: "Hermes".to_owned(),
            ..PedidoEnvio::default()
        };
        // Com os escapes, o JSON fica
        // {"para":"5511999999999@s.whatsapp.net","texto":"a\u003cb\u003e\u0026c","tipo":"texto","origem":"aviso","agente":"Hermes"},
        // e o SHA-256 dele em hexadecimal é este valor.
        let esperado = "da2f8ab4113dc85ade2b442a5558fa598aaf80c2e9448becfb6fad999914b453";
        assert_eq!(resumo(&pedido), esperado);
    }

    /// O pedido de arquivo com os separadores de linha e parágrafo, `<`, `>`, `&` e um caractere
    /// de três bytes que começa como eles (✓, `E2 9C 93`).
    fn pedido_com_escapes() -> PedidoEnvio {
        PedidoEnvio {
            para: "5511999999999@s.whatsapp.net".to_owned(),
            texto: "linha\u{2028}parágrafo\u{2029}fim <ok> & ✓".to_owned(),
            tipo: "documento".to_owned(),
            origem: "aviso".to_owned(),
            agente: "Hermes".to_owned(),
            arquivo: "Y29udGV1ZG8=".to_owned(),
            mime: "text/plain".to_owned(),
            nome: "teste.txt".to_owned(),
            ..PedidoEnvio::default()
        }
    }

    /// Com os escapes, o JSON fica
    /// {"para":"5511999999999@s.whatsapp.net","texto":"linha\u2028parágrafo\u2029fim \u003cok\u003e \u0026 ✓","tipo":"documento","origem":"aviso","agente":"Hermes","arquivo":"Y29udGV1ZG8=","mime":"text/plain","nome":"teste.txt"},
    /// e o SHA-256 dele é este.
    const RESUMO_DO_GO: &str = "212f87b99498fbe40c35c403178a3d190f2c6dfc1e6c89e5b7002637456b2ddd";

    #[test]
    fn resumo_escapa_os_separadores_como_o_go() {
        assert_eq!(resumo(&pedido_com_escapes()), RESUMO_DO_GO);
    }

    #[test]
    fn escritor_go_junta_os_escapes_partidos_entre_escritas() {
        use std::io::Write as _;

        let json = serde_json::to_vec(&pedido_com_escapes()).expect("serializar");
        let mut escritor = EscritorGo::default();
        for byte in &json {
            escritor
                .write_all(std::slice::from_ref(byte))
                .expect("escrever");
        }
        assert_eq!(escritor.resumo(), RESUMO_DO_GO);
    }
}

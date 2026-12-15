//! O começo de uma mídia, sem baixar o resto: é de onde sai a prévia do vídeo, como no WhatsApp Web
//! (`WAWebGetMediaDownloadByterange`).

use aes::Aes256;
use cbc::cipher::{BlockModeDecrypt as _, KeyIvInit as _, block_padding::NoPadding};
use whatsapp_rust::download::{Downloadable, MediaRoute};
use whatsapp_rust::http::{HttpClient, HttpRequest};
use whatsapp_rust::wacore::download::{DownloadUtils, MediaDecryption};

use zap_motor_contrato::ErroMotor;

/// O pedido vai em blocos de 64 KiB, como o do WhatsApp Web.
const BLOCO_PEDIDO: u64 = 64 * 1024;

/// Bloco da cifra: só se decifra múltiplo dele.
const BLOCO_CIFRA: usize = 16;

/// O começo da mídia em claro: `bytes` arredondados para cima até o bloco, ou ela inteira. Um
/// servidor que falha passa a vez ao próximo da rota; mídia vencida volta na hora, porque vale para
/// todos.
///
/// # Errors
///
/// [`ErroMotor::MidiaVencida`] com 403, 404 ou 410; [`ErroMotor::ReferenciaInvalida`] na mensagem
/// sem os dados da mídia; a falha do último servidor, nos outros casos.
pub(crate) async fn baixar_inicio(
    http: &dyn HttpClient,
    midia: &dyn Downloadable,
    rota: &MediaRoute,
    bytes: u64,
) -> Result<Vec<u8>, ErroMotor> {
    let pedidos = DownloadUtils::prepare_download_requests(midia, rota)
        .map_err(|erro| ErroMotor::Motor(format!("preparando o começo da mídia: {erro}")))?;
    let querido = bytes.max(1).div_ceil(BLOCO_PEDIDO) * BLOCO_PEDIDO;
    let faixa = format!("bytes=0-{}", querido - 1);
    let mut falha = ErroMotor::ReferenciaInvalida("mídia sem servidor de onde baixar");
    for pedido in pedidos {
        let MediaDecryption::Encrypted {
            media_key,
            media_type,
        } = pedido.decryption
        else {
            return Err(ErroMotor::ReferenciaInvalida("mídia sem cifra"));
        };
        let resposta = http
            .execute(HttpRequest::get(pedido.url).with_header("Range", faixa.as_str()))
            .await;
        match resposta {
            Ok(resposta) if matches!(resposta.status_code, 200 | 206) => {
                let mut dados = resposta.body;
                dados.truncate(usize::try_from(querido).unwrap_or(usize::MAX));
                let (iv, chave, _) = DownloadUtils::get_media_keys(&media_key, media_type)
                    .map_err(|erro| ErroMotor::Motor(format!("chaves da mídia: {erro}")))?;
                return decifrar(dados, &iv, &chave, midia.file_length());
            }
            Ok(resposta) => {
                falha = ErroMotor::de_recusa_midia(
                    resposta.status_code,
                    "o servidor recusou o começo da mídia",
                );
                if matches!(falha, ErroMotor::MidiaVencida) {
                    return Err(falha);
                }
            }
            Err(erro) if erro.is_timeout() => falha = ErroMotor::PrazoEsgotado,
            Err(erro) => falha = ErroMotor::Motor(format!("baixando o começo da mídia: {erro}")),
        }
    }
    Err(falha)
}

/// Decifra os blocos inteiros. No fim do arquivo vêm também o preenchimento e a assinatura, que o
/// `tamanho` da mídia deixa de fora.
fn decifrar(
    mut dados: Vec<u8>,
    iv: &[u8; 16],
    chave: &[u8; 32],
    tamanho: Option<u64>,
) -> Result<Vec<u8>, ErroMotor> {
    dados.truncate(dados.len() / BLOCO_CIFRA * BLOCO_CIFRA);
    cbc::Decryptor::<Aes256>::new(chave.into(), iv.into())
        .decrypt_padded::<NoPadding>(&mut dados)
        .map_err(|erro| ErroMotor::Motor(format!("decifrando o começo da mídia: {erro}")))?;
    if let Some(tamanho) = tamanho {
        dados.truncate(usize::try_from(tamanho).unwrap_or(usize::MAX));
    }
    Ok(dados)
}

#[cfg(test)]
mod testes {
    use std::sync::Mutex;

    use whatsapp_rust::async_trait;
    use whatsapp_rust::download::{MediaRoute, MediaType};
    use whatsapp_rust::http::{HttpClient, HttpError, HttpRequest, HttpResponse};
    use whatsapp_rust::wacore::upload::encrypt_media_with_key;

    use waproto::whatsapp as wa;
    use zap_motor_contrato::ErroMotor;

    use super::baixar_inicio;

    const CHAVE: [u8; 32] = [7; 32];

    /// Um CDN com um arquivo só: responde a faixa pedida ou o código de recusa.
    struct Cdn {
        arquivo: Vec<u8>,
        recusas: Mutex<Vec<u16>>,
        ignora_faixa: bool,
        faixas: Mutex<Vec<String>>,
    }

    impl Cdn {
        fn com(conteudo: &[u8]) -> Self {
            let cifrada =
                encrypt_media_with_key(conteudo, MediaType::Video, Some(&CHAVE)).expect("cifrar");
            Self {
                arquivo: cifrada.data_to_upload,
                recusas: Mutex::default(),
                ignora_faixa: false,
                faixas: Mutex::default(),
            }
        }

        fn faixas(&self) -> Vec<String> {
            self.faixas.lock().expect("trava").clone()
        }
    }

    #[async_trait]
    impl HttpClient for Cdn {
        async fn execute(&self, pedido: HttpRequest) -> Result<HttpResponse, HttpError> {
            let faixa = pedido.headers.get("Range").cloned().unwrap_or_default();
            self.faixas.lock().expect("trava").push(faixa.clone());
            if let Some(codigo) = self.recusas.lock().expect("trava").pop() {
                return Ok(HttpResponse::new(codigo, b"recusado".to_vec()));
            }
            if self.ignora_faixa {
                return Ok(HttpResponse::new(200, self.arquivo.clone()));
            }
            let ultimo: usize = faixa
                .strip_prefix("bytes=0-")
                .and_then(|n| n.parse().ok())
                .expect("faixa desde o começo");
            let fim = self.arquivo.len().min(ultimo + 1);
            Ok(HttpResponse::new(206, self.arquivo[..fim].to_vec()))
        }
    }

    fn video(tamanho: usize) -> wa::message::VideoMessage {
        let mut video = wa::message::VideoMessage::default();
        video.direct_path = Some("/v/video".to_owned());
        video.media_key = Some(CHAVE.to_vec());
        video.file_enc_sha256 = Some(vec![1; 32]);
        video.file_length = Some(tamanho as u64);
        video
    }

    /// Conteúdo em que cada trecho é diferente do vizinho.
    fn conteudo(tamanho: usize) -> Vec<u8> {
        (0..tamanho).map(|i| (i % 251) as u8).collect()
    }

    #[tokio::test]
    async fn pede_so_o_comeco_em_blocos_de_64_kib_e_decifra() {
        let claro = conteudo(400_000);
        let cdn = Cdn::com(&claro);

        let inicio = baixar_inicio(
            &cdn,
            &video(claro.len()),
            &MediaRoute::default_hosts(),
            100_000,
        )
        .await
        .expect("começo");

        assert_eq!(cdn.faixas(), ["bytes=0-131071"]);
        assert_eq!(inicio.len(), 131_072);
        assert!(inicio == claro[..131_072], "o trecho decifrado difere");
    }

    #[tokio::test]
    async fn midia_menor_que_o_trecho_vem_inteira_e_sem_sobra() {
        let claro = conteudo(1_000);
        let cdn = Cdn::com(&claro);

        let inicio = baixar_inicio(
            &cdn,
            &video(claro.len()),
            &MediaRoute::default_hosts(),
            100_000,
        )
        .await
        .expect("começo");

        assert!(inicio == claro, "veio {} bytes", inicio.len());
    }

    #[tokio::test]
    async fn servidor_que_manda_tudo_tem_o_resto_descartado() {
        let claro = conteudo(400_000);
        let mut cdn = Cdn::com(&claro);
        cdn.ignora_faixa = true;

        let inicio = baixar_inicio(&cdn, &video(claro.len()), &MediaRoute::default_hosts(), 1)
            .await
            .expect("começo");

        assert!(inicio == claro[..65_536], "veio {} bytes", inicio.len());
    }

    #[tokio::test]
    async fn falha_de_um_servidor_passa_ao_proximo() {
        let claro = conteudo(1_000);
        let cdn = Cdn::com(&claro);
        cdn.recusas.lock().expect("trava").push(503);

        let inicio = baixar_inicio(&cdn, &video(claro.len()), &MediaRoute::default_hosts(), 1)
            .await
            .expect("começo");

        assert!(inicio == claro);
        assert_eq!(cdn.faixas().len(), 2);
    }

    #[tokio::test]
    async fn midia_vencida_no_servidor_e_dita_como_vencida() {
        let cdn = Cdn::com(&conteudo(1_000));
        cdn.recusas.lock().expect("trava").push(410);

        let erro = baixar_inicio(&cdn, &video(1_000), &MediaRoute::default_hosts(), 1)
            .await
            .expect_err("vencida");

        assert!(matches!(erro, ErroMotor::MidiaVencida), "{erro:?}");
        assert_eq!(cdn.faixas().len(), 1, "o próximo servidor diria o mesmo");
    }
}

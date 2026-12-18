//! Mídia: o cliente HTTP do CDN com prazo, os tipos do contrato na whatsapp-rust e o resultado do
//! reenvio pelo celular.
//!
//! # Prazo do cliente HTTP
//!
//! O cliente padrão da whatsapp-rust (`UreqHttpClient::new`) só tem prazo de conexão (10 s): uma
//! conexão que trava no meio da transferência segura o envio de mídia para sempre, e com ele os
//! envios que esperam atrás.
//!
//! O motor monta o próprio agente com [`PRAZO_SEM_PROGRESSO`] (30 s) por operação de leitura e de
//! escrita no socket (`timeout_per_read` e `timeout_per_write` do ureq, que recomeçam a cada
//! operação). É um prazo de "nenhum byte andou", não de transferência inteira: um vídeo de 100 MB
//! numa rede de 1 Mbit/s leva uns 13 minutos e passa, porque cada escrita anda; uma conexão que
//! não aceita nem um byte em 30 s cai, o envio volta com erro (o `upload` ainda tenta os outros
//! hosts do CDN, cada um com o mesmo prazo) e a fila segue. Sem prazo total de propósito: qualquer
//! número fixo recusaria mídia grande em rede lenta. O resto do agente é o `build_agent` da
//! biblioteca: buffers de 16 KiB, até 3 conexões ociosas (2 por host), 10 s para conectar e o TLS
//! de `UreqHttpClient::tls_config_builder`.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use whatsapp_rust::download::{Downloadable, MediaType};
use whatsapp_rust::http::UreqHttpClient;
use whatsapp_rust::upload::UploadResponse;
use whatsapp_rust::{MediaRetryResult, ProfilePictureLookup, ProfilePictureType};

use waproto::whatsapp as wa;

use zap_motor_contrato::{
    ConsultaFoto, ErroMotor, InfoFoto, MidiaBaixavel, MidiaEnviada, TamanhoFoto, TipoMidia,
};

/// Permissão das mídias baixadas: leitura e escrita só para o dono.
#[cfg(unix)]
const SO_DONO: u32 = 0o600;

/// Quanto uma leitura ou escrita no socket do CDN pode ficar sem andar.
pub(crate) const PRAZO_SEM_PROGRESSO: Duration = Duration::from_secs(30);

/// Buffers do agente, os mesmos 16 KiB do `build_agent` da whatsapp-rust.
const TAMANHO_BUFFER: usize = 16 * 1024;

/// Conexões ociosas que o agente guarda, como o `build_agent`.
const CONEXOES_OCIOSAS: usize = 3;

/// Conexões ociosas por host, como o `build_agent`.
const CONEXOES_OCIOSAS_POR_HOST: usize = 2;

/// Prazo de conexão, como o `build_agent`.
const PRAZO_CONEXAO: Duration = Duration::from_secs(10);

/// O cliente HTTP do motor: o agente do `build_agent` da biblioteca com o prazo sem progresso.
pub(crate) fn cliente_http(prazo_sem_progresso: Duration) -> UreqHttpClient {
    UreqHttpClient::with_agent(agente_http(prazo_sem_progresso))
}

/// O agente ureq do [`cliente_http`].
fn agente_http(prazo_sem_progresso: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .input_buffer_size(TAMANHO_BUFFER)
        .output_buffer_size(TAMANHO_BUFFER)
        .max_idle_connections(CONEXOES_OCIOSAS)
        .max_idle_connections_per_host(CONEXOES_OCIOSAS_POR_HOST)
        .timeout_connect(Some(PRAZO_CONEXAO))
        .timeout_per_read(Some(prazo_sem_progresso))
        .timeout_per_write(Some(prazo_sem_progresso))
        .tls_config(UreqHttpClient::tls_config_builder().build())
        .build()
        .new_agent()
}

/// O arquivo de destino de um download, vazio e só para o dono (0600), também quando ele já
/// existia com outra permissão.
///
/// Devolve o arquivo da biblioteca padrão porque o `download_to_writer` escreve por `Write`.
///
/// # Errors
///
/// [`ErroMotor::Motor`] quando o arquivo não pode ser criado ou ter a permissão ajustada.
pub(crate) async fn criar_destino(destino: &Path) -> Result<std::fs::File, ErroMotor> {
    let falha = |erro: std::io::Error| {
        ErroMotor::Motor(format!(
            "criando {} para a mídia: {erro}",
            destino.display()
        ))
    };
    let mut opcoes = tokio::fs::OpenOptions::new();
    opcoes.write(true).create(true).truncate(true);
    // No Windows o arquivo herda a permissão da pasta do usuário.
    #[cfg(unix)]
    opcoes.mode(SO_DONO);
    let arquivo = opcoes.open(destino).await.map_err(falha)?;
    #[cfg(unix)]
    arquivo
        .set_permissions(std::fs::Permissions::from_mode(SO_DONO))
        .await
        .map_err(falha)?;
    Ok(arquivo.into_std().await)
}

/// O contexto de cifra da mídia a subir.
pub(crate) fn tipo_midia(tipo: TipoMidia) -> MediaType {
    match tipo {
        TipoMidia::Imagem => MediaType::Image,
        TipoMidia::Video => MediaType::Video,
        TipoMidia::Audio => MediaType::Audio,
        TipoMidia::Documento => MediaType::Document,
        TipoMidia::Figurinha => MediaType::Sticker,
    }
}

/// A mídia já no CDN, pronta para entrar na mensagem.
pub(crate) fn midia_enviada(resposta: UploadResponse) -> MidiaEnviada {
    MidiaEnviada {
        url: resposta.url,
        direct_path: resposta.direct_path,
        chave: resposta.media_key,
        sha256_cifrado: resposta.file_enc_sha256,
        sha256: resposta.file_sha256,
        tamanho: resposta.file_length,
        chave_em: resposta.media_key_timestamp,
    }
}

/// A imagem grande da prévia de link: o motor só sabe baixar a parte que é mídia.
pub(crate) struct ImagemLink<'a>(&'a wa::message::ExtendedTextMessage);

impl Downloadable for ImagemLink<'_> {
    fn direct_path(&self) -> Option<&str> {
        self.0.thumbnail_direct_path.as_deref()
    }

    fn media_key(&self) -> Option<&[u8]> {
        self.0.media_key.as_deref()
    }

    fn file_enc_sha256(&self) -> Option<&[u8]> {
        self.0.thumbnail_enc_sha256.as_deref()
    }

    fn file_sha256(&self) -> Option<&[u8]> {
        self.0.thumbnail_sha256.as_deref()
    }

    fn file_length(&self) -> Option<u64> {
        None
    }

    fn app_info(&self) -> MediaType {
        MediaType::LinkThumbnail
    }
}

/// A parte baixável de uma mensagem, como o motor a recebe.
pub(crate) enum Parte<'a> {
    Midia(&'a dyn Downloadable),
    Link(ImagemLink<'a>),
}

impl Parte<'_> {
    pub(crate) fn baixavel(&self) -> &dyn Downloadable {
        match self {
            Self::Midia(parte) => *parte,
            Self::Link(imagem) => imagem,
        }
    }
}

/// A parte baixável da mensagem.
pub(crate) fn parte(midia: &MidiaBaixavel) -> Parte<'_> {
    match midia {
        MidiaBaixavel::Imagem(parte) => Parte::Midia(parte),
        MidiaBaixavel::Video(parte) => Parte::Midia(parte),
        MidiaBaixavel::Audio(parte) => Parte::Midia(parte),
        MidiaBaixavel::Documento(parte) => Parte::Midia(parte),
        MidiaBaixavel::Figurinha(parte) => Parte::Midia(parte),
        MidiaBaixavel::ImagemLink(texto) => Parte::Link(ImagemLink(texto)),
    }
}

/// O tamanho da foto no protocolo.
pub(crate) fn tipo_foto(tamanho: TamanhoFoto) -> ProfilePictureType {
    match tamanho {
        TamanhoFoto::Previa => ProfilePictureType::Preview,
        TamanhoFoto::Completa => ProfilePictureType::Full,
    }
}

/// A consulta de foto: sem foto e foto escondida são erros, não resultados.
///
/// # Errors
///
/// [`ErroMotor::FotoNaoDefinida`] e [`ErroMotor::FotoSemPermissao`].
pub(crate) fn consulta_foto(consulta: ProfilePictureLookup) -> Result<ConsultaFoto, ErroMotor> {
    match consulta {
        ProfilePictureLookup::Found(foto) => Ok(ConsultaFoto::Encontrada(InfoFoto {
            id: foto.id,
            url: foto.url,
            direct_path: foto.direct_path,
        })),
        ProfilePictureLookup::Unchanged => Ok(ConsultaFoto::Inalterada),
        ProfilePictureLookup::NotFound => Err(ErroMotor::FotoNaoDefinida),
        ProfilePictureLookup::NotAuthorized => Err(ErroMotor::FotoSemPermissao),
        _ => Err(ErroMotor::Motor(
            "resposta desconhecida na consulta da foto de perfil".to_owned(),
        )),
    }
}

/// O caminho direto novo que o celular mandou. Qualquer outro resultado, ou sucesso sem caminho,
/// é mídia que o celular não tem mais.
///
/// # Errors
///
/// [`ErroMotor::MidiaIndisponivel`] quando o celular não reenviou a mídia.
pub(crate) fn caminho_reenviado(resultado: MediaRetryResult) -> Result<String, ErroMotor> {
    match resultado {
        MediaRetryResult::Success { direct_path, .. } if !direct_path.is_empty() => Ok(direct_path),
        _ => Err(ErroMotor::MidiaIndisponivel),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;

    use whatsapp_rust::http::{HttpClient, HttpRequest};
    use whatsapp_rust::{MediaRetryResult, ProfilePicture, ProfilePictureLookup};

    use zap_motor_contrato::{ConsultaFoto, ErroMotor, InfoFoto, MidiaBaixavel};

    use super::{
        MediaType, agente_http, caminho_reenviado, cliente_http, consulta_foto, criar_destino,
        parte, wa,
    };

    /// Teto da espera: só estoura se o envio travar.
    const TETO: Duration = Duration::from_secs(10);

    /// Prazo sem progresso injetado: o comportamento testado é o próprio prazo.
    const PRAZO_CURTO: Duration = Duration::from_millis(200);

    /// Corpo maior que os buffers do socket nas duas pontas, para a escrita parar.
    const CORPO: usize = 32 * 1024 * 1024;

    /// Corpo pequeno, que o servidor lê inteiro.
    const CORPO_PEQUENO: usize = 64 * 1024;

    /// Lê o pedido HTTP inteiro (cabeçalho e corpo pelo `Content-Length`) e devolve o tamanho do
    /// corpo.
    fn ler_pedido(conexao: &mut TcpStream) -> std::io::Result<usize> {
        let mut lido = Vec::new();
        let mut pedaco = [0_u8; 16 * 1024];
        let fim_cabecalho = loop {
            if let Some(posicao) = lido.windows(4).position(|janela| janela == b"\r\n\r\n") {
                break posicao + 4;
            }
            let quantos = conexao.read(&mut pedaco)?;
            if quantos == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            lido.extend_from_slice(&pedaco[..quantos]);
        };
        let cabecalho = String::from_utf8_lossy(&lido[..fim_cabecalho]).to_lowercase();
        let tamanho = cabecalho
            .lines()
            .find_map(|linha| linha.strip_prefix("content-length:"))
            .map_or(Ok(0), |valor| valor.trim().parse::<usize>())
            .map_err(std::io::Error::other)?;
        let mut corpo = lido.len() - fim_cabecalho;
        while corpo < tamanho {
            let quantos = conexao.read(&mut pedaco)?;
            if quantos == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            corpo += quantos;
        }
        Ok(corpo)
    }

    #[test]
    fn imagem_do_link_usa_os_campos_da_miniatura() {
        let mut texto = wa::message::ExtendedTextMessage::default();
        texto.thumbnail_direct_path = Some("/v/capa".to_owned());
        texto.thumbnail_sha256 = Some(vec![1]);
        texto.thumbnail_enc_sha256 = Some(vec![2]);
        texto.media_key = Some(vec![3]);
        let midia = MidiaBaixavel::ImagemLink(Box::new(texto));
        let parte = parte(&midia);
        let parte = parte.baixavel();
        assert_eq!(parte.direct_path(), Some("/v/capa"));
        assert_eq!(parte.file_sha256(), Some(&[1_u8][..]));
        assert_eq!(parte.file_enc_sha256(), Some(&[2_u8][..]));
        assert_eq!(parte.media_key(), Some(&[3_u8][..]));
        assert_eq!(parte.app_info(), MediaType::LinkThumbnail);
    }

    #[test]
    fn prazo_do_agente_e_por_operacao_e_nao_total() {
        // Semântica do ureq 3.6 (`src/config.rs:775-815`): `timeout_per_read` e
        // `timeout_per_write` recomeçam a cada leitura e escrita no socket; `global`,
        // `send_body` e `recv_body` são orçamentos totais. Uma transferência lenta que anda não
        // pode cair por nenhum total, e uma parada cai pelo prazo por operação.
        let prazo = Duration::from_secs(30);

        let agente = agente_http(prazo);
        let config = agente.config();
        let totais = config.timeouts();

        assert_eq!(config.timeout_per_read(), Some(prazo));
        assert_eq!(config.timeout_per_write(), Some(prazo));
        assert_eq!(totais.global, None);
        assert_eq!(totais.send_body, None);
        assert_eq!(totais.recv_body, None);
        assert_eq!(totais.connect, Some(Duration::from_secs(10)));
    }

    #[tokio::test]
    async fn servidor_que_leu_o_corpo_e_nao_responde_cai_pelo_prazo_de_leitura() {
        let servidor = TcpListener::bind("127.0.0.1:0").expect("porta local");
        let endereco = servidor.local_addr().expect("endereço local");
        let (soltar, solto) = std::sync::mpsc::channel::<()>();
        let atendimento = std::thread::spawn(move || -> std::io::Result<usize> {
            let (mut conexao, _) = servidor.accept()?;
            let lidos = ler_pedido(&mut conexao)?;
            // Segura a conexão aberta, sem responder, até o teste soltar.
            solto.recv().ok();
            Ok(lidos)
        });
        let cliente = cliente_http(PRAZO_CURTO);
        let pedido = HttpRequest::post(format!("http://{endereco}/mms/image"))
            .with_body(vec![0_u8; CORPO_PEQUENO]);

        let resultado = tokio::time::timeout(TETO, cliente.execute(pedido))
            .await
            .expect("a espera pela resposta travou em vez de falhar pelo prazo");
        drop(soltar);
        let lidos = atendimento
            .join()
            .expect("o servidor não entrou em pânico")
            .expect("o servidor leu o pedido");

        assert_eq!(lidos, CORPO_PEQUENO);
        let erro = resultado.expect_err("o servidor não respondeu");
        assert!(erro.is_timeout(), "{erro}");
    }

    #[tokio::test]
    async fn envio_a_servidor_que_parou_de_ler_falha_por_prazo_sem_travar() {
        // O servidor aceita a conexão (pelo backlog do kernel) e nunca lê: a escrita do corpo
        // enche os buffers e para. O socket fica aberto até o fim do teste.
        let servidor = TcpListener::bind("127.0.0.1:0").expect("porta local");
        let endereco = servidor.local_addr().expect("endereço local");
        let cliente = cliente_http(PRAZO_CURTO);
        let pedido =
            HttpRequest::post(format!("http://{endereco}/mms/image")).with_body(vec![0_u8; CORPO]);

        let resultado = tokio::time::timeout(TETO, cliente.execute(pedido))
            .await
            .expect("o envio travou em vez de falhar pelo prazo");

        let erro = resultado.expect_err("o servidor não leu nada");
        assert!(erro.is_timeout(), "{erro}");
        drop(servidor);
    }

    #[tokio::test]
    async fn midia_baixada_fica_so_para_o_dono() {
        use std::os::unix::fs::PermissionsExt;

        // A permissão 0600 vale também sobre um arquivo que já existia com outra permissão.
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let nova = pasta.path().join("nova.jpg");
        let antiga = pasta.path().join("antiga.jpg");
        std::fs::write(&antiga, b"conteudo velho").expect("arquivo antigo");
        std::fs::set_permissions(&antiga, std::fs::Permissions::from_mode(0o644))
            .expect("permissão antiga");

        for caminho in [&nova, &antiga] {
            criar_destino(caminho).await.expect("destino criado");

            let metadados = std::fs::metadata(caminho).expect("metadados do destino");
            assert_eq!(
                metadados.permissions().mode() & 0o777,
                0o600,
                "{}",
                caminho.display()
            );
            assert_eq!(metadados.len(), 0, "{}", caminho.display());
        }
    }

    #[test]
    fn reenvio_so_vale_com_caminho_novo() {
        let sucesso = MediaRetryResult::Success {
            direct_path: "/v/t62.7118-24/novo".to_owned(),
            message_secret: None,
        };
        let sem_caminho = MediaRetryResult::Success {
            direct_path: String::new(),
            message_secret: None,
        };

        assert_eq!(
            caminho_reenviado(sucesso),
            Ok("/v/t62.7118-24/novo".to_owned())
        );
        for resultado in [
            sem_caminho,
            MediaRetryResult::NotFound,
            MediaRetryResult::GeneralError,
            MediaRetryResult::DecryptionError,
        ] {
            assert_eq!(
                caminho_reenviado(resultado),
                Err(ErroMotor::MidiaIndisponivel)
            );
        }
    }

    #[test]
    fn foto_ausente_ou_escondida_vira_erro_como_no_go() {
        let foto = ProfilePicture {
            id: "1700000000".to_owned(),
            url: "https://pps.whatsapp.net/v/foto".to_owned(),
            direct_path: None,
            hash: None,
        };

        assert_eq!(
            consulta_foto(ProfilePictureLookup::Found(foto)),
            Ok(ConsultaFoto::Encontrada(InfoFoto {
                id: "1700000000".to_owned(),
                url: "https://pps.whatsapp.net/v/foto".to_owned(),
                direct_path: None,
            }))
        );
        assert_eq!(
            consulta_foto(ProfilePictureLookup::Unchanged),
            Ok(ConsultaFoto::Inalterada)
        );
        assert_eq!(
            consulta_foto(ProfilePictureLookup::NotFound),
            Err(ErroMotor::FotoNaoDefinida)
        );
        assert_eq!(
            consulta_foto(ProfilePictureLookup::NotAuthorized),
            Err(ErroMotor::FotoSemPermissao)
        );
    }
}

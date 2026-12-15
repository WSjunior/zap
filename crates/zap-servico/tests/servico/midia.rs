//! Testes das mídias: download sob demanda pelo motor, cache em disco com teto, reenvio da
//! mídia vencida e as buscas simultâneas da mesma mídia.

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use jiff::Timestamp;
use tempfile::TempDir;
use tokio::sync::watch;
use waproto::protobuf::{Message as _, MessageField};
use waproto::whatsapp as wa;

use zap_historico::{Historico, Mensagem};
use zap_motor_contrato::{ErroMotor, async_trait};
use zap_servico::{
    ErroMidia, ErroPreparo, Midias, Publicador, QuadroDeVideo, QuadroPeloFfmpeg, Relogio, Servico,
};

use crate::apoio::{CHAVE, DownloadFalso, GRUPO, MARCOS, MotorFalso};

/// O instante do relógio do serviço nos testes de mídia.
const AGORA: i64 = 1_700_000_000;

/// O SHA-256 do arquivo cifrado, que dá o nome do arquivo em cache.
const HASH_A: [u8; 32] = [
    0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16,
    17, 18, 19, 20, 21, 22, 23, 24, 25,
];

/// O nome do arquivo em cache de [`HASH_A`].
const NOME_A: &str = "aabbccddeeff000102030405060708090a0b0c0d0e0f10111213141516171819";

/// A chave da mídia, com os 32 bytes da chave real que o contrato do reenvio pede.
const CHAVE_MIDIA: [u8; 32] = [1; 32];

/// Outro nome de arquivo em cache, de outra mídia.
const NOME_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// Teto dos testes para o que só demora se o código travar.
const TETO: Duration = Duration::from_secs(5);

/// O relógio do serviço nos testes de mídia: parado em [`AGORA`] ou andando `passo` segundos a
/// cada leitura. Armado com [`RelogioDeTeste::apagar`], apaga o arquivo na primeira leitura em
/// que ele está no cache: o serviço lê o relógio depois de publicar o download e antes de abri-lo,
/// então é a corrida entre o download e a abertura.
struct RelogioDeTeste {
    agora: Mutex<i64>,
    passo: i64,
    apagar: Mutex<Option<(PathBuf, usize)>>,
}

impl RelogioDeTeste {
    fn apagar(&self, caminho: PathBuf, vezes: usize) {
        *self.apagar.lock().expect("trava") = Some((caminho, vezes));
    }
}

impl Relogio for RelogioDeTeste {
    fn agora(&self) -> Timestamp {
        if let Some((caminho, vezes)) = self.apagar.lock().expect("trava").as_mut()
            && *vezes > 0
            && std::fs::remove_file(caminho).is_ok()
        {
            *vezes -= 1;
        }
        let mut agora = self.agora.lock().expect("trava");
        let instante = *agora;
        *agora += self.passo;
        Timestamp::from_second(instante).expect("instante")
    }

    fn fuso(&self) -> jiff::tz::TimeZone {
        crate::apoio::sao_paulo()
    }
}

/// Motor falso, histórico cifrado temporário e a pasta do cache.
struct Ambiente {
    motor: Arc<MotorFalso>,
    historico: Arc<Historico>,
    relogio: Arc<RelogioDeTeste>,
    midias: Midias,
    pasta: PathBuf,
    _temporaria: TempDir,
}

fn ambiente() -> Ambiente {
    ambiente_com_limite(1 << 30)
}

fn ambiente_com_limite(limite: u64) -> Ambiente {
    ambiente_com(limite, 0)
}

/// O ambiente com o teto do cache e o relógio andando `passo` segundos a cada leitura.
fn ambiente_com(limite: u64, passo: i64) -> Ambiente {
    let temporaria = tempfile::tempdir().expect("pasta temporária");
    let caminho = temporaria.path().join("historico.db");
    let historico = Arc::new(Historico::abrir(&caminho, &CHAVE).expect("abrir histórico"));
    let leitura = Arc::new(Historico::abrir_leitura(&caminho, &CHAVE).expect("abrir leitura"));
    let motor = Arc::new(MotorFalso::default());
    let relogio = Arc::new(RelogioDeTeste {
        agora: Mutex::new(AGORA),
        passo,
        apagar: Mutex::new(None),
    });
    let servico = Servico::novo(
        motor.clone(),
        Arc::clone(&historico),
        leitura,
        Publicador::default(),
        relogio.clone(),
    );
    let pasta = temporaria.path().join("midia");
    Ambiente {
        motor,
        historico,
        relogio,
        midias: Midias::com_limite(servico, pasta.clone(), limite),
        pasta,
        _temporaria: temporaria,
    }
}

impl Ambiente {
    /// Grava uma imagem do Marcos no grupo, com o caminho direto `direto`.
    fn salvar_imagem(&self, id: &str, direto: &str) {
        let mut imagem = wa::message::ImageMessage::default();
        imagem.mimetype = Some("image/jpeg".to_owned());
        imagem.direct_path = Some(direto.to_owned());
        imagem.file_enc_sha256 = Some(HASH_A.to_vec());
        imagem.media_key = Some(CHAVE_MIDIA.to_vec());
        imagem.jpeg_thumbnail = Some(b"miniatura".to_vec());
        let mut mensagem = wa::Message::default();
        mensagem.image_message = MessageField::some(imagem);
        self.salvar(id, mensagem.encode_to_vec());
    }

    fn salvar(&self, id: &str, bruto: Vec<u8>) {
        self.historico
            .salvar_mensagem(&Mensagem {
                conversa: GRUPO.to_owned(),
                id: id.to_owned(),
                remetente: MARCOS.to_owned(),
                em: 1,
                tipo: "imagem".to_owned(),
                bruto,
                ..Mensagem::default()
            })
            .expect("salvar mensagem");
    }

    /// A próxima resposta do motor a quem pede o começo de uma mídia.
    fn programar_inicio(&self, resposta: Result<Vec<u8>, ErroMotor>) {
        self.motor.programar("baixar_inicio", resposta);
    }

    /// Quantas vezes o serviço chamou o método no motor.
    fn chamadas(&self, metodo: &str) -> usize {
        self.motor
            .chamadas()
            .iter()
            .filter(|c| c.metodo == metodo)
            .count()
    }

    /// Os argumentos de cada chamada do método, formatados.
    fn detalhes(&self, metodo: &str) -> Vec<String> {
        self.motor
            .chamadas()
            .into_iter()
            .filter(|c| c.metodo == metodo)
            .map(|c| c.detalhe)
            .collect()
    }

    /// Espera o serviço chamar o método `vezes` vezes (com teto, só para não travar o teste).
    async fn esperar_chamadas(&self, metodo: &str, vezes: usize) {
        tokio::time::timeout(TETO, async {
            while self.chamadas(metodo) < vezes {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{metodo} não foi chamado {vezes} vez(es)"));
    }

    /// Espera `buscas` buscas chegarem à espera do download de outra.
    async fn esperar_esperando(&self, buscas: usize) {
        tokio::time::timeout(TETO, async {
            while self.midias.buscas_esperando() < buscas {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{buscas} busca(s) não chegaram à espera do download"));
    }

    /// Os temporários na pasta do cache (nome com ponto).
    fn temporarios(&self) -> Vec<String> {
        self.arquivos()
            .into_iter()
            .filter(|n| n.starts_with('.'))
            .collect()
    }

    /// Os nomes dos arquivos na pasta do cache.
    fn arquivos(&self) -> Vec<String> {
        let mut nomes: Vec<String> = std::fs::read_dir(&self.pasta)
            .expect("pasta do cache")
            .map(|e| e.expect("entrada").file_name().into_string().expect("nome"))
            .collect();
        nomes.sort();
        nomes
    }
}

fn modo(caminho: &Path) -> u32 {
    std::fs::metadata(caminho)
        .expect("metadados")
        .permissions()
        .mode()
        & 0o777
}

#[tokio::test]
async fn midia_baixa_e_usa_cache() {
    let a = ambiente();
    a.salvar_imagem("I1", "/v/1");
    a.motor
        .programar("baixar_midia", DownloadFalso::grava(b"JPEG"));

    let mut midia = a.midias.obter(GRUPO, "I1", false).await.expect("obter");

    assert_eq!(midia.mime, "image/jpeg");
    assert_eq!(std::fs::read(&midia.caminho).expect("ler"), b"JPEG");
    let mut lido = Vec::new();
    midia.arquivo.read_to_end(&mut lido).expect("ler aberto");
    assert_eq!(lido, b"JPEG", "o arquivo já vem aberto");
    assert_eq!(
        midia.caminho,
        a.pasta.join(NOME_A),
        "nome pelo hash, na pasta"
    );
    assert_eq!(modo(&midia.caminho), 0o600, "arquivo em cache");
    assert_eq!(modo(&a.pasta), 0o700, "pasta do cache");

    a.midias.obter(GRUPO, "I1", false).await.expect("de novo");
    assert_eq!(a.chamadas("baixar_midia"), 1, "segunda vez vem do cache");
}

#[tokio::test]
async fn midia_sem_bruto_ou_sem_midia() {
    let a = ambiente();
    a.salvar("V", Vec::new());

    let sem_bruto = a.midias.obter(GRUPO, "V", false).await;
    let inexistente = a.midias.obter(GRUPO, "nada", false).await;

    assert!(
        matches!(sem_bruto, Err(ErroMidia::SemMidia)),
        "mensagem antiga sem bruto: {sem_bruto:?}"
    );
    assert!(
        matches!(inexistente, Err(ErroMidia::SemMidia)),
        "mensagem inexistente: {inexistente:?}"
    );
    assert_eq!(a.chamadas("baixar_midia"), 0);
}

#[tokio::test]
async fn midia_downloads_simultaneos_viram_um() {
    let a = ambiente();
    a.salvar_imagem("I1", "/v/1");
    let (abrir, portao) = watch::channel(false);
    a.motor.programar(
        "baixar_midia",
        DownloadFalso::grava(b"JPEG").segurado(portao),
    );

    let buscas: Vec<_> = (0..5)
        .map(|_| {
            let midias = a.midias.clone();
            tokio::spawn(async move { midias.obter(GRUPO, "I1", false).await })
        })
        .collect();
    a.esperar_chamadas("baixar_midia", 1).await;
    // As outras quatro esperam o download da primeira, não chegam depois dele ao cache.
    a.esperar_esperando(4).await;
    abrir.send_replace(true);

    for busca in buscas {
        let midia = busca.await.expect("tarefa").expect("obter");
        assert_eq!(midia.caminho, a.pasta.join(NOME_A));
    }
    assert_eq!(a.chamadas("baixar_midia"), 1, "downloads");
}

#[tokio::test]
async fn midia_vencida_pede_reenvio() {
    let a = ambiente();
    a.salvar_imagem("I1", "/velho");
    a.motor.programar(
        "baixar_midia",
        DownloadFalso::falha(ErroMotor::MidiaVencida),
    );
    a.motor
        .programar("baixar_midia", DownloadFalso::grava(b"JPEG"));
    a.motor
        .programar("reenviar_midia", Ok::<_, ErroMotor>("/novo".to_owned()));

    let midia = a.midias.obter(GRUPO, "I1", true).await;

    assert!(midia.is_ok(), "depois do reenvio deveria baixar: {midia:?}");
    let bruto = a
        .historico
        .bruto_de(GRUPO, "I1")
        .expect("ler")
        .expect("bruto");
    let mensagem = wa::Message::decode_from_slice(&bruto).expect("decodificar");
    assert_eq!(
        mensagem
            .image_message
            .as_option()
            .and_then(|i| i.direct_path.as_deref()),
        Some("/novo"),
        "o novo caminho deve ficar gravado"
    );
    let downloads = a.detalhes("baixar_midia");
    assert!(
        downloads[1].contains("\"/novo\""),
        "baixa de novo pelo caminho novo: {downloads:?}"
    );
    let reenvio = a.detalhes("reenviar_midia");
    assert_eq!(reenvio.len(), 1);
    assert!(
        reenvio[0].contains("\"I1\"") && reenvio[0].contains("556299990000"),
        "pede o reenvio da mensagem do Marcos: {reenvio:?}"
    );
}

#[tokio::test]
async fn midia_vencida_sem_resposta_fica_indisponivel() {
    let a = ambiente();
    a.salvar_imagem("I1", "/velho");
    a.motor.programar(
        "baixar_midia",
        DownloadFalso::falha(ErroMotor::MidiaVencida),
    );
    a.motor
        .programar("reenviar_midia", Err::<String, _>(ErroMotor::PrazoEsgotado));

    let midia = a.midias.obter(GRUPO, "I1", true).await;

    assert!(
        matches!(midia, Err(ErroMidia::Indisponivel)),
        "sem resposta do celular: {midia:?}"
    );
}

#[tokio::test]
async fn midia_limite_do_cache() {
    let a = ambiente_com_limite(10);
    std::fs::create_dir_all(&a.pasta).expect("pasta");
    let antigo = a
        .pasta
        .join("00000000000000000000000000000000000000000000000000000000000000aa");
    std::fs::write(&antigo, b"0123456789").expect("antigo");
    let uma_hora_antes = SystemTime::UNIX_EPOCH + Duration::from_secs(AGORA as u64 - 3600);
    std::fs::File::options()
        .write(true)
        .open(&antigo)
        .and_then(|f| f.set_modified(uma_hora_antes))
        .expect("envelhecer");
    a.salvar_imagem("I1", "/v/1");
    a.motor
        .programar("baixar_midia", DownloadFalso::grava(b"JPEG"));

    let midia = a.midias.obter(GRUPO, "I1", false).await.expect("obter");

    assert!(!antigo.exists(), "acima do limite, o mais antigo sai");
    assert!(midia.caminho.exists(), "o recém-baixado fica");
}

#[tokio::test]
async fn midia_vencida_sem_pedido_nao_incomoda_o_celular() {
    let a = ambiente();
    a.salvar_imagem("I1", "/velho");
    a.motor.programar(
        "baixar_midia",
        DownloadFalso::falha(ErroMotor::MidiaVencida),
    );

    let midia = a.midias.obter(GRUPO, "I1", false).await;

    assert!(
        matches!(midia, Err(ErroMidia::Indisponivel)),
        "sem pedido explícito, responde na hora como indisponível: {midia:?}"
    );
    assert_eq!(
        a.chamadas("reenviar_midia"),
        0,
        "não pode pedir reenvio ao celular sem o usuário pedir"
    );
}

#[tokio::test]
async fn midia_da_ponte_respeita_cancelamento_do_download() {
    let a = ambiente();
    a.salvar_imagem("P1", "/imagem");
    let (_abrir, portao) = watch::channel(false);
    a.motor.programar(
        "baixar_midia",
        DownloadFalso::grava(b"JPEG").gravado_e_segurado(portao),
    );

    // Na caixa, soltar `pedido` solta o futuro, como o prazo do pedido faz.
    let mut pedido = Box::pin(a.midias.obter_com_prazo(GRUPO, "P1"));
    tokio::select! {
        midia = &mut pedido => panic!("o portão segura o download: {midia:?}"),
        () = a.esperar_chamadas("baixar_midia", 1) => {}
    }
    assert_eq!(a.temporarios().len(), 1, "o download segurado já gravou");
    drop(pedido);
    // Quem pediu desistiu: o download foi junto, e o próximo pedido baixa de novo.
    a.motor
        .programar("baixar_midia", DownloadFalso::grava(b"JPEG"));
    let midia = a.midias.obter_com_prazo(GRUPO, "P1").await;

    assert!(midia.is_ok(), "{midia:?}");
    assert_eq!(
        a.chamadas("baixar_midia"),
        2,
        "o prazo do pedido alcançou o download"
    );
    assert_eq!(a.arquivos(), [NOME_A], "nenhum temporário sobra");
}

#[tokio::test]
async fn midia_continua_baixando_quando_quem_pediu_desiste() {
    let a = ambiente();
    a.salvar_imagem("I1", "/v/1");
    let (abrir, portao) = watch::channel(false);
    a.motor.programar(
        "baixar_midia",
        DownloadFalso::grava(b"JPEG").segurado(portao),
    );

    tokio::select! {
        midia = a.midias.obter(GRUPO, "I1", false) => {
            panic!("o portão segura o download: {midia:?}")
        }
        () = a.esperar_chamadas("baixar_midia", 1) => {}
    }
    abrir.send_replace(true);
    let midia = a.midias.obter(GRUPO, "I1", false).await;

    assert!(midia.is_ok(), "{midia:?}");
    assert_eq!(
        a.chamadas("baixar_midia"),
        1,
        "o download seguiu sem quem pediu e serviu o pedido seguinte"
    );
}

/// A imagem grande da prévia de link (a capa do vídeo do YouTube) sai pela rota da mídia.
#[tokio::test]
async fn midia_do_link_e_a_imagem_grande() {
    let a = ambiente();
    let mut texto = wa::message::ExtendedTextMessage::default();
    texto.matched_text = Some("https://youtu.be/x".to_owned());
    texto.thumbnail_direct_path = Some("/v/capa".to_owned());
    texto.thumbnail_enc_sha256 = Some(HASH_A.to_vec());
    texto.media_key = Some(CHAVE_MIDIA.to_vec());
    let mut mensagem = wa::Message::default();
    mensagem.extended_text_message = MessageField::some(texto);
    a.salvar("L1", mensagem.encode_to_vec());
    a.motor
        .programar("baixar_midia", DownloadFalso::grava(b"JPEG"));

    let midia = a.midias.obter(GRUPO, "L1", false).await.expect("obter");

    assert_eq!(midia.mime, "image/jpeg");
    assert_eq!(std::fs::read(&midia.caminho).expect("ler"), b"JPEG");
    let pedido = a.detalhes("baixar_midia").remove(0);
    assert!(pedido.contains("/v/capa"), "{pedido}");
}

#[tokio::test]
async fn midia_miniatura_vem_da_mensagem() {
    let a = ambiente();
    a.salvar_imagem("I1", "/v/1");

    assert_eq!(a.midias.miniatura(GRUPO, "I1").await, b"miniatura");
    assert!(a.midias.miniatura(GRUPO, "nada").await.is_empty());
    assert_eq!(a.chamadas("baixar_midia"), 0);
}

#[tokio::test]
async fn midia_guardada_pela_conta_vem_do_cache() {
    let a = ambiente();
    a.salvar_imagem("I1", "/v/1");

    a.midias
        .guardar(NOME_A, b"ENVIADA".to_vec())
        .await
        .expect("guardar");
    let midia = a.midias.obter(GRUPO, "I1", false).await.expect("obter");
    let nome_invalido = a.midias.guardar("../fora", b"x".to_vec()).await;

    assert_eq!(std::fs::read(&midia.caminho).expect("ler"), b"ENVIADA");
    assert_eq!(modo(&midia.caminho), 0o600);
    assert_eq!(a.chamadas("baixar_midia"), 0);
    assert!(
        matches!(nome_invalido, Err(ErroMidia::SemMidia)),
        "{nome_invalido:?}"
    );
}

#[tokio::test]
async fn midia_limpar_cache_apaga_os_arquivos_e_deixa_os_temporarios() {
    let a = ambiente();
    a.midias
        .guardar(NOME_A, b"X".to_vec())
        .await
        .expect("guardar");
    std::fs::write(a.pasta.join(".baixando-outro"), b"parcial").expect("temporário");

    a.midias.limpar_cache().await;

    assert_eq!(a.arquivos(), [".baixando-outro"]);
}

#[tokio::test]
async fn midia_dono_cancelado_passa_o_download_a_quem_esperava() {
    let a = ambiente();
    a.salvar_imagem("P1", "/imagem");
    let (_abrir, portao) = watch::channel(false);
    a.motor.programar(
        "baixar_midia",
        DownloadFalso::grava(b"JPEG").gravado_e_segurado(portao),
    );
    a.motor
        .programar("baixar_midia", DownloadFalso::grava(b"JPEG"));
    // Na caixa, soltar `dono` solta o futuro, como o prazo do pedido faz.
    let mut dono = Box::pin(a.midias.obter_com_prazo(GRUPO, "P1"));
    tokio::select! {
        midia = &mut dono => panic!("o portão segura o download: {midia:?}"),
        () = a.esperar_chamadas("baixar_midia", 1) => {}
    }
    let midias = a.midias.clone();
    let segunda = tokio::spawn(async move { midias.obter_com_prazo(GRUPO, "P1").await });
    a.esperar_esperando(1).await;

    drop(dono);
    let midia = tokio::time::timeout(TETO, segunda)
        .await
        .expect("a segunda busca termina")
        .expect("tarefa");

    assert!(
        midia.is_ok(),
        "quem esperava baixa por conta própria: {midia:?}"
    );
    assert_eq!(a.chamadas("baixar_midia"), 2);
    assert_eq!(a.arquivos(), [NOME_A], "nenhum temporário sobra");
}

#[tokio::test]
async fn midia_apagada_entre_o_download_e_a_abertura_baixa_de_novo() {
    let a = ambiente();
    a.salvar_imagem("I1", "/v/1");
    a.relogio.apagar(a.pasta.join(NOME_A), 1);
    a.motor
        .programar("baixar_midia", DownloadFalso::grava(b"JPEG"));
    a.motor
        .programar("baixar_midia", DownloadFalso::grava(b"JPEG"));

    let midia = a.midias.obter(GRUPO, "I1", false).await;

    assert!(midia.is_ok(), "{midia:?}");
    assert_eq!(a.chamadas("baixar_midia"), 2, "baixa de novo o que sumiu");
}

#[tokio::test]
async fn midia_cancelamento_do_dono_nao_gasta_tentativa() {
    let a = ambiente();
    a.salvar_imagem("P1", "/imagem");
    let (_abrir, portao) = watch::channel(false);
    a.motor.programar(
        "baixar_midia",
        DownloadFalso::grava(b"JPEG").gravado_e_segurado(portao),
    );
    for _ in 0..3 {
        a.motor
            .programar("baixar_midia", DownloadFalso::grava(b"JPEG"));
    }
    // Na caixa, soltar `dono` solta o futuro, como o prazo do pedido faz.
    let mut dono = Box::pin(a.midias.obter_com_prazo(GRUPO, "P1"));
    tokio::select! {
        midia = &mut dono => panic!("o portão segura o download: {midia:?}"),
        () = a.esperar_chamadas("baixar_midia", 1) => {}
    }
    let midias = a.midias.clone();
    let segunda = tokio::spawn(async move { midias.obter_com_prazo(GRUPO, "P1").await });
    a.esperar_esperando(1).await;
    // Os dois primeiros downloads da segunda busca somem antes da abertura: com o cancelamento
    // do dono, são três voltas, e só as duas que sumiram contam.
    a.relogio.apagar(a.pasta.join(NOME_A), 2);

    drop(dono);
    let midia = tokio::time::timeout(TETO, segunda)
        .await
        .expect("a segunda busca termina")
        .expect("tarefa");

    assert!(midia.is_ok(), "{midia:?}");
    assert_eq!(a.chamadas("baixar_midia"), 4);
}

#[tokio::test]
async fn midia_panico_no_download_nao_trava_a_busca_seguinte() {
    let a = ambiente();
    a.salvar_imagem("I1", "/v/1");
    a.motor.programar("baixar_midia", DownloadFalso::panico());
    a.motor
        .programar("baixar_midia", DownloadFalso::grava(b"JPEG"));

    let primeira = tokio::time::timeout(TETO, a.midias.obter(GRUPO, "I1", false))
        .await
        .expect("o pânico não prende a busca");
    let segunda = a.midias.obter(GRUPO, "I1", false).await;

    assert!(
        matches!(primeira, Err(ErroMidia::Interrompido)),
        "o pânico é falha deste download: {primeira:?}"
    );
    assert!(segunda.is_ok(), "a seguinte baixa normalmente: {segunda:?}");
    assert_eq!(a.chamadas("baixar_midia"), 2);
    assert_eq!(a.arquivos(), [NOME_A], "nenhum temporário sobra");
}

#[tokio::test]
async fn midia_limpeza_poupa_o_recem_baixado() {
    // Teto de 1 byte e o relógio andando 2 min por leitura: na limpeza, o arquivo recém-baixado
    // já passou do teto e do minuto de uso recente, e só por ser o recém-baixado fica.
    let a = ambiente_com(1, 120);
    a.salvar_imagem("I1", "/v/1");
    a.motor
        .programar("baixar_midia", DownloadFalso::grava(b"JPEG"));

    let midia = a.midias.obter(GRUPO, "I1", false).await.expect("obter");

    assert!(midia.caminho.exists(), "o recém-baixado fica");
    assert_eq!(a.arquivos(), [NOME_A]);
}

#[tokio::test]
async fn midia_quem_pede_reenvio_nao_fica_com_o_indisponivel_de_quem_nao_pediu() {
    let a = ambiente();
    a.salvar_imagem("I1", "/velho");
    let (abrir, portao) = watch::channel(false);
    a.motor.programar(
        "baixar_midia",
        DownloadFalso::falha(ErroMotor::MidiaVencida).segurado(portao),
    );
    a.motor.programar(
        "baixar_midia",
        DownloadFalso::falha(ErroMotor::MidiaVencida),
    );
    a.motor
        .programar("baixar_midia", DownloadFalso::grava(b"JPEG"));
    a.motor
        .programar("reenviar_midia", Ok::<_, ErroMotor>("/novo".to_owned()));
    let midias = a.midias.clone();
    let sem_reenvio = tokio::spawn(async move { midias.obter(GRUPO, "I1", false).await });
    a.esperar_chamadas("baixar_midia", 1).await;
    let midias = a.midias.clone();
    let com_reenvio = tokio::spawn(async move { midias.obter(GRUPO, "I1", true).await });
    a.esperar_esperando(1).await;

    abrir.send_replace(true);
    let sem_reenvio = sem_reenvio.await.expect("tarefa");
    let com_reenvio = com_reenvio.await.expect("tarefa");

    assert!(
        matches!(sem_reenvio, Err(ErroMidia::Indisponivel)),
        "{sem_reenvio:?}"
    );
    assert!(
        com_reenvio.is_ok(),
        "quem pediu o reenvio pede ao celular: {com_reenvio:?}"
    );
    assert_eq!(a.chamadas("reenviar_midia"), 1);
    assert_eq!(a.chamadas("baixar_midia"), 3);
}

#[tokio::test]
async fn midia_temporarios_abandonados_saem_na_limpeza() {
    let a = ambiente();
    a.salvar_imagem("I1", "/v/1");
    std::fs::create_dir_all(&a.pasta).expect("pasta");
    let abandonado = a.pasta.join(format!(".baixando-{NOME_B}.1-0"));
    let recente = a.pasta.join(format!(".guardando-{NOME_B}.1-1"));
    let (abrir, portao) = watch::channel(false);
    a.motor.programar(
        "baixar_midia",
        DownloadFalso::grava(b"JPEG").gravado_e_segurado(portao),
    );
    let midias = a.midias.clone();
    let baixando = tokio::spawn(async move { midias.obter(GRUPO, "I1", false).await });
    a.esperar_chamadas("baixar_midia", 1).await;
    let em_andamento = a.pasta.join(&a.temporarios()[0]);
    std::fs::write(&abandonado, b"parcial").expect("abandonado");
    std::fs::write(&recente, b"parcial").expect("recente");
    for (caminho, idade) in [(&abandonado, 7200), (&recente, 600), (&em_andamento, 7200)] {
        let uso = SystemTime::UNIX_EPOCH + Duration::from_secs((AGORA - idade) as u64);
        std::fs::File::options()
            .write(true)
            .open(caminho)
            .and_then(|f| f.set_modified(uso))
            .expect("idade");
    }

    a.midias
        .guardar(NOME_B, b"X".to_vec())
        .await
        .expect("guardar");

    assert!(!abandonado.exists(), "parado há 2 h sai");
    assert!(recente.exists(), "parado há 10 min fica");
    assert!(em_andamento.exists(), "o do download em andamento fica");
    abrir.send_replace(true);
    baixando.await.expect("tarefa").expect("obter");
}

/// Tira quadros prontos, na ordem, e guarda o que havia em cada arquivo recebido.
struct QuadroFalso {
    quadros: Mutex<Vec<Vec<u8>>>,
    recebidos: Mutex<Vec<Vec<u8>>>,
}

#[async_trait]
impl QuadroDeVideo for QuadroFalso {
    async fn quadro(&self, video: &Path) -> Result<Vec<u8>, ErroPreparo> {
        let recebido = std::fs::read(video).expect("ler o vídeo");
        self.recebidos.lock().expect("trava").push(recebido);
        let mut quadros = self.quadros.lock().expect("trava");
        Ok(if quadros.is_empty() {
            Vec::new()
        } else {
            quadros.remove(0)
        })
    }
}

/// Um JPEG de 8x8 de uma cor só.
fn jpeg(nivel: u8) -> Vec<u8> {
    let mut saida = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut saida)
        .encode_image(&image::RgbImage::from_pixel(8, 8, image::Rgb([nivel; 3])))
        .expect("codificar");
    saida
}

/// O ambiente com os `quadros` programados e um vídeo de 1 MB e 4 s do Marcos no grupo.
fn ambiente_com_video(
    quadros: &[Vec<u8>],
    visualizacao_unica: bool,
) -> (Ambiente, Arc<QuadroFalso>) {
    let mut a = ambiente();
    let falso = Arc::new(QuadroFalso {
        quadros: Mutex::new(quadros.to_vec()),
        recebidos: Mutex::default(),
    });
    a.midias = a.midias.clone().com_quadro(falso.clone());
    let mut video = wa::message::VideoMessage::default();
    video.mimetype = Some("video/mp4".to_owned());
    video.direct_path = Some("/v/1".to_owned());
    video.file_enc_sha256 = Some(HASH_A.to_vec());
    video.media_key = Some(CHAVE_MIDIA.to_vec());
    video.file_length = Some(1_000_000);
    video.seconds = Some(4);
    video.view_once = Some(visualizacao_unica);
    let mut mensagem = wa::Message::default();
    mensagem.video_message = MessageField::some(video);
    a.salvar("V1", mensagem.encode_to_vec());
    (a, falso)
}

#[tokio::test]
async fn previa_do_video_sai_do_primeiro_segundo_e_fica_no_cache() {
    let claro = jpeg(200);
    let (a, falso) = ambiente_com_video(std::slice::from_ref(&claro), false);
    a.programar_inicio(Ok(b"COMECO".to_vec()));

    let primeira = a.midias.previa(GRUPO, "V1").await;
    let segunda = a.midias.previa(GRUPO, "V1").await;

    assert_eq!(primeira, Some(claro.clone()));
    assert_eq!(segunda, Some(claro));
    assert_eq!(*falso.recebidos.lock().expect("trava"), [b"COMECO"]);
    let pedidos = a.detalhes("baixar_inicio");
    assert_eq!(pedidos.len(), 1, "a segunda vez vem do cache");
    assert!(
        pedidos[0].ends_with(", 250000)"),
        "1 MB em 4 s: {pedidos:?}"
    );
    assert_eq!(a.chamadas("baixar_midia"), 0, "não baixa o vídeo inteiro");
}

#[tokio::test]
async fn previa_usa_o_video_ja_baixado() {
    let claro = jpeg(200);
    let (a, falso) = ambiente_com_video(std::slice::from_ref(&claro), false);
    a.midias
        .guardar(NOME_A, b"INTEIRO".to_vec())
        .await
        .expect("guardar");

    assert_eq!(a.midias.previa(GRUPO, "V1").await, Some(claro));
    assert_eq!(*falso.recebidos.lock().expect("trava"), [b"INTEIRO"]);
    assert_eq!(a.chamadas("baixar_inicio"), 0);
}

#[tokio::test]
async fn previa_preta_ou_vazia_pede_um_segundo_e_meio() {
    let claro = jpeg(200);
    let (a, _) = ambiente_com_video(&[jpeg(0), claro.clone()], false);
    a.programar_inicio(Ok(b"A".to_vec()));
    a.programar_inicio(Ok(b"AB".to_vec()));

    assert_eq!(a.midias.previa(GRUPO, "V1").await, Some(claro));
    let pedidos = a.detalhes("baixar_inicio");
    assert!(pedidos[1].ends_with(", 375000)"), "{pedidos:?}");

    let (b, _) = ambiente_com_video(&[jpeg(0), Vec::new()], false);
    b.programar_inicio(Ok(b"A".to_vec()));
    b.programar_inicio(Ok(b"AB".to_vec()));
    assert_eq!(b.midias.previa(GRUPO, "V1").await, None, "nenhum serve");
}

#[tokio::test]
async fn previa_so_de_video_que_se_pode_rever() {
    let (a, _) = ambiente_com_video(&[jpeg(200)], true);
    a.salvar_imagem("I1", "/v/1");

    assert_eq!(a.midias.previa(GRUPO, "V1").await, None, "única");
    assert_eq!(a.midias.previa(GRUPO, "I1").await, None, "foto");
    assert_eq!(a.midias.previa(GRUPO, "nada").await, None, "inexistente");
    assert_eq!(a.chamadas("baixar_inicio"), 0);
}

#[tokio::test]
async fn previa_de_video_vencido_nao_existe() {
    let (a, falso) = ambiente_com_video(&[], false);
    a.programar_inicio(Err(ErroMotor::MidiaVencida));

    assert_eq!(a.midias.previa(GRUPO, "V1").await, None);
    assert_eq!(a.chamadas("baixar_inicio"), 1, "não insiste no que venceu");
    assert!(falso.recebidos.lock().expect("trava").is_empty());
}

#[tokio::test]
async fn quadro_pelo_ffmpeg_sai_de_video_cortado() {
    let pasta = tempfile::tempdir().expect("pasta");
    let inteiro = pasta.path().join("inteiro.mp4");
    let saida = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=960x540:rate=25:duration=4",
        ])
        .args([
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ])
        .arg(&inteiro)
        .output()
        .expect("ffmpeg instalado");
    assert!(saida.status.success(), "ffmpeg gerando o vídeo: {saida:?}");
    let dados = std::fs::read(&inteiro).expect("ler");
    let cortado = pasta.path().join("cortado.mp4");
    std::fs::write(&cortado, &dados[..dados.len() / 2]).expect("cortar");

    let quadro = QuadroPeloFfmpeg.quadro(&cortado).await.expect("quadro");

    let imagem = image::load_from_memory(&quadro).expect("JPEG");
    assert_eq!((imagem.width(), imagem.height()), (480, 270));
}

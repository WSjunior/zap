//! Testes das fotos de perfil: cache, validade e fila, a foto do grupo e a foto da conta.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use jiff::Timestamp;
use tempfile::TempDir;
use tokio::time::Instant;

use zap_api::Evento;
use zap_historico::Historico;
use zap_motor_contrato::{AlvoFoto, ConsultaFoto, ErroMotor, InfoFoto, async_trait};
use zap_servico::{
    Assinatura, BaixadorFoto, ErroBaixarFoto, ErroFoto, ErroPreparo, FotoQuadrada, Fotos,
    PreparadorFoto, Publicador, Relogio, Servico,
};

use crate::apoio::{CHAVE, GRUPO, MARCOS, MotorFalso, TELEFONE_PROPRIO, jid};

/// O horário inicial dos testes.
const INICIO: i64 = 1_000_000;

/// Oito dias, para passar da validade de sete.
const OITO_DIAS: i64 = 8 * 24 * 3600;

/// Teto dos testes para o que só demora se o código travar.
const TETO: Duration = Duration::from_secs(5);

/// Relógio que o teste avança.
struct RelogioAjustavel(Mutex<Timestamp>);

impl Relogio for RelogioAjustavel {
    fn agora(&self) -> Timestamp {
        *self.0.lock().expect("trava do relógio")
    }

    fn fuso(&self) -> jiff::tz::TimeZone {
        crate::apoio::sao_paulo()
    }
}

/// Download falso: devolve "jpg" e conta as chamadas. Com o portão, segura o download
/// (numa thread de bloqueio) até o teste mandar seguir.
#[derive(Default)]
struct BaixadorFalso {
    vezes: AtomicUsize,
    portao: Mutex<Option<mpsc::Receiver<()>>>,
}

impl BaixadorFoto for BaixadorFalso {
    fn baixar(&self, _url: &str, _limite: u64) -> Result<Vec<u8>, ErroBaixarFoto> {
        self.vezes.fetch_add(1, Ordering::SeqCst);
        let portao = self.portao.lock().expect("trava do portão").take();
        if let Some(portao) = portao {
            portao.recv().expect("o teste solta o download");
        }
        Ok(b"jpg".to_vec())
    }
}

/// Preparo da foto falso: "jpeg:" na frente dos dados, ou a falha programada.
struct PreparadorFalso {
    falha: Option<&'static str>,
}

#[async_trait]
impl PreparadorFoto for PreparadorFalso {
    async fn preparar(&self, dados: Vec<u8>) -> Result<Vec<u8>, ErroPreparo> {
        match self.falha {
            Some(falha) => Err(ErroPreparo::new(falha)),
            None => Ok([b"jpeg:".as_slice(), &dados].concat()),
        }
    }
}

/// Serviço com as fotos: motor falso, histórico cifrado temporário, relógio ajustável e a
/// assinatura dos eventos.
struct Ambiente {
    motor: Arc<MotorFalso>,
    historico: Arc<Historico>,
    relogio: Arc<RelogioAjustavel>,
    baixador: Arc<BaixadorFalso>,
    fotos: Fotos,
    eventos: Assinatura,
    pasta: PathBuf,
    _temporaria: TempDir,
}

fn ambiente() -> Ambiente {
    ambiente_com(PreparadorFalso { falha: None })
}

fn ambiente_com(preparador: PreparadorFalso) -> Ambiente {
    let temporaria = tempfile::tempdir().expect("pasta temporária");
    let caminho = temporaria.path().join("historico.db");
    let historico = Arc::new(Historico::abrir(&caminho, &CHAVE).expect("abrir histórico"));
    let leitura = Arc::new(Historico::abrir_leitura(&caminho, &CHAVE).expect("abrir leitura"));
    let motor = Arc::new(MotorFalso::default());
    let relogio = Arc::new(RelogioAjustavel(Mutex::new(
        Timestamp::from_second(INICIO).expect("instante"),
    )));
    let publicador = Publicador::default();
    let eventos = publicador.assinar(100);
    let servico = Servico::novo(
        motor.clone(),
        Arc::clone(&historico),
        leitura,
        publicador,
        relogio.clone(),
    );
    let pasta = temporaria.path().join("fotos");
    let baixador = Arc::new(BaixadorFalso::default());
    let fotos = Fotos::com(
        servico,
        pasta.clone(),
        baixador.clone(),
        Arc::new(preparador),
    );
    Ambiente {
        motor,
        historico,
        relogio,
        baixador,
        fotos,
        eventos,
        pasta,
        _temporaria: temporaria,
    }
}

impl Ambiente {
    fn avancar(&self, segundos: i64) {
        let mut agora = self.relogio.0.lock().expect("trava do relógio");
        *agora = Timestamp::from_second(agora.as_second() + segundos).expect("instante");
    }

    /// Programa a foto que o WhatsApp devolve na próxima consulta.
    fn foto_no_whatsapp(&self, id: &str) {
        self.motor.programar(
            "buscar_foto",
            Ok::<_, ErroMotor>(ConsultaFoto::Encontrada(InfoFoto {
                id: id.to_owned(),
                url: "http://x".to_owned(),
                direct_path: None,
            })),
        );
    }

    fn consultas(&self) -> Vec<String> {
        self.motor
            .chamadas()
            .into_iter()
            .filter(|c| c.metodo == "buscar_foto")
            .map(|c| c.detalhe)
            .collect()
    }

    fn chamadas(&self, metodo: &str) -> Vec<String> {
        self.motor
            .chamadas()
            .into_iter()
            .filter(|c| c.metodo == metodo)
            .map(|c| c.detalhe)
            .collect()
    }

    fn foto_id(&self, jid: &str) -> String {
        self.historico.foto_de(jid).expect("foto no histórico").0
    }

    /// Espera o evento "conversa" da foto que chegou.
    async fn conversa_avisada(&mut self) -> String {
        let evento = tokio::time::timeout(TETO, self.eventos.receber())
            .await
            .expect("o evento chega dentro do teto")
            .expect("assinatura aberta");
        match evento.as_ref() {
            Evento::Conversa(conversa) => conversa.jid.clone(),
            outro => panic!("evento inesperado: {outro:?}"),
        }
    }
}

/// Espera a condição valer (com teto, só para não travar o teste).
async fn ate(condicao: impl Fn() -> bool, o_que: &str) {
    tokio::time::timeout(TETO, async {
        while !condicao() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("não aconteceu: {o_que}"));
}

fn nome(caminho: &Path) -> &str {
    caminho
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
}

#[tokio::test(start_paused = true)]
async fn fotos_cache_limite_e_sem_foto() {
    let a = ambiente();
    a.foto_no_whatsapp("F1");

    let caminho = a.fotos.obter(GRUPO).await;
    let caminho = caminho.expect("primeira busca");
    assert_eq!(nome(&caminho), "F1.jpg");
    assert_eq!(std::fs::read(&caminho).expect("arquivo"), b"jpg");

    let de_novo = a.fotos.obter(GRUPO).await;
    assert!(de_novo.is_ok(), "{de_novo:?}");
    assert_eq!(
        a.consultas().len(),
        1,
        "dentro de 7 dias usa o cache sem pedir"
    );

    a.avancar(OITO_DIAS);
    a.motor
        .programar("buscar_foto", Ok::<_, ErroMotor>(ConsultaFoto::Inalterada));
    let vencida = a.fotos.obter(GRUPO).await;
    assert!(vencida.is_ok(), "{vencida:?}");
    let consultas = a.consultas();
    assert_eq!(
        consultas.len(),
        2,
        "depois de 7 dias pergunta de novo (e a foto não mudou)"
    );
    assert!(
        consultas[1].contains("Some(\"F1\")"),
        "pergunta com o ID que já tem: {consultas:?}"
    );

    a.motor.programar(
        "buscar_foto",
        Err::<ConsultaFoto, _>(ErroMotor::FotoNaoDefinida),
    );
    let sem_foto = a.fotos.obter(MARCOS).await;
    assert!(
        matches!(sem_foto, Err(ErroFoto::SemFoto)),
        "sem foto: {sem_foto:?}"
    );
    let sem_foto = a.fotos.obter(MARCOS).await;
    assert!(
        matches!(sem_foto, Err(ErroFoto::SemFoto)) && a.consultas().len() == 3,
        "sem foto também fica em cache: {sem_foto:?} {}",
        a.consultas().len()
    );

    // Sem vez na fila, quem desiste não chega ao WhatsApp.
    let desistiu = tokio::time::timeout(
        Duration::from_millis(500),
        a.fotos.obter("5599@s.whatsapp.net"),
    )
    .await;
    assert!(desistiu.is_err(), "deveria esperar a vez: {desistiu:?}");
    assert_eq!(a.consultas().len(), 3);
}

#[tokio::test(start_paused = true)]
async fn fotos_no_maximo_uma_busca_por_segundo() {
    let a = ambiente();
    let inicio = Instant::now();
    let mut vezes = Vec::new();
    for (id, conversa) in [("F1", GRUPO), ("F2", MARCOS), ("F3", "5599@s.whatsapp.net")] {
        a.foto_no_whatsapp(id);
        a.fotos.obter(conversa).await.expect("busca");
        vezes.push(inicio.elapsed());
    }

    assert_eq!(
        vezes,
        [
            Duration::ZERO,
            Duration::from_secs(1),
            Duration::from_secs(2)
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn fotos_quem_desiste_da_fila_nao_atrasa_a_seguinte() {
    let a = ambiente();
    let inicio = Instant::now();
    a.foto_no_whatsapp("F1");
    a.fotos.obter(GRUPO).await.expect("primeira");

    let desistiu = tokio::time::timeout(Duration::from_millis(500), a.fotos.obter(MARCOS)).await;
    a.foto_no_whatsapp("F3");
    a.fotos
        .obter("5599@s.whatsapp.net")
        .await
        .expect("a seguinte");

    assert!(desistiu.is_err(), "deveria esperar a vez: {desistiu:?}");
    assert_eq!(
        inicio.elapsed(),
        Duration::from_secs(1),
        "a vez de quem desistiu fica livre"
    );
    assert_eq!(a.consultas().len(), 2);
}

#[tokio::test]
async fn foto_consultas_simultaneas_da_mesma_conversa_viram_uma() {
    let a = ambiente();
    a.foto_no_whatsapp("F1");
    let (soltar, portao) = mpsc::channel();
    *a.baixador.portao.lock().expect("portão") = Some(portao);
    let fotos = a.fotos.clone();
    let primeira = tokio::spawn(async move { fotos.obter(GRUPO).await });
    ate(
        || a.baixador.vezes.load(Ordering::SeqCst) == 1,
        "a primeira baixa a foto",
    )
    .await;
    let fotos = a.fotos.clone();
    let segunda = tokio::spawn(async move { fotos.obter(GRUPO).await });
    ate(
        || a.fotos.consultas_esperando() == 1,
        "a segunda espera a consulta da primeira",
    )
    .await;

    soltar.send(()).expect("soltar o download");
    let primeira = primeira.await.expect("tarefa");
    let segunda = segunda.await.expect("tarefa");

    assert_eq!(primeira.as_deref().map(nome).ok(), Some("F1.jpg"));
    assert_eq!(segunda.as_deref().map(nome).ok(), Some("F1.jpg"));
    assert_eq!(a.consultas().len(), 1, "uma consulta por conversa");
}

#[tokio::test(start_paused = true)]
async fn foto_nao_bloqueia_e_avisa_quando_chega() {
    let mut a = ambiente();
    a.foto_no_whatsapp("F1");
    let (soltar, portao) = mpsc::channel();
    *a.baixador.portao.lock().expect("portão") = Some(portao);

    let primeira = a.fotos.foto(GRUPO).await;
    assert!(
        matches!(primeira, Err(ErroFoto::Pendente)),
        "sem cache deveria responder na hora como pendente: {primeira:?}"
    );
    let segunda = a.fotos.foto(GRUPO).await;
    assert!(
        matches!(segunda, Err(ErroFoto::Pendente)),
        "segundo pedido enquanto busca: {segunda:?}"
    );
    soltar.send(()).expect("soltar o download");
    assert_eq!(a.conversa_avisada().await, GRUPO);

    let depois = a.fotos.foto(GRUPO).await;
    assert_eq!(
        depois.as_deref().map(nome).ok(),
        Some("F1.jpg"),
        "depois de buscada vem do cache: {depois:?}"
    );
    assert_eq!(
        a.consultas().len(),
        1,
        "buscas repetidas foram deduplicadas"
    );
}

/// Fotos buscadas no mesmo dia vencem juntas: sem servir a que está no disco, todas somem da
/// lista de uma vez e voltam uma por segundo.
#[tokio::test(start_paused = true)]
async fn foto_vencida_continua_ate_a_resposta_chegar() {
    let mut a = ambiente();
    a.foto_no_whatsapp("F1");
    a.fotos.obter(GRUPO).await.expect("primeira busca");

    a.avancar(OITO_DIAS);
    a.foto_no_whatsapp("F2");
    let vencida = a.fotos.foto(GRUPO).await;
    assert_eq!(
        vencida.as_deref().map(nome).ok(),
        Some("F1.jpg"),
        "vencida deveria continuar servida: {vencida:?}"
    );
    a.conversa_avisada().await;
    let nova = a.fotos.foto(GRUPO).await;
    assert_eq!(
        nova.as_deref().map(nome).ok(),
        Some("F2.jpg"),
        "depois da resposta vem a nova: {nova:?}"
    );
    assert_eq!(a.consultas().len(), 2);
    assert!(
        !a.pasta.join("F1.jpg").exists(),
        "a foto trocada sai do disco"
    );

    // Troca avisada pelo WhatsApp (invalidar_foto): a atual fica até a nova chegar.
    a.historico.invalidar_foto(GRUPO).expect("invalidar");
    a.foto_no_whatsapp("F3");
    let invalidada = a.fotos.foto(GRUPO).await;
    assert_eq!(
        invalidada.as_deref().map(nome).ok(),
        Some("F2.jpg"),
        "invalidada deveria continuar servida: {invalidada:?}"
    );
    a.conversa_avisada().await;
    let trocada = a.fotos.foto(GRUPO).await;
    assert_eq!(
        trocada.as_deref().map(nome).ok(),
        Some("F3.jpg"),
        "foto trocada: {trocada:?}"
    );

    // Sem foto e vencida: nada no disco para servir, continua pendente.
    a.motor.programar(
        "buscar_foto",
        Err::<ConsultaFoto, _>(ErroMotor::FotoNaoDefinida),
    );
    let sem_foto = a.fotos.obter(MARCOS).await;
    assert!(
        matches!(sem_foto, Err(ErroFoto::SemFoto)),
        "sem foto: {sem_foto:?}"
    );
    a.avancar(OITO_DIAS);
    a.motor.programar(
        "buscar_foto",
        Err::<ConsultaFoto, _>(ErroMotor::FotoNaoDefinida),
    );
    let pendente = a.fotos.foto(MARCOS).await;
    assert!(
        matches!(pendente, Err(ErroFoto::Pendente)),
        "sem foto vencida deveria ficar pendente: {pendente:?}"
    );
    assert_eq!(a.conversa_avisada().await, MARCOS);
}

#[tokio::test]
async fn foto_do_grupo() {
    let mut a = ambiente();
    a.motor
        .programar("definir_foto", Ok::<_, ErroMotor>("999".to_owned()));

    a.fotos
        .definir_foto_grupo(GRUPO, b"png".to_vec())
        .await
        .expect("trocar");

    assert_eq!(
        a.chamadas("definir_foto"),
        [format!(
            "{:?}",
            (AlvoFoto::Grupo(jid(GRUPO)), b"jpeg:png".len())
        )],
        "foto enviada"
    );
    assert_eq!(
        std::fs::read(a.pasta.join("999.jpg")).expect("no cache"),
        b"jpeg:png",
        "a foto preparada já entra no cache"
    );
    assert_eq!(a.foto_id(GRUPO), "999", "id da foto nova");
    assert_eq!(a.conversa_avisada().await, GRUPO);

    a.fotos.remover_foto_grupo(GRUPO).await.expect("remover");

    assert_eq!(
        a.chamadas("remover_foto"),
        [format!("{:?}", AlvoFoto::Grupo(jid(GRUPO)))],
        "remover foto"
    );
    assert_eq!(a.foto_id(GRUPO), "", "foto removida");
    assert_eq!(a.conversa_avisada().await, GRUPO);
}

#[tokio::test]
async fn foto_temporarios_abandonados_saem_na_gravacao() {
    let a = ambiente();
    std::fs::create_dir_all(&a.pasta).expect("pasta");
    let abandonado = a.pasta.join(".gravando-F1.jpg.1-0");
    let recente = a.pasta.join(".gravando-F2.jpg.1-1");
    for (caminho, idade) in [(&abandonado, 7200), (&recente, 600)] {
        std::fs::write(caminho, b"parcial").expect("temporário");
        let uso = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs((INICIO - idade) as u64);
        std::fs::File::options()
            .write(true)
            .open(caminho)
            .and_then(|f| f.set_modified(uso))
            .expect("idade");
    }
    a.motor
        .programar("definir_foto", Ok::<_, ErroMotor>("999".to_owned()));

    a.fotos
        .definir_foto_grupo(GRUPO, b"png".to_vec())
        .await
        .expect("trocar");

    assert!(!abandonado.exists(), "parado há 2 h sai");
    assert!(recente.exists(), "parado há 10 min fica");
    assert!(a.pasta.join("999.jpg").exists());
}

#[tokio::test]
async fn foto_do_grupo_so_em_grupo_e_ate_20_mb() {
    let a = ambiente();

    let direta = a.fotos.definir_foto_grupo(MARCOS, b"png".to_vec()).await;
    let grande = a
        .fotos
        .definir_foto_grupo(GRUPO, vec![0; (20 << 20) + 1])
        .await;
    let remover_direta = a.fotos.remover_foto_grupo(MARCOS).await;

    assert!(matches!(direta, Err(ErroFoto::NaoEGrupo)), "{direta:?}");
    assert!(matches!(grande, Err(ErroFoto::ImagemGrande)), "{grande:?}");
    assert!(
        matches!(remover_direta, Err(ErroFoto::NaoEGrupo)),
        "{remover_direta:?}"
    );
    assert!(a.chamadas("definir_foto").is_empty() && a.chamadas("remover_foto").is_empty());
}

#[tokio::test]
async fn foto_perfil_vai_sem_alvo_e_entra_no_cache() {
    let mut a = ambiente();
    a.motor
        .programar("definir_foto", Ok::<_, ErroMotor>("999".to_owned()));

    a.fotos
        .definir_foto_perfil(b"png".to_vec())
        .await
        .expect("trocar");

    // Sem alvo, o pedido troca a foto da própria conta.
    assert_eq!(
        a.chamadas("definir_foto"),
        [format!("{:?}", (AlvoFoto::Propria, b"jpeg:png".len()))],
        "foto enviada"
    );
    assert_eq!(a.foto_id(TELEFONE_PROPRIO), "999", "id da foto nova");
    assert_eq!(
        std::fs::read(a.pasta.join("999.jpg")).expect("no cache"),
        b"jpeg:png"
    );
    assert_eq!(a.conversa_avisada().await, TELEFONE_PROPRIO);
    let vazia = a.fotos.definir_foto_perfil(Vec::new()).await;
    assert!(
        matches!(&vazia, Err(ErroFoto::PerfilInvalido(_))),
        "foto vazia: {vazia:?}"
    );
    assert_eq!(
        vazia.map_err(|e| e.to_string()).err().as_deref(),
        Some("perfil inválido: escolha uma imagem")
    );
}

#[tokio::test]
async fn foto_perfil_que_nao_decodifica_e_pedido_invalido() {
    let a = ambiente_com(PreparadorFalso {
        falha: Some("ffmpeg: dados inválidos"),
    });

    let erro = a.fotos.definir_foto_perfil(b"png truncado".to_vec()).await;

    assert!(
        matches!(&erro, Err(ErroFoto::PerfilInvalido(_))),
        "imagem que não decodifica é erro do pedido (400), não do servidor: {erro:?}"
    );
    assert_eq!(
        erro.map_err(|e| e.to_string()).err().as_deref(),
        Some("perfil inválido: a imagem não pôde ser lida (ffmpeg: dados inválidos)")
    );
    assert!(a.chamadas("definir_foto").is_empty());
}

#[tokio::test]
async fn foto_quadrada_com_ffmpeg() {
    let png = png_300x200();

    let jpeg = FotoQuadrada.preparar(png).await.expect("preparar");

    assert_eq!(dimensoes_jpeg(&jpeg), Some((640, 640)), "JPEG 640x640");
}

/// Um PNG preto de 300x200 gerado pelo próprio ffmpeg, que o serviço exige na máquina.
fn png_300x200() -> Vec<u8> {
    let saida = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=300x200",
            "-frames:v",
            "1",
            "-f",
            "image2",
            "-c:v",
            "png",
            "pipe:1",
        ])
        .output()
        .expect("ffmpeg instalado");
    assert!(saida.status.success(), "ffmpeg gerando o PNG: {saida:?}");
    saida.stdout
}

/// Largura e altura do quadro SOF de um JPEG; `None` se não for JPEG.
fn dimensoes_jpeg(jpeg: &[u8]) -> Option<(u16, u16)> {
    if !jpeg.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut i = 2;
    while i + 9 < jpeg.len() {
        if jpeg[i] != 0xff {
            return None;
        }
        let marcador = jpeg[i + 1];
        let tamanho = usize::from(u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]));
        if matches!(marcador, 0xc0..=0xc3) {
            let altura = u16::from_be_bytes([jpeg[i + 5], jpeg[i + 6]]);
            let largura = u16::from_be_bytes([jpeg[i + 7], jpeg[i + 8]]);
            return Some((largura, altura));
        }
        i += 2 + tamanho;
    }
    None
}

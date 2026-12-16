//! Estado das chamadas no serviço: tocar, atender, prazos, ocupado, chamada feita e registro.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tokio::sync::{Notify, Semaphore};

use zap_api::{EstadoChamada, Evento, ItemTranscricao};
use zap_historico::{RegistroChamada, SituacaoChamada};
use zap_motor_contrato::ErroMotor;
use zap_motor_contrato::{
    CanaisAudio, ChamadaRecebida, EventoChamada, EventoMotor, MotivoFim, PEDACOS_NO_ALTO_FALANTE,
    ParLidTelefone, async_trait,
};
use zap_servico::{
    Chamadas, Conta, Entrada, ErroChamada, PRAZO_ATENDER, PRAZO_TOQUE, PontaAudio, ResultadoLigacao,
};

use crate::acoes::AmbienteAcoes;
use crate::apoio::{MARCOS, jid};
use crate::rotas::AmbienteRotas;

const LIA: &str = "551190000031@s.whatsapp.net";

/// Quando a chamada começou a tocar, no horário do servidor.
const EM: i64 = 900;

/// Confere se a linha da chamada `id` está na conversa.
type ConferirLinha = Box<dyn Fn(&str) -> bool + Send + Sync>;

/// A ponta de áudio falsa: decide a entrada pelo que o teste mandou e guarda os lados do áudio.
#[derive(Default)]
struct PontaFalsa {
    recusar: bool,
    /// O `iniciada` diz que a ponta já não leva a chamada (o agente caiu).
    sem_ponta: bool,
    /// Os canais entregues ao motor e o ouvido de cada um, vivos até o fim do teste.
    abertas: Mutex<Vec<(CanaisAudio, async_channel::Receiver<Vec<i16>>)>>,
    encerradas: Mutex<Vec<(String, SituacaoChamada)>>,
    /// Com portão, o `abrir` avisa em `entrou` e espera o teste soltar uma licença.
    portao: Option<Arc<Semaphore>>,
    entrou: Notify,
    /// Se a linha da chamada já estava na conversa quando a ponta soube do fim.
    linha_no_fim: OnceLock<ConferirLinha>,
    linhas_no_fim: Mutex<Vec<bool>>,
}

impl PontaFalsa {
    fn com_portao() -> (Self, Arc<Semaphore>) {
        let portao = Arc::new(Semaphore::new(0));
        let ponta = Self {
            portao: Some(Arc::clone(&portao)),
            ..Self::default()
        };
        (ponta, portao)
    }
}

#[async_trait]
impl PontaAudio for PontaFalsa {
    async fn entrada(&self, _chamada: &ChamadaRecebida, _com: &str) -> Entrada {
        if self.recusar {
            Entrada::Recusar
        } else {
            Entrada::Tocar
        }
    }

    async fn abrir(&self, _com: &str, _de_mim: bool) -> Result<CanaisAudio, String> {
        self.entrou.notify_one();
        if let Some(portao) = &self.portao {
            portao.acquire().await.expect("portão aberto").forget();
        }
        let (_, microfone) = async_channel::bounded(5);
        let (alto_falante, ouvido) = async_channel::bounded(PEDACOS_NO_ALTO_FALANTE);
        let canais = CanaisAudio {
            microfone,
            alto_falante,
        };
        self.abertas
            .lock()
            .expect("trava")
            .push((canais.clone(), ouvido));
        Ok(canais)
    }

    fn iniciada(&self, _estado: &EstadoChamada) -> bool {
        !self.sem_ponta
    }

    fn encerrada(&self, id: &str, situacao: SituacaoChamada, _motivo: MotivoFim) {
        if let Some(conferir) = self.linha_no_fim.get() {
            self.linhas_no_fim.lock().expect("trava").push(conferir(id));
        }
        self.encerradas
            .lock()
            .expect("trava")
            .push((id.to_owned(), situacao));
    }
}

struct Teste {
    base: AmbienteAcoes,
    ponta: Arc<PontaFalsa>,
    chamadas: Chamadas,
}

impl Teste {
    fn novo() -> Self {
        Self::com_ponta(PontaFalsa::default())
    }

    fn com_ponta(ponta: PontaFalsa) -> Self {
        let base = AmbienteAcoes::novo();
        let ponta = Arc::new(ponta);
        let historico = Arc::clone(&base.historico);
        let _ = ponta.linha_no_fim.set(Box::new(move |id: &str| {
            [MARCOS, LIA]
                .iter()
                .any(|conversa| historico.mensagem_por_id(conversa, id).is_ok())
        }));
        let chamadas = Chamadas::nova(base.servico.clone(), ponta.clone());
        Self {
            base,
            ponta,
            chamadas,
        }
    }

    /// A chamada `id` de `de` começa a tocar.
    async fn chegar(&self, id: &str, de: &str) {
        let recebida = ChamadaRecebida {
            em: EM,
            ..self.base.motor.chamar_entrada(id, jid(de))
        };
        self.chamadas
            .receber(EventoMotor::ChamadaRecebida(recebida))
            .await;
    }

    /// O motor avisa que a chamada `id` parou de tocar.
    async fn parar(&self, id: &str, motivo: MotivoFim) {
        self.chamadas
            .receber(EventoMotor::ChamadaEncerrada {
                id: id.to_owned(),
                de: jid(MARCOS),
                em: EM,
                motivo,
            })
            .await;
    }

    /// O próximo estado publicado da chamada.
    async fn estado(&mut self) -> EstadoChamada {
        match self.base.proximo("chamada").await.as_ref() {
            Evento::Chamada(estado) => estado.clone(),
            outro => panic!("evento inesperado: {outro:?}"),
        }
    }

    /// Situação, duração e direção da chamada `id` na conversa.
    fn registro(&self, conversa: &str, id: &str) -> (String, i64, bool) {
        let linha = self
            .base
            .historico
            .mensagem_por_id(conversa, id)
            .expect("linha da chamada");
        let chamada = linha.chamada.expect("a linha é de chamada");
        (chamada.situacao, chamada.duracao, linha.de_mim)
    }

    fn linhas(&self) -> String {
        self.base.linha("SELECT count(*) FROM chamadas")[0].clone()
    }
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_atendida_encerra_com_a_duracao_desde_a_conexao() {
    let mut t = Teste::novo();
    t.chegar("C1", MARCOS).await;
    let tocando = t.estado().await;
    assert_eq!(
        (
            tocando.estado.as_str(),
            tocando.id.as_str(),
            tocando.com.as_str()
        ),
        ("tocando", "C1", MARCOS)
    );

    t.chamadas.atender("C1").await.expect("atender");
    assert_eq!(t.estado().await.estado, "em_chamada");
    let falsa = t
        .base
        .motor
        .chamada("C1")
        .expect("chamada atendida no motor");
    falsa.conectar();
    let conectada = t.estado().await;
    assert_eq!(conectada.conectada_em, 1000, "o relógio do serviço");
    tokio::time::advance(Duration::from_secs(75)).await;
    falsa.encerrar(MotivoFim::Desligou);

    assert_eq!(t.estado().await.estado, "encerrada");
    assert_eq!(t.registro(MARCOS, "C1"), ("atendida".to_owned(), 75, false));
    assert_eq!(
        *t.ponta.encerradas.lock().expect("trava"),
        [("C1".to_owned(), SituacaoChamada::Atendida)]
    );
    assert!(t.chamadas.estado().is_none());
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_pelo_lid_que_o_motor_conhece_vai_para_a_conversa_do_telefone() {
    let mut t = Teste::novo();
    t.base.motor.programar(
        "par_lid",
        Ok::<_, ErroMotor>(Some(ParLidTelefone {
            lid: jid("777@lid"),
            telefone: jid(MARCOS),
        })),
    );
    t.chegar("C1", "777@lid").await;
    assert_eq!(t.estado().await.com, MARCOS);
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_que_ninguem_atende_vira_perdida_no_prazo_do_toque() {
    let mut t = Teste::novo();
    t.chegar("C1", MARCOS).await;
    t.estado().await;

    tokio::time::advance(PRAZO_TOQUE - Duration::from_secs(1)).await;
    assert!(t.chamadas.estado().is_some(), "ainda toca antes do prazo");
    tokio::time::advance(Duration::from_secs(1)).await;

    assert_eq!(t.estado().await.estado, "encerrada");
    assert_eq!(t.registro(MARCOS, "C1"), ("perdida".to_owned(), 0, false));
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_fim_repetido_deixa_uma_linha_e_um_fim_so() {
    let mut t = Teste::novo();
    t.chegar("C1", MARCOS).await;
    t.estado().await;

    t.parar("C1", MotivoFim::Perdida).await;
    t.parar("C1", MotivoFim::Perdida).await;
    tokio::time::advance(PRAZO_TOQUE).await;
    tokio::task::yield_now().await;

    assert_eq!(t.estado().await.estado, "encerrada");
    assert!(
        !t.base.publicados().contains(&"chamada"),
        "o fim saiu uma vez só"
    );
    assert_eq!(t.linhas(), "1");
    assert_eq!(t.registro(MARCOS, "C1").0, "perdida");
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_que_chega_durante_outra_e_recusada_e_fica_perdida() {
    let t = Teste::novo();
    t.chegar("C1", MARCOS).await;
    t.chamadas.atender("C1").await.expect("atender");

    t.chegar("C2", LIA).await;

    assert_eq!(t.base.chamadas("recusar"), [r#""C2""#]);
    assert_eq!(t.registro(LIA, "C2"), ("perdida".to_owned(), 0, false));
    assert_eq!(
        t.chamadas.estado().map(|e| e.id).as_deref(),
        Some("C1"),
        "a primeira continua"
    );
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_feita_sem_resposta_e_desligada_no_prazo() {
    let mut t = Teste::novo();
    let ligacao = t.chamadas.ligar(MARCOS).await.expect("ligar");
    let chamando = t.estado().await;
    assert_eq!(
        (chamando.estado.as_str(), chamando.de_mim),
        ("chamando", true)
    );

    tokio::time::advance(PRAZO_ATENDER).await;

    assert_eq!(t.estado().await.estado, "encerrada");
    let falsa = t.base.motor.chamada(&ligacao.id).expect("chamada feita");
    assert!(falsa.desligada(), "desligada pelo prazo");
    assert_eq!(
        ligacao.resultado.await.expect("resultado"),
        ResultadoLigacao::NaoAtendida
    );
    assert_eq!(
        t.registro(MARCOS, &ligacao.id),
        ("perdida".to_owned(), 0, true)
    );
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_sem_ponta_no_inicio_e_desligada() {
    let t = Teste::com_ponta(PontaFalsa {
        sem_ponta: true,
        ..PontaFalsa::default()
    });

    let ligacao = t.chamadas.ligar(MARCOS).await.expect("ligar");
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), ligacao.resultado)
            .await
            .expect("a chamada sem ponta acaba logo")
            .expect("resultado"),
        ResultadoLigacao::NaoAtendida
    );
    let falsa = t.base.motor.chamada(&ligacao.id).expect("chamada feita");
    assert!(falsa.desligada(), "a conta desligou a chamada feita");

    t.chegar("C2", LIA).await;
    t.chamadas.atender("C2").await.expect("atender");
    let falsa = t.base.motor.chamada("C2").expect("chamada atendida");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !falsa.desligada() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("a conta desligou a chamada atendida");
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_fim_do_servico_desliga_e_grava() {
    let mut t = Teste::novo();
    t.chegar("C1", MARCOS).await;
    t.chamadas.atender("C1").await.expect("atender");
    let falsa = t.base.motor.chamada("C1").expect("chamada atendida");
    falsa.conectar();
    while t.estado().await.conectada_em == 0 {}
    tokio::time::advance(Duration::from_secs(20)).await;

    tokio::time::timeout(Duration::from_secs(5), t.chamadas.encerrar())
        .await
        .expect("a chamada acaba registrada");

    assert!(falsa.desligada());
    assert_eq!(t.registro(MARCOS, "C1"), ("atendida".to_owned(), 20, false));
    assert!(t.chamadas.estado().is_none(), "a conta ficou livre");
    // Sem chamada, volta na hora.
    tokio::time::timeout(Duration::from_secs(5), t.chamadas.encerrar())
        .await
        .expect("sem chamada");
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_feita_e_recusada_do_outro_lado() {
    let mut t = Teste::novo();
    let ligacao = t.chamadas.ligar(MARCOS).await.expect("ligar");
    t.estado().await;
    assert!(
        matches!(
            t.chamadas.ligar(LIA).await,
            Err(zap_servico::ErroChamada::Ocupado)
        ),
        "uma chamada por vez"
    );

    t.base
        .motor
        .chamada(&ligacao.id)
        .expect("chamada feita")
        .encerrar(MotivoFim::Recusada);

    assert_eq!(t.estado().await.estado, "encerrada");
    assert_eq!(
        ligacao.resultado.await.expect("resultado"),
        ResultadoLigacao::Recusada
    );
    assert_eq!(
        t.registro(MARCOS, &ligacao.id),
        ("recusada".to_owned(), 0, true)
    );
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_recusada_pela_rota() {
    let t = Teste::novo();
    let chamadas = t.chamadas.clone();
    let mut rotas = AmbienteRotas::sobre(t.base, Conta::principal(), |api, _, _| api)
        .com_chamadas(chamadas.clone(), true);
    let recebida = ChamadaRecebida {
        em: EM,
        ..rotas.motor().chamar_entrada("C1", jid(MARCOS))
    };
    chamadas
        .receber(EventoMotor::ChamadaRecebida(recebida))
        .await;

    let resposta = rotas.post("/chamadas/recusar", r#"{"id":"C1"}"#).await;

    assert_eq!(resposta.status, 200, "{resposta:?}");
    assert_eq!(rotas.base.chamadas("recusar"), [r#""C1""#]);
    assert_eq!(rotas.base.proximo("chamada").await.nome(), "chamada");
    let linha = rotas
        .base
        .historico
        .mensagem_por_id(MARCOS, "C1")
        .expect("linha");
    assert_eq!(
        linha.chamada.map(|c| c.situacao).as_deref(),
        Some("recusada")
    );
    let de_novo = rotas.post("/chamadas/recusar", r#"{"id":"C1"}"#).await;
    assert_eq!(de_novo.status, 409, "{de_novo:?}");
}

#[tokio::test]
async fn estado_chamada_transcricao_pela_rota() {
    let t = Teste::novo();
    let chamadas = t.chamadas.clone();
    let rotas = AmbienteRotas::sobre(t.base, Conta::principal(), |api, _, _| api)
        .com_chamadas(chamadas, true);
    let historico = &rotas.base.historico;
    historico
        .gravar_chamada(&RegistroChamada {
            conversa: MARCOS.to_owned(),
            id: "C1".to_owned(),
            de_mim: false,
            em: EM,
            situacao: SituacaoChamada::Atendida,
            duracao: 40,
            video: false,
        })
        .expect("registro");
    historico
        .gravar_transcricao(
            "C1",
            &[ItemTranscricao {
                quem: "agente".to_owned(),
                texto: "Mandei no grupo.".to_owned(),
                em_ms: 1500,
            }],
        )
        .expect("transcrição");

    let gravada = rotas.get("/chamadas/transcricao?id=C1").await;
    let desconhecida = rotas.get("/chamadas/transcricao?id=C9").await;

    assert_eq!(gravada.status, 200, "{gravada:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&gravada.corpo).expect("JSON"),
        serde_json::json!({"itens": [{"quem": "agente", "texto": "Mandei no grupo.", "em_ms": 1500}]})
    );
    assert_eq!(desconhecida.status, 404, "{desconhecida:?}");
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_recusada_pela_ponta_fica_perdida() {
    let t = Teste::com_ponta(PontaFalsa {
        recusar: true,
        ..PontaFalsa::default()
    });

    t.chegar("C1", MARCOS).await;

    assert_eq!(t.base.chamadas("recusar"), [r#""C1""#]);
    assert_eq!(t.registro(MARCOS, "C1").0, "perdida");
    assert!(t.chamadas.estado().is_none());
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_feita_continua_quando_quem_pediu_desiste() {
    let (ponta, portao) = PontaFalsa::com_portao();
    let mut t = Teste::com_ponta(ponta);

    let pedido = tokio::time::timeout(Duration::from_millis(1), t.chamadas.ligar(MARCOS)).await;
    assert!(pedido.is_err(), "o pedido desistiu enquanto o áudio abria");
    portao.add_permits(1);

    let chamando = t.estado().await;
    assert_eq!(
        (chamando.estado.as_str(), chamando.id.as_str()),
        ("chamando", "SAIDA1")
    );
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_atender_cancelado_nao_prende_a_chamada_tocando() {
    let (ponta, portao) = PontaFalsa::com_portao();
    let mut t = Teste::com_ponta(ponta);
    t.chegar("C1", MARCOS).await;
    t.estado().await;

    let pedido = tokio::time::timeout(Duration::from_millis(1), t.chamadas.atender("C1")).await;
    assert!(pedido.is_err(), "o pedido desistiu enquanto o áudio abria");
    portao.add_permits(1);

    assert_eq!(t.estado().await.estado, "em_chamada");
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_atender_que_falha_depois_do_prazo_fica_perdida() {
    let (ponta, portao) = PontaFalsa::com_portao();
    let mut t = Teste::com_ponta(ponta);
    t.chegar("C1", MARCOS).await;
    t.estado().await;
    t.base
        .motor
        .programar::<Result<(), ErroMotor>>("atender", Err(ErroMotor::PrazoEsgotado));
    let atender = tokio::spawn({
        let chamadas = t.chamadas.clone();
        async move { chamadas.atender("C1").await }
    });
    t.ponta.entrou.notified().await;

    tokio::time::advance(PRAZO_TOQUE).await;
    portao.add_permits(1);

    assert!(matches!(
        atender.await.expect("tarefa"),
        Err(ErroChamada::Motor(_))
    ));
    assert_eq!(t.estado().await.estado, "encerrada");
    assert_eq!(t.registro(MARCOS, "C1").0, "perdida");
    assert!(t.chamadas.estado().is_none());
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_fim_durante_o_atender_que_falha_conclui_a_chamada() {
    let (ponta, portao) = PontaFalsa::com_portao();
    let mut t = Teste::com_ponta(ponta);
    t.chegar("C1", MARCOS).await;
    t.estado().await;
    t.base
        .motor
        .programar::<Result<(), ErroMotor>>("atender", Err(ErroMotor::PrazoEsgotado));
    let atender = tokio::spawn({
        let chamadas = t.chamadas.clone();
        async move { chamadas.atender("C1").await }
    });
    t.ponta.entrou.notified().await;

    t.parar("C1", MotivoFim::AtendidaEmOutro).await;
    portao.add_permits(1);

    assert!(atender.await.expect("tarefa").is_err());
    assert_eq!(t.estado().await.estado, "encerrada");
    assert_eq!(t.registro(MARCOS, "C1").0, "atendida");
}

#[tokio::test(start_paused = true)]
async fn estado_chamada_a_ponta_sabe_do_fim_com_a_linha_ja_gravada() {
    let mut t = Teste::novo();
    let ligacao = t.chamadas.ligar(MARCOS).await.expect("ligar");
    t.estado().await;

    t.base
        .motor
        .chamada(&ligacao.id)
        .expect("chamada feita")
        .encerrar(MotivoFim::Recusada);

    assert_eq!(t.estado().await.estado, "encerrada");
    assert_eq!(*t.ponta.linhas_no_fim.lock().expect("trava"), [true]);
}

/// A chamada `id` de `de`, com vídeo, começa a tocar.
async fn chegar_video(t: &Teste, id: &str, de: &str) {
    let recebida = ChamadaRecebida {
        em: EM,
        video: true,
        ..t.base.motor.chamar_entrada(id, jid(de))
    };
    t.chamadas
        .receber(EventoMotor::ChamadaRecebida(recebida))
        .await;
}

#[tokio::test(start_paused = true)]
async fn video_chamada_atendida_sem_camera_liga_a_camera_depois_e_fica_no_historico() {
    let mut t = Teste::novo();
    chegar_video(&t, "C1", MARCOS).await;
    let tocando = t.estado().await;
    assert_eq!(
        (tocando.video, tocando.camera, tocando.camera_do_outro),
        (true, false, true)
    );

    t.chamadas.atender("C1").await.expect("atender");
    let atendida = t.estado().await;
    assert_eq!((atendida.video, atendida.camera), (true, false));
    let falsa = t.base.motor.chamada("C1").expect("chamada atendida");
    assert!(falsa.video().is_none(), "atendida com a câmera desligada");

    t.chamadas.camera(true).await.expect("ligar a câmera");
    assert!(t.estado().await.camera);
    assert!(falsa.video().is_some(), "a câmera chegou ao motor");

    falsa.publicar(EventoChamada::VideoDoOutroLado(false));
    assert!(!t.estado().await.camera_do_outro);

    falsa.encerrar(MotivoFim::Desligou);
    assert_eq!(t.estado().await.estado, "encerrada");
    let linha = t
        .base
        .historico
        .mensagem_por_id(MARCOS, "C1")
        .expect("linha da chamada");
    assert!(linha.chamada.expect("a linha é de chamada").video);
}

#[tokio::test(start_paused = true)]
async fn video_chamada_atendida_com_camera_leva_a_camera_ao_motor() {
    let mut t = Teste::novo();
    chegar_video(&t, "C1", MARCOS).await;
    t.estado().await;

    t.chamadas.atender_com("C1", true).await.expect("atender");

    assert!(t.estado().await.camera);
    let falsa = t.base.motor.chamada("C1").expect("chamada atendida");
    assert!(falsa.video().is_some());
}

#[tokio::test(start_paused = true)]
async fn video_chamada_de_voz_vira_video_pelo_pedido_do_outro_lado() {
    let mut t = Teste::novo();
    let ligacao = t.chamadas.ligar(MARCOS).await.expect("ligar");
    assert!(!t.estado().await.video);
    let falsa = t.base.motor.chamada(&ligacao.id).expect("chamada feita");
    assert!(falsa.video().is_none(), "ligação de voz");

    falsa.publicar(EventoChamada::PedidoDeVideo);
    let pedido = t.estado().await;
    assert_eq!((pedido.pedido_de_video, pedido.video), (true, false));

    t.chamadas.camera(true).await.expect("aceitar o vídeo");
    let aceito = t.estado().await;
    assert_eq!(
        (aceito.pedido_de_video, aceito.video, aceito.camera),
        (false, true, true)
    );
    assert!(falsa.video().is_some());
}

#[tokio::test(start_paused = true)]
async fn video_chamada_feita_com_video_e_camera_desligada_no_meio() {
    let mut t = Teste::novo();
    let ligacao = t.chamadas.ligar_com(MARCOS, true).await.expect("ligar");
    let chamando = t.estado().await;
    assert_eq!((chamando.video, chamando.camera), (true, true));
    let falsa = t.base.motor.chamada(&ligacao.id).expect("chamada feita");
    assert!(falsa.video().is_some(), "a câmera vai junto da oferta");

    t.chamadas.camera(false).await.expect("desligar a câmera");

    let desligada = t.estado().await;
    assert_eq!((desligada.video, desligada.camera), (true, false));
    assert!(falsa.video().is_none());
}

#[tokio::test]
async fn video_chamada_camera_sem_chamada_e_recusada() {
    let t = Teste::novo();
    assert!(matches!(
        t.chamadas.camera(true).await,
        Err(ErroChamada::SemChamada)
    ));
}

/// A janela no WebSocket `/chamadas/video`, num socket de verdade (é o transporte do vídeo): a
/// câmera vai ao motor, o vídeo do outro lado e o pedido de quadro-chave chegam à janela, uma
/// janela por vez, e o fim da chamada fecha o WebSocket.
#[tokio::test(start_paused = true)]
async fn video_chamada_websocket_leva_a_camera_e_traz_o_video() {
    use futures_util::{SinkExt as _, StreamExt as _};
    use tokio::net::UnixStream;
    use tokio_tungstenite::tungstenite::Message;
    use zap_api::{desembrulhar_recebido, embrulhar_camera};
    use zap_motor_contrato::QuadroRecebido;
    use zap_servico::{Escuta, travar_instancia};

    const TETO: Duration = Duration::from_secs(5);
    let t = Teste::novo();
    let chamadas = t.chamadas.clone();
    let mut rotas = AmbienteRotas::sobre(t.base, Conta::principal(), |api, _, _| api)
        .com_chamadas(chamadas.clone(), true);
    let servidor = rotas.servidor();
    let pasta = tempfile::tempdir().expect("pasta do socket");
    let socket = pasta.path().join("zap.sock");
    let trava = travar_instancia(pasta.path()).expect("trava");
    let escuta = Escuta::abrir(&socket, &trava).await.expect("escuta");
    let (parar, encerrar) = tokio::sync::oneshot::channel::<()>();
    let tarefa = tokio::spawn(async move {
        let _trava = trava;
        servidor
            .servir(escuta, async move {
                let _ = encerrar.await;
            })
            .await
    });
    let conectar = || async {
        let stream = UnixStream::connect(&socket).await.expect("socket");
        tokio_tungstenite::client_async("ws://zap/chamadas/video", stream).await
    };

    assert!(conectar().await.is_err(), "sem chamada de vídeo, 409");
    let ligacao = chamadas.ligar_com(MARCOS, true).await.expect("ligar");
    let falsa = rotas.motor().chamada(&ligacao.id).expect("chamada feita");
    let (mut janela, _) = conectar().await.expect("WebSocket do vídeo");
    assert!(conectar().await.is_err(), "uma janela por vez");

    // A janela que chega pede um quadro-chave ao outro lado.
    tokio::time::timeout(TETO, async {
        while falsa.pedidos_de_quadro_chave() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("quadro-chave pedido ao conectar");

    let video = falsa.video().expect("câmera ligada");
    janela
        .send(Message::Binary(
            embrulhar_camera(4500, b"\0\0\0\x01AU").into(),
        ))
        .await
        .expect("câmera");
    let quadro = tokio::time::timeout(TETO, video.camera.recv())
        .await
        .expect("o quadro chega ao motor")
        .expect("canal da câmera");
    assert_eq!(
        (quadro.tempo, quadro.dados.as_slice()),
        (4500, &b"\0\0\0\x01AU"[..])
    );

    video
        .tela
        .send(QuadroRecebido {
            dados: b"\0\0\0\x01OUTRO".to_vec(),
            chave: true,
            orientacao: 2,
        })
        .await
        .expect("tela");
    let recebido = match tokio::time::timeout(TETO, janela.next())
        .await
        .expect("vídeo")
    {
        Some(Ok(Message::Binary(dados))) => dados,
        outro => panic!("esperava vídeo: {outro:?}"),
    };
    assert_eq!(
        desembrulhar_recebido(&recebido),
        Some((true, 2, &b"\0\0\0\x01OUTRO"[..]))
    );

    falsa.publicar(EventoChamada::QuadroChave);
    match tokio::time::timeout(TETO, janela.next())
        .await
        .expect("aviso")
    {
        Some(Ok(Message::Text(texto))) => assert_eq!(texto.as_str(), r#"{"quadroChave":true}"#),
        outro => panic!("esperava o pedido de quadro-chave: {outro:?}"),
    }
    janela
        .send(Message::Text(r#"{"pedirQuadroChave":true}"#.into()))
        .await
        .expect("pedido da janela");
    tokio::time::timeout(TETO, async {
        while falsa.pedidos_de_quadro_chave() < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("o pedido da janela chega ao outro lado");

    falsa.encerrar(MotivoFim::Desligou);
    loop {
        match tokio::time::timeout(TETO, janela.next())
            .await
            .expect("fim")
        {
            Some(Ok(Message::Close(_)) | Err(_)) | None => break,
            Some(Ok(_)) => {}
        }
    }
    parar.send(()).expect("servidor vivo");
    tokio::time::timeout(TETO, tarefa)
        .await
        .expect("o servidor encerra")
        .expect("tarefa do servidor")
        .expect("servir sem erro");
}

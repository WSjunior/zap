//! A ponte de áudio das ligações da conta de agente. O WebSocket `GET /agente/chamada` roda num
//! socket de verdade (é o transporte novo); `/agente/ligar` e `/agente/chamadas/transcricao`
//! passam pelo roteador em memória do mesmo servidor, sobre o mesmo estado.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::UnixStream;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::{self, Message};

use zap_api::{EstadoChamada, Evento, ItemTranscricao};
use zap_historico::{RegistroChamada, SituacaoChamada};
use zap_motor_contrato::{EventoMotor, MotivoFim};
use zap_servico::{Chamadas, Escuta, PRAZO_ATENDER, PonteChamadas, travar_instancia};

use crate::agente::AmbienteAgente;
use crate::apoio::{DONO_AGENTE, LIA_LID, MARCOS, jid};
use crate::rotas::Resposta;

type Agente = WebSocketStream<UnixStream>;

/// Teto das esperas: só estoura se o código travar.
const TETO: Duration = Duration::from_secs(5);

/// A conta de agente com as chamadas ligadas pela ponte e o servidor num socket de verdade.
struct Ponte {
    a: AmbienteAgente,
    chamadas: Chamadas,
    ponte: PonteChamadas,
    socket: PathBuf,
    parar: oneshot::Sender<()>,
    servidor: JoinHandle<std::io::Result<()>>,
    _pasta: TempDir,
}

impl Ponte {
    async fn nova() -> Self {
        let mut a = AmbienteAgente::novo();
        let ponte = PonteChamadas::nova(a.base.servico.clone());
        let chamadas = Chamadas::nova(a.base.servico.clone(), Arc::new(ponte.clone()));
        let servidor = a.com_chamadas(chamadas.clone(), ponte.clone());
        let pasta = tempfile::tempdir().expect("pasta do socket");
        let socket = pasta.path().join("zap.sock");
        let trava = travar_instancia(pasta.path()).expect("trava");
        let escuta = Escuta::abrir(&socket, &trava).await.expect("escuta");
        let (parar, encerrar) = oneshot::channel::<()>();
        let servidor = tokio::spawn(async move {
            let _trava = trava;
            servidor
                .servir(escuta, async move {
                    let _ = encerrar.await;
                })
                .await
        });
        Self {
            a,
            chamadas,
            ponte,
            socket,
            parar,
            servidor,
            _pasta: pasta,
        }
    }

    /// O agente conectado no WebSocket.
    async fn agente(&self) -> Agente {
        self.conectar().await.expect("WebSocket da ponte")
    }

    async fn conectar(&self) -> Result<Agente, tungstenite::Error> {
        let stream = UnixStream::connect(&self.socket).await.expect("socket");
        let (agente, _) =
            tokio_tungstenite::client_async("ws://zap/agente/chamada", stream).await?;
        Ok(agente)
    }

    /// A chamada `id` de `de` começa a tocar.
    async fn chegar(&self, id: &str, de: &str) {
        let recebida = self.a.base.motor.chamar_entrada(id, jid(de));
        self.chamadas
            .receber(EventoMotor::ChamadaRecebida(recebida))
            .await;
    }

    /// O próximo estado publicado da chamada.
    async fn estado(&mut self) -> EstadoChamada {
        match self.a.base.proximo("chamada").await.as_ref() {
            Evento::Chamada(estado) => estado.clone(),
            outro => panic!("evento inesperado: {outro:?}"),
        }
    }

    /// Espera o estado `nome` da chamada.
    async fn ate(&mut self, nome: &str) -> EstadoChamada {
        loop {
            let estado = self.estado().await;
            if estado.estado == nome {
                return estado;
            }
        }
    }

    /// Situação e duração da chamada `id` na conversa.
    fn registro(&self, conversa: &str, id: &str) -> (String, i64) {
        let linha = self
            .a
            .base
            .historico
            .mensagem_por_id(conversa, id)
            .expect("linha da chamada");
        let chamada = linha.chamada.expect("a linha é de chamada");
        (chamada.situacao, chamada.duracao)
    }

    /// Para o servidor e espera ele sair.
    async fn encerrar(self) {
        self.parar.send(()).expect("servidor vivo");
        tokio::time::timeout(TETO, self.servidor)
            .await
            .expect("o servidor encerra")
            .expect("tarefa do servidor")
            .expect("servir sem erro");
    }
}

/// O próximo texto do zap ao agente, pulando o áudio.
async fn texto(agente: &mut Agente) -> Value {
    tokio::time::timeout(TETO, async {
        loop {
            match agente.next().await {
                Some(Ok(Message::Text(texto))) => {
                    return serde_json::from_str(&texto).expect("texto em JSON");
                }
                Some(Ok(Message::Binary(_))) => {}
                outro => panic!("o WebSocket acabou: {outro:?}"),
            }
        }
    })
    .await
    .expect("texto do zap")
}

/// O próximo texto do zap ao agente, ou `None` quando o zap fecha o WebSocket.
async fn texto_ou_fim(agente: &mut Agente) -> Option<Value> {
    tokio::time::timeout(TETO, async {
        loop {
            match agente.next().await {
                Some(Ok(Message::Text(texto))) => {
                    return Some(serde_json::from_str(&texto).expect("texto em JSON"));
                }
                Some(Ok(Message::Binary(_))) => {}
                Some(Ok(Message::Close(_))) | None => return None,
                outro => panic!("o WebSocket falhou: {outro:?}"),
            }
        }
    })
    .await
    .expect("texto ou fim do zap")
}

/// O próximo quadro de áudio do zap ao agente.
async fn quadro(agente: &mut Agente) -> Vec<u8> {
    tokio::time::timeout(TETO, async {
        match agente.next().await {
            Some(Ok(Message::Binary(dados))) => dados.to_vec(),
            outro => panic!("esperava áudio: {outro:?}"),
        }
    })
    .await
    .expect("áudio do zap")
}

/// PCM s16le.
fn pcm(amostras: &[i16]) -> Vec<u8> {
    amostras.iter().flat_map(|a| a.to_le_bytes()).collect()
}

fn corpo(resposta: &Resposta) -> Value {
    serde_json::from_slice(&resposta.corpo).expect("corpo JSON")
}

#[tokio::test(start_paused = true)]
async fn ponte_chamada_entrada_do_dono_passa_audio_e_o_agente_desliga() {
    let p = Ponte::nova().await;
    let mut agente = p.agente().await;

    p.chegar("C1", DONO_AGENTE).await;

    assert_eq!(
        texto(&mut agente).await,
        json!({"tipo": "chamada", "id": "C1", "com": DONO_AGENTE, "direcao": "entrada", "motivo": null})
    );
    let falsa = p.a.base.motor.chamada("C1").expect("atendida no motor");
    falsa.conectar();

    // Do motor ao agente: três pedaços de 320 viram um quadro de 1920 bytes.
    for pedaco in 1..=3 {
        falsa
            .alto_falante()
            .send(vec![pedaco; 320])
            .await
            .expect("alto-falante");
    }
    let recebido = quadro(&mut agente).await;
    assert_eq!(recebido.len(), 1920);
    assert_eq!(
        (&recebido[..2], &recebido[1918..]),
        (&1_i16.to_le_bytes()[..], &3_i16.to_le_bytes()[..])
    );

    // Do agente ao motor: 1000 bytes e 920 bytes viram um quadro de 960 amostras.
    agente
        .send(Message::Binary(pcm(&[7; 500]).into()))
        .await
        .expect("envio");
    agente
        .send(Message::Binary(pcm(&[7; 460]).into()))
        .await
        .expect("envio");
    let microfone = falsa.microfone();
    tokio::time::timeout(TETO, async {
        loop {
            let quadro = microfone.recv().await.expect("microfone");
            assert_eq!(quadro.len(), 960);
            if quadro.iter().all(|&a| a == 7) {
                break;
            }
            assert!(
                quadro.iter().all(|&a| a == 0),
                "silêncio sem quadro do agente"
            );
        }
    })
    .await
    .expect("o quadro do agente chega ao motor");

    agente
        .send(Message::Text(r#"{"tipo":"desligar","id":"C1"}"#.into()))
        .await
        .expect("desligar");

    assert_eq!(
        texto(&mut agente).await,
        json!({"tipo": "fim", "id": "C1", "motivo": "agente"})
    );
    assert!(falsa.desligada());
    assert_eq!(p.registro(DONO_AGENTE, "C1").0, "atendida");
    drop(agente);
    p.encerrar().await;
}

#[tokio::test(start_paused = true)]
async fn ponte_chamada_fim_do_servico_desliga_avisa_o_agente_e_fecha() {
    let p = Ponte::nova().await;
    let mut agente = p.agente().await;
    p.chegar("C1", DONO_AGENTE).await;
    texto(&mut agente).await;
    let falsa = p.a.base.motor.chamada("C1").expect("atendida no motor");
    falsa.conectar();

    tokio::time::timeout(TETO, p.chamadas.encerrar())
        .await
        .expect("a chamada acaba registrada");
    p.ponte.fechar();

    assert!(falsa.desligada(), "a conta desligou a chamada");
    assert_eq!(p.registro(DONO_AGENTE, "C1").0, "atendida");
    assert_eq!(
        texto_ou_fim(&mut agente).await,
        Some(json!({"tipo": "fim", "id": "C1", "motivo": "desligou"}))
    );
    assert_eq!(
        texto_ou_fim(&mut agente).await,
        None,
        "o zap fechou o WebSocket"
    );
    p.encerrar().await;
}

#[tokio::test(start_paused = true)]
async fn ponte_chamada_agente_que_cai_antes_do_inicio_nao_fica_com_a_chamada() {
    use zap_servico::PontaAudio as _;

    let p = Ponte::nova().await;
    let agente = p.agente().await;
    // O áudio abriu para a chamada, mas o agente caiu antes de ela começar.
    let _canais = p.ponte.abrir(DONO_AGENTE, true).await.expect("áudio");
    drop(agente);
    tokio::time::timeout(TETO, async {
        while p.ponte.conectado() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("a vaga fica livre");

    let estado = EstadoChamada {
        estado: "chamando".to_owned(),
        id: "C1".to_owned(),
        com: DONO_AGENTE.to_owned(),
        de_mim: true,
        ..EstadoChamada::default()
    };
    assert!(
        !p.ponte.iniciada(&estado),
        "sem o agente, a ponte não leva a chamada"
    );
    p.encerrar().await;
}

#[tokio::test(start_paused = true)]
async fn ponte_chamada_recusa_sem_agente_sem_autorizacao_e_lid_sem_numero() {
    let p = Ponte::nova().await;

    p.chegar("C1", DONO_AGENTE).await;
    let agente = p.agente().await;
    p.chegar("C2", MARCOS).await;
    p.chegar("C3", LIA_LID).await;

    assert_eq!(
        p.a.base.chamadas("recusar"),
        [r#""C1""#, r#""C2""#, r#""C3""#]
    );
    assert_eq!(p.registro(DONO_AGENTE, "C1").0, "perdida", "sem agente");
    assert_eq!(p.registro(MARCOS, "C2").0, "perdida", "não autorizado");
    assert_eq!(p.registro(LIA_LID, "C3").0, "perdida", "@lid sem número");
    drop(agente);
    p.encerrar().await;
}

#[tokio::test(start_paused = true)]
async fn ponte_chamada_segundo_agente_recebe_409() {
    let p = Ponte::nova().await;
    let agente = p.agente().await;

    let segundo = p.conectar().await;

    match segundo {
        Err(tungstenite::Error::Http(resposta)) => assert_eq!(resposta.status(), 409),
        outro => panic!("esperava 409: {:?}", outro.map(|_| ())),
    }
    drop(agente);
    p.encerrar().await;
}

#[tokio::test(start_paused = true)]
async fn ponte_chamada_websocket_fechado_encerra_a_chamada_com_a_duracao() {
    let mut p = Ponte::nova().await;
    let mut agente = p.agente().await;
    p.chegar("C1", DONO_AGENTE).await;
    texto(&mut agente).await;
    let falsa = p.a.base.motor.chamada("C1").expect("atendida no motor");
    falsa.conectar();
    loop {
        if p.estado().await.conectada_em != 0 {
            break;
        }
    }

    tokio::time::advance(Duration::from_secs(10)).await;
    agente.close(None).await.expect("fechar");
    drop(agente);

    p.ate("encerrada").await;
    assert!(falsa.desligada(), "a conta desligou a chamada");
    assert_eq!(p.registro(DONO_AGENTE, "C1"), ("atendida".to_owned(), 10));
    assert!(!p.chamadas.estado().is_some(), "a conta ficou livre");
    p.encerrar().await;
}

#[tokio::test(start_paused = true)]
async fn ponte_chamada_ligar_para_o_dono_atendida_e_recusada() {
    let mut p = Ponte::nova().await;
    let mut agente = p.agente().await;

    let pedido =
        p.a.post_solto("/agente/ligar", r#"{"motivo":"lembrete da consulta"}"#);
    let chamando = p.ate("chamando").await;
    assert_eq!(chamando.com, DONO_AGENTE, "liga só para o dono");
    let falsa = p.a.base.motor.chamada(&chamando.id).expect("chamada feita");
    falsa.conectar();
    assert_eq!(
        texto(&mut agente).await,
        json!({"tipo": "chamada", "id": chamando.id, "com": DONO_AGENTE, "direcao": "saida", "motivo": "lembrete da consulta"})
    );
    // O resultado sai no atendimento, com a chamada ainda em andamento.
    let resposta = tokio::time::timeout(Duration::from_secs(60), pedido)
        .await
        .expect("o resultado sai no atendimento")
        .expect("tarefa do pedido");
    assert_eq!(resposta.status, 200, "{resposta:?}");
    assert_eq!(
        corpo(&resposta),
        json!({"resultado": "atendida", "id": chamando.id})
    );
    assert_eq!(
        p.chamadas.estado().map(|e| e.estado).as_deref(),
        Some("em_chamada"),
        "a chamada segue depois da resposta"
    );
    falsa.encerrar(MotivoFim::Desligou);
    assert_eq!(
        texto(&mut agente).await,
        json!({"tipo": "fim", "id": chamando.id, "motivo": "desligou"})
    );

    let pedido = p.a.post_solto("/agente/ligar", r#"{"motivo":"de novo"}"#);
    let chamando = p.ate("chamando").await;
    p.a.base
        .motor
        .chamada(&chamando.id)
        .expect("chamada feita")
        .encerrar(MotivoFim::Recusada);
    let resposta = pedido.await.expect("tarefa do pedido");
    assert_eq!(
        corpo(&resposta),
        json!({"resultado": "recusada", "id": chamando.id})
    );
    assert_eq!(
        p.registro(DONO_AGENTE, &chamando.id).0,
        "recusada",
        "a recusada não chega ao agente, mas fica no histórico"
    );
    drop(agente);
    p.encerrar().await;
}

#[tokio::test(start_paused = true)]
async fn ponte_chamada_ligar_sem_agente_ocupado_e_nao_atendida() {
    let mut p = Ponte::nova().await;

    let sem_agente = p.a.post("/agente/ligar", r#"{"motivo":"x"}"#).await;
    assert_eq!(sem_agente.status, 503, "{sem_agente:?}");
    assert_eq!(corpo(&sem_agente), json!({"erro": "agente_desconectado"}));

    let agente = p.agente().await;
    let pedido = p.a.post_solto("/agente/ligar", r#"{"motivo":"x"}"#);
    let chamando = p.ate("chamando").await;
    let ocupado = p.a.post("/agente/ligar", r#"{"motivo":"y"}"#).await;
    assert_eq!(ocupado.status, 409, "{ocupado:?}");
    assert_eq!(corpo(&ocupado), json!({"erro": "ocupado"}));

    tokio::time::advance(PRAZO_ATENDER).await;

    let resposta = pedido.await.expect("tarefa do pedido");
    assert_eq!(
        corpo(&resposta),
        json!({"resultado": "nao_atendida", "id": chamando.id})
    );
    assert!(
        p.a.base
            .motor
            .chamada(&chamando.id)
            .expect("chamada feita")
            .desligada(),
        "desligada no prazo"
    );
    drop(agente);
    p.encerrar().await;
}

#[tokio::test]
async fn ponte_chamada_transcricao_substitui_e_recusa_id_desconhecido() {
    let mut a = AmbienteAgente::novo();
    a.base
        .historico
        .gravar_chamada(&RegistroChamada {
            conversa: DONO_AGENTE.to_owned(),
            id: "C1".to_owned(),
            de_mim: false,
            em: 900,
            situacao: SituacaoChamada::Atendida,
            duracao: 40,
            video: false,
        })
        .expect("registro");
    let item = |quem: &str, texto: &str, em_ms: i64| ItemTranscricao {
        quem: quem.to_owned(),
        texto: texto.to_owned(),
        em_ms,
    };

    let primeira = a
        .post(
            "/agente/chamadas/transcricao",
            r#"{"id":"C1","itens":[{"quem":"pessoa","texto":"oi","em_ms":0}]}"#,
        )
        .await;
    let segunda = a
        .post(
            "/agente/chamadas/transcricao",
            r#"{"id":"C1","itens":[{"quem":"pessoa","texto":"oi, tudo bem?","em_ms":0},{"quem":"agente","texto":"tudo","em_ms":1500}]}"#,
        )
        .await;
    let desconhecida = a
        .post("/agente/chamadas/transcricao", r#"{"id":"C9","itens":[]}"#)
        .await;

    assert_eq!((primeira.status, segunda.status), (200, 200));
    assert_eq!(
        a.base.historico.transcricao("C1").expect("transcrição"),
        [
            item("pessoa", "oi, tudo bem?", 0),
            item("agente", "tudo", 1500)
        ]
    );
    assert_eq!(desconhecida.status, 404, "{desconhecida:?}");
    // A janela aberta na conversa recebe a linha com a transcrição.
    match a.base.proximo("mensagem").await.as_ref() {
        Evento::Mensagem(m) => assert_eq!(
            (m.id.as_str(), m.chamada.as_ref().map(|c| c.transcricao)),
            ("C1", Some(true))
        ),
        outro => panic!("evento inesperado: {outro:?}"),
    }
}

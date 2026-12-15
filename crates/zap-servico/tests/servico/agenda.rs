//! A agenda de mensagens. Os testes do cálculo do próximo envio e da validação do agendamento
//! (conta desconhecida inclusive) ficam no `zap-regras`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::civil::DateTime;
use jiff::tz::{Offset, TimeZone};
use tokio::sync::mpsc;

use zap_api::Agendamento;
use zap_historico::Historico;
use zap_motor_contrato::{ErroMotor, async_trait};
use zap_servico::{Agendador, ContasDeAgente, EnvioAgendado, ErroAcao};

use crate::acoes::AmbienteAcoes;

/// Fuso fixo em UTC-3.
fn fuso() -> TimeZone {
    TimeZone::fixed(Offset::constant(-3))
}

fn quando(texto: &str) -> i64 {
    let civil: DateTime = format!("{texto}:00").parse().expect("data do teste");
    civil
        .to_zoned_datetime(fuso())
        .expect("no fuso")
        .timestamp()
        .as_second()
}

type Gancho = Box<dyn Fn(&Agendamento) + Send + Sync>;

/// O envio falso de uma conta: anota os textos, falha com `falha` (recusa certa), com o erro de
/// `erro` ou sempre que pedido, e avisa cada envio pelo canal.
struct EnvioFalso {
    enviados: Mutex<Vec<Agendamento>>,
    falha: Option<&'static str>,
    erro: Option<fn() -> ErroAcao>,
    gancho: Mutex<Option<Gancho>>,
    aviso: Mutex<Option<mpsc::UnboundedSender<String>>>,
}

impl EnvioFalso {
    fn novo() -> Arc<Self> {
        Arc::new(Self::com_falha(None))
    }

    fn com_falha(falha: Option<&'static str>) -> Self {
        Self {
            enviados: Mutex::new(Vec::new()),
            falha,
            erro: None,
            gancho: Mutex::new(None),
            aviso: Mutex::new(None),
        }
    }

    fn textos(&self) -> Vec<String> {
        self.enviados
            .lock()
            .expect("trava dos enviados")
            .iter()
            .map(|a| a.texto.clone())
            .collect()
    }
}

#[async_trait]
impl EnvioAgendado for EnvioFalso {
    async fn conectada(&self) -> bool {
        true
    }

    async fn enviar_agendado(&self, agendamento: &Agendamento) -> Result<String, ErroAcao> {
        if let Some(gancho) = self.gancho.lock().expect("trava do gancho").as_ref() {
            gancho(agendamento);
        }
        if let Some(aviso) = self.aviso.lock().expect("trava do aviso").as_ref() {
            aviso
                .send(agendamento.texto.clone())
                .expect("o teste espera os avisos");
        }
        if let Some(erro) = self.erro {
            self.enviados
                .lock()
                .expect("trava dos enviados")
                .push(agendamento.clone());
            return Err(erro());
        }
        if let Some(falha) = self.falha {
            self.enviados
                .lock()
                .expect("trava dos enviados")
                .push(agendamento.clone());
            return Err(ErroAcao::Invalido(falha.to_owned()));
        }
        if agendamento.texto == "falha" {
            return Err(ErroAcao::Invalido("sem conexão".to_owned()));
        }
        self.enviados
            .lock()
            .expect("trava dos enviados")
            .push(agendamento.clone());
        Ok(format!("ID-{}", agendamento.texto))
    }
}

/// Agenda no fuso fixo, relógio em 28/09/2026 09:00 (uma segunda-feira).
struct AmbienteAgenda {
    acoes: AmbienteAcoes,
    agenda: Agendador,
    pessoal: Arc<EnvioFalso>,
}

impl AmbienteAgenda {
    fn novo() -> Self {
        Self::com_pessoal(EnvioFalso::novo())
    }

    fn com_pessoal(pessoal: Arc<EnvioFalso>) -> Self {
        let acoes = AmbienteAcoes::novo();
        acoes.relogio.definir(quando("2026-09-28 09:00"));
        let agenda = Agendador::novo(acoes.servico.clone(), pessoal.clone()).com_fuso(fuso());
        Self {
            acoes,
            agenda,
            pessoal,
        }
    }

    fn historico(&self) -> &Historico {
        &self.acoes.historico
    }

    fn salvar(&self, agendamento: Agendamento) -> i64 {
        self.historico()
            .salvar_agendamento(&agendamento)
            .expect("salvar agendamento")
    }

    fn ler(&self, id: i64) -> zap_historico::AgendamentoGravado {
        self.historico()
            .agendamento_por_id(id)
            .expect("ler agendamento")
    }

    fn agora(&self, texto: &str) {
        self.acoes.relogio.definir(quando(texto));
    }
}

fn semanal(texto: &str, proxima: &str) -> Agendamento {
    Agendamento {
        conversa: "g@g.us".to_owned(),
        tipo: "texto".to_owned(),
        texto: texto.to_owned(),
        repeticao: "semanal".to_owned(),
        dias: vec![1],
        hora: "09:00".to_owned(),
        ativo: true,
        proxima: quando(proxima),
        ..Agendamento::default()
    }
}

fn unico(texto: &str, data: &str) -> Agendamento {
    Agendamento {
        conversa: "g@g.us".to_owned(),
        tipo: "texto".to_owned(),
        texto: texto.to_owned(),
        repeticao: "unico".to_owned(),
        data: quando(data),
        ativo: true,
        proxima: quando(data),
        ..Agendamento::default()
    }
}

#[tokio::test]
async fn agendador_envia_e_reagenda() {
    let ambiente = AmbienteAgenda::novo();
    let id = ambiente.salvar(semanal("bom dia", "2026-09-28 09:00"));
    let id_unico = ambiente.salvar(unico("lembrete", "2026-09-28 08:59"));

    ambiente.agenda.rodar().await;

    assert_eq!(ambiente.pessoal.textos().len(), 2);
    let g = ambiente.ler(id).agendamento;
    assert_eq!(g.proxima, quando("2026-10-05 09:00"), "{g:?}");
    assert!(
        g.ativo && g.ultima != 0 && g.ultimo_erro.is_empty(),
        "{g:?}"
    );
    assert_eq!(g.ultima_mensagem, "ID-bom dia", "{g:?}");
    let u = ambiente.ler(id_unico).agendamento;
    assert!(
        !u.ativo && u.proxima == 0,
        "único desativado depois de enviar: {u:?}"
    );

    ambiente.agora("2026-09-28 09:01");
    ambiente.agenda.rodar().await;
    assert_eq!(ambiente.pessoal.textos().len(), 2, "não repete");
}

#[tokio::test]
async fn agendador_atraso_e_falha() {
    let ambiente = AmbienteAgenda::novo();
    let perdido = ambiente.salvar(semanal("velho", "2026-09-28 01:00"));
    let falha = ambiente.salvar(semanal("falha", "2026-09-28 09:00"));

    ambiente.agenda.rodar().await;

    assert!(
        ambiente.pessoal.textos().is_empty(),
        "atrasado demais não sai"
    );
    let p = ambiente.ler(perdido).agendamento;
    assert!(
        !p.ultimo_erro.is_empty() && p.proxima > quando("2026-09-28 09:00"),
        "perdido registrado e reagendado: {p:?}"
    );
    let f = ambiente.ler(falha).agendamento;
    assert_eq!(f.ultimo_erro, "sem conexão");
    assert_eq!(
        f.proxima,
        quando("2026-09-28 09:05"),
        "falha tenta de novo em 5 minutos"
    );
}

#[tokio::test]
async fn falha_respeita_o_horario_original() {
    let ambiente = AmbienteAgenda::novo();
    let id = ambiente.salvar(semanal("falha", "2026-09-28 09:00"));

    ambiente.agenda.rodar().await; // 09:00 falha
    ambiente.agora("2026-09-28 09:05");
    ambiente.agenda.rodar().await; // 09:05 falha de novo

    let g = ambiente.ler(id);
    assert_eq!(g.previsto, quando("2026-09-28 09:00"), "{g:?}");
    assert_eq!(g.agendamento.proxima, quando("2026-09-28 09:10"), "{g:?}");

    ambiente.agora("2026-09-28 15:01");
    ambiente.agenda.rodar().await; // mais de 6 h depois do original: desiste e volta ao ciclo
    let g = ambiente.ler(id);
    assert_eq!(g.agendamento.proxima, quando("2026-10-05 09:00"), "{g:?}");
    assert_eq!(g.previsto, 0, "{g:?}");
    assert!(g.agendamento.ultimo_erro.contains("perdido"), "{g:?}");
    assert!(ambiente.pessoal.textos().is_empty(), "nada enviado");
}

#[tokio::test]
async fn reserva_antes_de_enviar() {
    let ambiente = AmbienteAgenda::novo();
    ambiente.salvar(semanal("bom dia", "2026-09-28 09:00"));
    let durante = Arc::new(Mutex::new(0));
    let (historico, anotado) = (ambiente.acoes.historico.clone(), Arc::clone(&durante));
    *ambiente.pessoal.gancho.lock().expect("trava do gancho") = Some(Box::new(move |a| {
        let g = historico
            .agendamento_por_id(a.id)
            .expect("ler durante o envio");
        *anotado.lock().expect("trava") = g.agendamento.proxima;
    }));

    ambiente.agenda.rodar().await;

    assert_eq!(
        *durante.lock().expect("trava"),
        quando("2026-10-05 09:00"),
        "o próximo horário deve estar reservado antes do envio (reinício no meio não duplica)"
    );
}

#[tokio::test]
async fn enviar_agora() {
    let ambiente = AmbienteAgenda::novo();
    let id_unico = ambiente.salvar(unico("lembrete", "2026-09-28 10:00"));

    ambiente
        .agenda
        .enviar_agora(id_unico)
        .await
        .expect("enviar agora");
    ambiente.agora("2026-09-28 10:00");
    ambiente.agenda.rodar().await;
    assert_eq!(
        ambiente.pessoal.textos().len(),
        1,
        "envio único antecipado não sai de novo no horário"
    );

    let id_semanal = ambiente.salvar(semanal("semanal", "2026-09-28 10:05"));
    ambiente
        .historico()
        .registrar_falha(
            id_semanal,
            "sem conexão",
            quando("2026-09-28 10:05"),
            quando("2026-09-28 09:00"),
        )
        .expect("registrar falha");
    ambiente
        .agenda
        .enviar_agora(id_semanal)
        .await
        .expect("enviar agora");
    let g = ambiente.ler(id_semanal);
    assert_eq!(g.agendamento.proxima, quando("2026-10-05 09:00"), "{g:?}");
    assert_eq!(g.previsto, 0, "{g:?}");
    assert!(g.agendamento.ultimo_erro.is_empty(), "{g:?}");
}

#[tokio::test]
async fn enviar_agora_sem_o_agendamento() {
    let ambiente = AmbienteAgenda::novo();

    let r = ambiente.agenda.enviar_agora(42).await;

    assert!(
        matches!(&r, Err(ErroAcao::NaoEncontrado(m)) if m == "agendamento não encontrado"),
        "{r:?}"
    );
}

#[tokio::test]
async fn salvar_limpa_erro_e_valida_opcoes() {
    let ambiente = AmbienteAgenda::novo();
    let ag = ambiente
        .agenda
        .salvar(Agendamento {
            conversa: "g@g.us".to_owned(),
            tipo: "texto".to_owned(),
            texto: "x".to_owned(),
            repeticao: "semanal".to_owned(),
            dias: vec![1],
            hora: "09:00".to_owned(),
            ativo: true,
            ..Agendamento::default()
        })
        .await
        .expect("salvar");
    ambiente
        .historico()
        .registrar_falha(ag.id, "erro velho", ag.proxima, ag.proxima)
        .expect("registrar falha");

    let ag = ambiente.agenda.salvar(ag).await.expect("salvar de novo");

    assert!(
        ag.ultimo_erro.is_empty(),
        "editar limpa o erro antigo: {ag:?}"
    );
    assert_eq!(ambiente.ler(ag.id).previsto, 0);
    for ruins in [["a", "a"], ["a", " "]] {
        let r = ambiente
            .agenda
            .salvar(Agendamento {
                conversa: "g@g.us".to_owned(),
                tipo: "enquete".to_owned(),
                texto: "x".to_owned(),
                opcoes: ruins.iter().map(|o| (*o).to_owned()).collect(),
                repeticao: "semanal".to_owned(),
                dias: vec![1],
                hora: "09:00".to_owned(),
                ativo: true,
                ..Agendamento::default()
            })
            .await;
        assert!(
            matches!(r, Err(ErroAcao::Invalido(_))),
            "opções inválidas deveriam falhar: {ruins:?}"
        );
    }
}

#[tokio::test]
async fn agendamento_conta_agentes_sem_fallback() {
    let ambiente = AmbienteAgenda::novo();
    let agentes = Arc::new(EnvioFalso::com_falha(Some("agentes desconectados")));
    let agenda = ambiente
        .agenda
        .clone()
        .com_agentes(Arc::new(BTreeMap::from([(
            "agentes".to_owned(),
            agentes.clone() as Arc<dyn EnvioAgendado>,
        )])));
    let id = ambiente.salvar(Agendamento {
        conta: "agentes".to_owned(),
        tipo: "enquete".to_owned(),
        texto: "Vai?".to_owned(),
        opcoes: vec!["Sim".to_owned(), "Não".to_owned()],
        ..unico("Vai?", "2026-09-28 09:00")
    });

    agenda.rodar().await;

    let recebidos = agentes.enviados.lock().expect("trava").clone();
    assert!(
        ambiente.pessoal.textos().is_empty(),
        "foi pela conta pessoal"
    );
    assert_eq!(recebidos.len(), 1);
    assert_eq!(recebidos[0].tipo, "enquete");
    assert!(
        agenda.enviar_agora(id).await.is_err(),
        "envio imediato não propagou a falha dos agentes"
    );
    assert!(ambiente.pessoal.textos().is_empty());
    assert_eq!(agentes.enviados.lock().expect("trava").len(), 2);
    let ag = ambiente.ler(id).agendamento;
    assert_eq!(ag.ultimo_erro, "agentes desconectados", "{ag:?}");
    assert_eq!(ag.ultima, 0, "{ag:?}");
}

#[tokio::test]
async fn agendamento_dos_agentes_sem_o_servico_deles_falha() {
    let ambiente = AmbienteAgenda::novo();
    let id = ambiente.salvar(Agendamento {
        conta: "agentes".to_owned(),
        ..unico("aviso", "2026-09-28 09:00")
    });

    ambiente.agenda.rodar().await;

    assert!(
        ambiente.pessoal.textos().is_empty(),
        "sem recurso pela pessoal"
    );
    let ag = ambiente.ler(id).agendamento;
    // Sem a conta de agente ligada à agenda, a conta do agendamento é desconhecida.
    assert_eq!(ag.ultimo_erro, "conta remetente desconhecida");
}

#[tokio::test(start_paused = true)]
async fn executar_olha_a_agenda_a_cada_20_segundos() {
    let ambiente = AmbienteAgenda::novo();
    let (aviso, mut avisos) = mpsc::unbounded_channel();
    *ambiente.pessoal.aviso.lock().expect("trava do aviso") = Some(aviso);
    ambiente.salvar(unico("primeiro", "2026-09-28 08:59"));
    let agenda = ambiente.agenda.clone();
    let execucao = tokio::spawn(async move { agenda.executar().await });

    let primeiro = tokio::time::timeout(Duration::from_secs(5), avisos.recv()).await;
    assert_eq!(
        primeiro.ok().flatten().as_deref(),
        Some("primeiro"),
        "roda ao começar"
    );
    ambiente.salvar(unico("segundo", "2026-09-28 08:59"));
    let cedo = tokio::time::timeout(Duration::from_secs(19), avisos.recv()).await;
    assert!(cedo.is_err(), "rodou antes dos 20 s: {cedo:?}");
    let segundo = tokio::time::timeout(Duration::from_secs(5), avisos.recv()).await;
    assert_eq!(segundo.ok().flatten().as_deref(), Some("segundo"));

    execucao.abort();
    assert!(execucao.await.expect_err("encerrada").is_cancelled());
}

#[tokio::test]
async fn conta_pessoal_envia_texto_ou_enquete_pelas_acoes() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.motor.programar(
        "montar_enquete",
        Ok::<_, zap_motor_contrato::ErroMotor>(waproto::whatsapp::Message::default()),
    );
    let envio: Arc<dyn EnvioAgendado> = Arc::new(ambiente.acoes.clone());

    envio
        .enviar_agendado(&Agendamento {
            conversa: crate::apoio::MARCOS.to_owned(),
            tipo: "texto".to_owned(),
            texto: "bom dia".to_owned(),
            ..Agendamento::default()
        })
        .await
        .expect("texto");
    envio
        .enviar_agendado(&Agendamento {
            conversa: crate::apoio::MARCOS.to_owned(),
            tipo: "enquete".to_owned(),
            texto: "Vai?".to_owned(),
            opcoes: vec!["Sim".to_owned(), "Não".to_owned()],
            multipla: true,
            ..Agendamento::default()
        })
        .await
        .expect("enquete");

    let enviadas = ambiente.enviadas();
    assert_eq!(enviadas.len(), 2);
    assert!(enviadas[0].conversation.is_some() || enviadas[0].extended_text_message.is_set());
    assert_eq!(
        ambiente.chamadas("montar_enquete"),
        vec![format!("{:?}", ("Vai?", ["Sim", "Não"], 0_u32))],
        "enquete de múltipla escolha"
    );
}

#[tokio::test]
async fn envio_que_pode_ter_saido_nao_tenta_de_novo() {
    let erros: [fn() -> ErroAcao; 2] = [
        || ErroAcao::Prazo(Duration::from_secs(50)),
        || ErroAcao::Motor(ErroMotor::Motor("conexão caiu depois do envio".to_owned())),
    ];
    for erro in erros {
        let pessoal = Arc::new(EnvioFalso {
            erro: Some(erro),
            ..EnvioFalso::com_falha(None)
        });
        let ambiente = AmbienteAgenda::com_pessoal(Arc::clone(&pessoal));
        let id = ambiente.salvar(semanal("bom dia", "2026-09-28 09:00"));

        ambiente.agenda.rodar().await;
        ambiente.agora("2026-09-28 09:05");
        ambiente.agenda.rodar().await;

        let g = ambiente.ler(id);
        assert_eq!(
            pessoal.enviados.lock().expect("trava").len(),
            1,
            "repetiu um envio que pode ter saído ({:?})",
            erro()
        );
        assert_eq!(g.agendamento.proxima, quando("2026-10-05 09:00"), "{g:?}");
        assert_eq!(g.previsto, 0, "{g:?}");
        assert!(
            g.agendamento
                .ultimo_erro
                .contains("confira a conversa antes de repetir"),
            "{g:?}"
        );
    }
}

#[tokio::test]
async fn agendamento_apagado_durante_a_rodada_nao_sai() {
    let ambiente = AmbienteAgenda::novo();
    let primeiro = ambiente.salvar(semanal("primeiro", "2026-09-28 09:00"));
    let segundo = ambiente.salvar(semanal("segundo", "2026-09-28 09:00"));
    let historico = ambiente.acoes.historico.clone();
    *ambiente.pessoal.gancho.lock().expect("trava do gancho") = Some(Box::new(move |a| {
        let outro = if a.id == primeiro { segundo } else { primeiro };
        // O "Apagar" da página chega enquanto a rodada envia o primeiro.
        historico
            .apagar_agendamento(outro)
            .expect("apagar durante a rodada");
    }));

    ambiente.agenda.rodar().await;

    assert_eq!(
        ambiente.pessoal.textos().len(),
        1,
        "o agendamento apagado no meio da rodada saiu"
    );
}

/// A conta sem conexão quando o agendamento vence (o PC voltando da suspensão): a espera pela
/// reconexão não pode consumir o prazo do envio, senão o agendamento vira "pode ter saído" e não
/// tenta de novo. Nada saiu, então fica registrado como falha e tenta de novo em 5 minutos.
#[tokio::test(start_paused = true)]
async fn conta_sem_conexao_tenta_de_novo_em_5_minutos() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.relogio.definir(quando("2026-09-28 09:00"));
    ambiente.motor.programar::<bool>("conectado", false);
    ambiente.motor.programar::<bool>("conectado", false);
    ambiente.motor.travar("esperar_conexao");
    let pessoal: Arc<dyn EnvioAgendado> = Arc::new(ambiente.acoes.clone());
    let agenda = Agendador::novo(ambiente.servico.clone(), pessoal).com_fuso(fuso());
    let id = ambiente
        .historico
        .salvar_agendamento(&semanal("bom dia", "2026-09-28 09:00"))
        .expect("salvar agendamento");

    agenda.rodar().await;

    let g = ambiente
        .historico
        .agendamento_por_id(id)
        .expect("ler agendamento");
    assert!(ambiente.enviadas().is_empty(), "nada saiu");
    assert_eq!(g.agendamento.proxima, quando("2026-09-28 09:05"), "{g:?}");
    assert_eq!(g.previsto, quando("2026-09-28 09:00"), "{g:?}");
    assert!(
        !g.agendamento.ultimo_erro.contains("confira a conversa"),
        "{g:?}"
    );
}

/// Contas de agente que mudam durante o teste, como a marca no `conta.toml` de uma conta.
#[derive(Default)]
struct ContasMutaveis(Mutex<BTreeMap<String, Arc<dyn EnvioAgendado>>>);

#[async_trait]
impl ContasDeAgente for ContasMutaveis {
    async fn nomes(&self) -> Vec<String> {
        self.0.lock().expect("trava").keys().cloned().collect()
    }

    async fn envio(&self, nome: &str) -> Option<Arc<dyn EnvioAgendado>> {
        self.0.lock().expect("trava").get(nome).cloned()
    }
}

#[tokio::test]
async fn conta_marcada_como_agente_depois_vale_sem_remontar_a_agenda() {
    let ambiente = AmbienteAgenda::novo();
    let contas = Arc::new(ContasMutaveis::default());
    let agenda = ambiente.agenda.clone().com_agentes(contas.clone());
    let pedido = Agendamento {
        conta: "bot".to_owned(),
        ..unico("Oi", "2026-09-29 09:00")
    };
    assert!(
        matches!(
            agenda.salvar(pedido.clone()).await,
            Err(ErroAcao::Invalido(_))
        ),
        "conta ainda sem a marca de agente foi aceita"
    );

    let bot = Arc::new(EnvioFalso::com_falha(None));
    contas
        .0
        .lock()
        .expect("trava")
        .insert("bot".to_owned(), bot.clone());
    let salvo = agenda.salvar(pedido).await.expect("conta marcada depois");
    agenda
        .enviar_agora(salvo.id)
        .await
        .expect("envio pela conta marcada");

    assert_eq!(bot.enviados.lock().expect("trava").len(), 1);
    assert!(ambiente.pessoal.textos().is_empty(), "foi pela principal");
}

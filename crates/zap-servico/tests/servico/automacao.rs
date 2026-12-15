//! Silenciar e arquivar as conversas fora das exceções.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;

use zap_api::{Automacao, Evento};
use zap_historico::Mensagem;
use zap_motor_contrato::{InfoMensagem, MensagemRecebida, OrigemMensagem, Silencio};
use zap_servico::{AutomacaoConversas, ErroAcao};

use crate::acoes::AmbienteAcoes;
use crate::apoio::{GRUPO, MARCOS, jid};

fn so_marcos() -> Automacao {
    Automacao {
        silenciar_arquivar: true,
        permitidas: vec![MARCOS.to_owned()],
    }
}

fn mensagem(conversa: &str, id: &str) -> Mensagem {
    Mensagem {
        conversa: conversa.to_owned(),
        id: id.to_owned(),
        em: 100,
        tipo: "texto".to_owned(),
        texto: "oi".to_owned(),
        ..Mensagem::default()
    }
}

fn automacao(ambiente: &AmbienteAcoes) -> AutomacaoConversas {
    AutomacaoConversas::nova(ambiente.servico.clone(), ambiente.acoes.clone())
}

#[tokio::test]
async fn conciliacao_silencia_arquiva_e_sincroniza_manter_arquivadas() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .historico
        .salvar_automacao(&so_marcos())
        .expect("salvar automação");
    ambiente.salvar(mensagem(GRUPO, "grupo"));
    ambiente.salvar(mensagem(MARCOS, "pessoal"));

    automacao(&ambiente).conciliar().await.expect("conciliar");

    assert_eq!(
        ambiente.chamadas("silenciar_conversa"),
        vec![format!("{:?}", (jid(GRUPO), Silencio::Sempre))],
        "silencia só o grupo, para sempre"
    );
    let arquivadas = ambiente.chamadas("arquivar_conversa");
    assert_eq!(arquivadas.len(), 1, "{arquivadas:?}");
    assert!(
        arquivadas[0].starts_with(&format!("({:?}, true, Some(", jid(GRUPO))),
        "arquiva o grupo com o intervalo da última: {arquivadas:?}"
    );
    assert_eq!(
        ambiente.chamadas("manter_arquivadas"),
        vec!["true".to_owned()],
        "mantém as arquivadas ao receber"
    );
    let resumo = ambiente
        .historico
        .resumo_de(GRUPO)
        .expect("resumo do grupo");
    assert!(
        resumo.arquivada && resumo.silenciada_ate == -1,
        "{resumo:?}"
    );
    assert_eq!(
        ambiente.linha("SELECT valor FROM meta WHERE chave='desarquivar_ao_receber'"),
        vec!["0".to_owned()]
    );
}

#[tokio::test]
async fn conciliacao_aplica_uma_vez_por_versao_da_configuracao() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .historico
        .salvar_automacao(&so_marcos())
        .expect("salvar automação");
    ambiente.salvar(mensagem(GRUPO, "grupo"));
    let automacao = automacao(&ambiente);

    automacao.conciliar().await.expect("conciliar");
    automacao.conciliar().await.expect("conciliar de novo");
    assert_eq!(ambiente.chamadas("silenciar_conversa").len(), 1, "repetiu");
    assert_eq!(ambiente.chamadas("manter_arquivadas").len(), 1, "repetiu");

    automacao
        .salvar_automacao(&Automacao {
            permitidas: vec![MARCOS.to_owned(), "5562988887777@s.whatsapp.net".to_owned()],
            ..so_marcos()
        })
        .await
        .expect("salvar pela automação");
    automacao
        .conciliar()
        .await
        .expect("conciliar com a versão nova");
    assert_eq!(
        ambiente.chamadas("silenciar_conversa").len(),
        2,
        "a configuração nova aplica de novo"
    );
}

/// Reiniciar o serviço não manda de novo ao celular o que já foi aceito: cada conversa custa duas
/// alterações, e reinícios seguidos faziam o WhatsApp limitar a conta.
#[tokio::test]
async fn reinicio_nao_aplica_de_novo_o_que_ja_foi_aceito() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .historico
        .salvar_automacao(&so_marcos())
        .expect("salvar automação");
    ambiente.salvar(mensagem(GRUPO, "grupo"));

    automacao(&ambiente).conciliar().await.expect("conciliar");
    automacao(&ambiente)
        .conciliar()
        .await
        .expect("conciliar depois do reinício");

    assert_eq!(ambiente.chamadas("silenciar_conversa").len(), 1, "repetiu");
    assert_eq!(ambiente.chamadas("arquivar_conversa").len(), 1, "repetiu");
    assert_eq!(ambiente.chamadas("manter_arquivadas").len(), 1, "repetiu");
}

#[tokio::test(start_paused = true)]
async fn conciliacao_aplica_cinco_conversas_por_leva() {
    let ambiente = AmbienteAcoes::novo();
    ambiente
        .historico
        .salvar_automacao(&so_marcos())
        .expect("salvar automação");
    for n in 1..=7 {
        ambiente.salvar(mensagem(&format!("12036300000000010{n}@g.us"), "m"));
    }
    let automacao = automacao(&ambiente);

    automacao.conciliar().await.expect("primeira leva");
    let primeira = ambiente.chamadas("silenciar_conversa").len();
    automacao.conciliar().await.expect("evento logo depois");
    let cedo = ambiente.chamadas("silenciar_conversa").len();
    tokio::time::advance(Duration::from_secs(20)).await;
    automacao.conciliar().await.expect("segunda leva");

    assert_eq!(primeira, 5);
    assert_eq!(cedo, 5, "não emenda outra leva antes do intervalo");
    assert_eq!(ambiente.chamadas("silenciar_conversa").len(), 7);
    assert_eq!(ambiente.chamadas("manter_arquivadas").len(), 1);
}

#[tokio::test]
async fn conciliacao_desligada_nao_mexe_nas_conversas() {
    let ambiente = AmbienteAcoes::novo();
    ambiente.salvar(mensagem(GRUPO, "grupo"));

    automacao(&ambiente).conciliar().await.expect("conciliar");

    assert!(ambiente.chamadas("silenciar_conversa").is_empty());
    assert!(ambiente.chamadas("manter_arquivadas").is_empty());
}

#[tokio::test]
async fn salvar_automacao_publica_e_recusa_lista_invalida() {
    let mut ambiente = AmbienteAcoes::novo();
    let automacao = automacao(&ambiente);

    automacao
        .salvar_automacao(&so_marcos())
        .await
        .expect("salvar");
    ambiente.proximo("automacao").await;
    let r = automacao
        .salvar_automacao(&Automacao {
            permitidas: vec!["grupo@g.us".to_owned()],
            ..Automacao::default()
        })
        .await;

    assert!(matches!(r, Err(ErroAcao::Invalido(_))), "{r:?}");
    assert_eq!(
        automacao.automacao().await.expect("ler").permitidas,
        vec![MARCOS.to_owned()]
    );
}

#[tokio::test]
async fn mensagem_fora_das_excecoes_ja_chega_silenciada_e_arquivada() {
    use zap_motor_contrato::GravadorDuravel as _;

    let ambiente = AmbienteAcoes::novo();
    ambiente
        .historico
        .salvar_automacao(&so_marcos())
        .expect("salvar automação");
    ambiente
        .historico
        .definir_meta("desarquivar_ao_receber", "1")
        .expect("meta");
    let mut conteudo = waproto::whatsapp::Message::default();
    conteudo.conversation = Some("oi".to_owned());
    let recebida = MensagemRecebida {
        mensagem: Arc::new(conteudo),
        info: InfoMensagem {
            origem: OrigemMensagem {
                chat: jid(GRUPO),
                remetente: jid(MARCOS),
                grupo: true,
                ..OrigemMensagem::default()
            },
            id: "nova".to_owned(),
            em: 100,
            push_name: "Marcos".to_owned(),
            ..InfoMensagem::default()
        },
        expiracao_efemera: None,
    };

    ambiente
        .gravador
        .gravar_lote(&[recebida])
        .await
        .expect("gravar");

    let resumo = ambiente
        .historico
        .resumo_de(GRUPO)
        .expect("resumo do grupo");
    assert!(
        resumo.arquivada && resumo.silenciada_ate == -1,
        "conversa não permitida apareceu sem restrição: {resumo:?}"
    );
    let principal = ambiente
        .historico
        .listar_conversas(false)
        .expect("listar conversas");
    assert!(
        principal.is_empty(),
        "conversa não permitida apareceu na lista principal: {principal:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn executar_concilia_a_cada_30_segundos_e_a_cada_evento() {
    let ambiente = AmbienteAcoes::novo();
    let (aviso, mut rodadas) = mpsc::unbounded_channel();
    for rodada in 1..=3 {
        let aviso = aviso.clone();
        ambiente.motor.ao_chamar("conectado", move || {
            aviso.send(rodada).expect("o teste espera as rodadas");
        });
    }
    let automacao = automacao(&ambiente);
    let execucao = tokio::spawn(async move { automacao.executar().await });

    let primeira = tokio::time::timeout(Duration::from_secs(5), rodadas.recv()).await;
    assert_eq!(primeira.ok().flatten(), Some(1), "roda ao começar");
    let cedo = tokio::time::timeout(Duration::from_secs(29), rodadas.recv()).await;
    assert!(cedo.is_err(), "rodou antes dos 30 s: {cedo:?}");
    let segunda = tokio::time::timeout(Duration::from_secs(5), rodadas.recv()).await;
    assert_eq!(segunda.ok().flatten(), Some(2), "roda aos 30 s");
    ambiente.servico.eventos().publicar(Evento::Politica);
    let terceira = tokio::time::timeout(Duration::from_secs(1), rodadas.recv()).await;
    assert_eq!(terceira.ok().flatten(), Some(3), "roda com o evento");

    execucao.abort();
    assert!(execucao.await.expect_err("encerrada").is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn rajada_de_eventos_vira_uma_conciliacao_so() {
    let ambiente = AmbienteAcoes::novo();
    let (aviso, mut rodadas) = mpsc::unbounded_channel();
    let eventos = ambiente.servico.eventos().clone();
    for rodada in 1..=20 {
        let aviso = aviso.clone();
        let eventos = eventos.clone();
        ambiente.motor.ao_chamar("conectado", move || {
            if rodada == 1 {
                // Dez conversas mudam enquanto a primeira conciliação roda.
                for _ in 0..10 {
                    eventos.publicar(Evento::Conversa(zap_api::SoJid {
                        jid: MARCOS.to_owned(),
                    }));
                }
            }
            aviso.send(rodada).expect("o teste espera as rodadas");
        });
    }
    let automacao = automacao(&ambiente);
    let execucao = tokio::spawn(async move { automacao.executar().await });

    let fim = tokio::time::Instant::now() + Duration::from_secs(25);
    let mut vistas = Vec::new();
    while let Ok(Some(rodada)) = tokio::time::timeout_at(fim, rodadas.recv()).await {
        vistas.push(rodada);
    }

    assert_eq!(vistas, [1, 2], "uma passada ao começar e uma pela rajada");
    execucao.abort();
    assert!(execucao.await.expect_err("encerrada").is_cancelled());
}

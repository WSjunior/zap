//! Estado das conversas vindo do app state, adiados e ressincronização.

use waproto::protobuf::MessageField;
use waproto::whatsapp::sync_action_value as acao;

use zap_api::{Contato, Evento, SoJid};
use zap_historico::Conversa;
use zap_motor_contrato::{
    ColecaoAppState, ConversaLimpa, ErroMotor, EventoMotor, FotoAlterada, ModoRessincronizacao,
    MudancaConversa, MudancaMensagem, RelatorioSincronizacao,
};

use crate::apoio::{Ambiente, GRUPO, MARCOS, jid, msg_grupo, texto};

fn mudanca<A>(jid_conversa: &str, em: Option<i64>, acao: A) -> MudancaConversa<A> {
    MudancaConversa {
        jid: jid(jid_conversa),
        em,
        acao,
        de_sincronizacao_completa: false,
    }
}

fn arquivada(sim: bool) -> EventoMotor {
    let mut a = acao::ArchiveChatAction::default();
    a.archived = Some(sim);
    EventoMotor::Arquivada(mudanca(GRUPO, None, a))
}

fn fixada(sim: bool, em: Option<i64>) -> EventoMotor {
    let mut a = acao::PinAction::default();
    a.pinned = Some(sim);
    EventoMotor::Fixada(mudanca(GRUPO, em, a))
}

fn silenciada(sim: bool, fim_ms: Option<i64>) -> EventoMotor {
    let mut a = acao::MuteAction::default();
    a.muted = Some(sim);
    a.mute_end_timestamp = fim_ms;
    EventoMotor::Silenciada(mudanca(GRUPO, None, a))
}

fn lida(sim: bool, em: Option<i64>, ultima: Option<i64>) -> EventoMotor {
    let mut a = acao::MarkChatAsReadAction::default();
    a.read = Some(sim);
    if let Some(ultima) = ultima {
        a.message_range = MessageField::some(intervalo(ultima));
    }
    EventoMotor::LidaNaConversa(mudanca(GRUPO, em, a))
}

fn intervalo(ultima: i64) -> acao::SyncActionMessageRange {
    let mut i = acao::SyncActionMessageRange::default();
    i.last_message_timestamp = Some(ultima);
    i
}

/// "Limpar conversa" do grupo até 200.
fn limpa(de_sincronizacao_completa: bool) -> EventoMotor {
    let mut a = acao::ClearChatAction::default();
    a.message_range = MessageField::some(intervalo(200));
    EventoMotor::ConversaLimpa(ConversaLimpa {
        jid: jid(GRUPO),
        apagar_estreladas: false,
        apagar_midia: false,
        em: None,
        acao: a,
        de_sincronizacao_completa,
    })
}

fn estrela(id: &str, de_sincronizacao_completa: bool) -> EventoMotor {
    let mut a = acao::StarAction::default();
    a.starred = Some(true);
    EventoMotor::Estrela(MudancaMensagem {
        chat: jid(GRUPO),
        participante: Some(jid(MARCOS)),
        id: id.to_owned(),
        de_mim: false,
        em: None,
        acao: a,
        de_sincronizacao_completa,
    })
}

fn apagada_para_mim(id: &str, de_sincronizacao_completa: bool) -> EventoMotor {
    EventoMotor::ApagadaParaMim(MudancaMensagem {
        chat: jid(GRUPO),
        participante: Some(jid(MARCOS)),
        id: id.to_owned(),
        de_mim: false,
        em: None,
        acao: acao::DeleteMessageForMeAction::default(),
        de_sincronizacao_completa,
    })
}

fn completo() -> RelatorioSincronizacao {
    RelatorioSincronizacao {
        sincronizadas: ColecaoAppState::TODAS.to_vec(),
        ..RelatorioSincronizacao::default()
    }
}

fn incompleto() -> RelatorioSincronizacao {
    RelatorioSincronizacao {
        repetiveis: vec![ColecaoAppState::RegularAlta],
        ..RelatorioSincronizacao::default()
    }
}

fn programar_ressincronizacao(
    ambiente: &Ambiente,
    resposta: Result<RelatorioSincronizacao, ErroMotor>,
) {
    ambiente
        .motor
        .programar::<Result<RelatorioSincronizacao, ErroMotor>>(
            "ressincronizar_app_state",
            resposta,
        );
}

/// Os pedidos de ressincronização feitos ao motor, com os argumentos.
fn ressincronizacoes(ambiente: &Ambiente) -> Vec<String> {
    ambiente
        .chamadas_ao_motor()
        .into_iter()
        .filter(|c| c.metodo == "ressincronizar_app_state")
        .map(|c| c.detalhe)
        .collect()
}

/// Duas mensagens do grupo: A1 em 100 e A2 em 110.
async fn duas_mensagens(ambiente: &Ambiente) {
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("guardada")))
        .await;
    ambiente
        .gravar(msg_grupo("A2", MARCOS, false, 110, texto("sem estrela")))
        .await;
}

#[tokio::test]
async fn arquivar_fixar_silenciar_do_celular() {
    let mut ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("oi")))
        .await;
    ambiente.publicados();

    ambiente.gravador.tratar(arquivada(true)).await;
    ambiente.gravador.tratar(fixada(true, Some(500))).await;
    ambiente
        .gravador
        .tratar(silenciada(true, Some(900_000)))
        .await;

    assert_eq!(
        ambiente.linha("SELECT arquivada, fixada_em, silenciada_ate FROM conversas"),
        ["1", "500", "900"]
    );
    assert_eq!(
        *ambiente.proximo("conversa"),
        Evento::Conversa(SoJid {
            jid: GRUPO.to_owned()
        })
    );
    ambiente.gravador.tratar(silenciada(true, Some(-1))).await;
    assert_eq!(
        ambiente.linha("SELECT silenciada_ate FROM conversas"),
        ["-1"],
        "silenciada para sempre"
    );
    ambiente.gravador.tratar(silenciada(false, None)).await;
    ambiente.gravador.tratar(fixada(false, None)).await;
    ambiente.gravador.tratar(arquivada(false)).await;
    assert_eq!(
        ambiente
            .linha("SELECT arquivada, fixada_em IS NULL, silenciada_ate IS NULL FROM conversas"),
        ["0", "1", "1"],
        "desfeito"
    );
}

#[tokio::test]
async fn fixada_sem_horario_usa_o_relogio() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("oi")))
        .await;

    ambiente.gravador.tratar(fixada(true, None)).await;

    assert_eq!(ambiente.linha("SELECT fixada_em FROM conversas"), ["1000"]);
}

#[tokio::test]
async fn marcar_lida_e_nao_lida_do_celular() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("oi")))
        .await;

    ambiente.gravador.tratar(lida(false, None, None)).await;
    assert_eq!(
        ambiente.linha("SELECT marcada_nao_lida FROM conversas"),
        ["1"],
        "não lida"
    );
    ambiente.gravador.tratar(lida(true, None, None)).await;
    assert_eq!(
        ambiente.linha("SELECT marcada_nao_lida, lida_ate FROM conversas"),
        ["0", "100"],
        "lida"
    );
}

#[tokio::test]
async fn favoritas_e_configuracao_de_arquivadas() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("oi")))
        .await;
    let mut favoritas = acao::FavoritesAction::default();
    for id in [GRUPO, "não é jid"] {
        let mut favorita = acao::favorites_action::Favorite::default();
        favorita.id = Some(id.to_owned());
        favoritas.favorites.push(favorita);
    }

    ambiente
        .gravador
        .tratar(EventoMotor::Favoritas {
            acao: favoritas,
            de_sincronizacao_completa: false,
        })
        .await;
    ambiente
        .gravador
        .tratar(EventoMotor::ConfiguracaoArquivadas {
            desarquivar_ao_receber: true,
            de_sincronizacao_completa: false,
        })
        .await;

    assert_eq!(
        ambiente.linha(&format!(
            "SELECT favorita FROM conversas WHERE jid = '{GRUPO}'"
        )),
        ["1"]
    );
    assert_eq!(
        ambiente
            .historico
            .meta("desarquivar_ao_receber")
            .expect("meta"),
        "1"
    );
}

#[tokio::test]
async fn estado_do_telefone_cai_na_conversa_lid() {
    let ambiente = Ambiente::novo();
    ambiente
        .historico
        .salvar_conversa(&Conversa {
            jid: "123456@lid".to_owned(),
            numero: "556299990000".to_owned(),
            ..Conversa::default()
        })
        .expect("conversa pelo @lid");
    let mut a = acao::ArchiveChatAction::default();
    a.archived = Some(true);

    ambiente
        .gravador
        .tratar(EventoMotor::Arquivada(mudanca(MARCOS, None, a)))
        .await;

    assert_eq!(
        ambiente.linha("SELECT group_concat(jid || ':' || arquivada) FROM conversas"),
        ["123456@lid:1"],
        "o estado deveria ir para a conversa @lid"
    );
}

#[tokio::test]
async fn foto_alterada_invalida_cache() {
    let ambiente = Ambiente::novo();
    ambiente
        .historico
        .definir_foto(GRUPO, "F1", 100)
        .expect("foto");

    ambiente
        .gravador
        .tratar(EventoMotor::FotoAlterada(FotoAlterada {
            jid: jid(GRUPO),
            autor: None,
            removida: false,
            id: Some("F2".to_owned()),
        }))
        .await;

    assert_eq!(
        ambiente.linha("SELECT foto_buscada_em FROM conversas"),
        ["0"]
    );
}

#[tokio::test]
async fn ressincroniza_uma_vez() {
    let ambiente = Ambiente::novo();
    programar_ressincronizacao(&ambiente, Ok(completo()));

    let primeira = ambiente.gravador.ressincronizar().await.expect("primeira");
    ambiente
        .gravador
        .tratar(EventoMotor::FimSincronizacaoAppState(completo()))
        .await;
    let segunda = ambiente.gravador.ressincronizar().await.expect("segunda");

    assert_eq!((primeira, segunda), (true, false));
    assert_eq!(
        ressincronizacoes(&ambiente),
        [format!(
            "{:?}",
            (&ColecaoAppState::TODAS[..], ModoRessincronizacao::Completa)
        )],
        "deveria buscar todas as coleções uma vez só"
    );
    assert_eq!(
        ambiente
            .historico
            .meta("appstate_ressincronizado")
            .expect("meta"),
        "2"
    );
}

#[tokio::test]
async fn ressincroniza_de_novo_quando_a_marca_e_de_versao_anterior() {
    let ambiente = Ambiente::novo();
    ambiente
        .historico
        .definir_meta("appstate_ressincronizado", "1")
        .expect("marca antiga");
    programar_ressincronizacao(&ambiente, Ok(completo()));

    let primeira = ambiente.gravador.ressincronizar().await.expect("primeira");
    ambiente
        .gravador
        .tratar(EventoMotor::FimSincronizacaoAppState(completo()))
        .await;
    let segunda = ambiente.gravador.ressincronizar().await.expect("segunda");

    assert_eq!(
        (primeira, segunda, ressincronizacoes(&ambiente).len()),
        (true, false, 1),
        "a marca antiga ressincroniza; depois, na versão atual, não repete"
    );
}

/// A marca só vale depois que o fim da ressincronização versionada foi tratado e os adiados
/// dela aplicados: se o `serve` cai antes, a próxima subida refaz tudo.
#[tokio::test]
async fn marca_espera_o_fim_com_os_adiados_aplicados() {
    let mut ambiente = Ambiente::novo();
    duas_mensagens(&ambiente).await;
    programar_ressincronizacao(&ambiente, Ok(completo()));
    programar_ressincronizacao(&ambiente, Ok(completo()));

    ambiente
        .gravador
        .ressincronizar()
        .await
        .expect("primeira subida");
    ambiente.gravador.tratar(limpa(true)).await;
    let marca_antes_do_fim = ambiente
        .historico
        .meta("appstate_ressincronizado")
        .expect("meta");
    ambiente.reiniciar();
    let segunda = ambiente
        .gravador
        .ressincronizar()
        .await
        .expect("segunda subida");
    ambiente.gravador.tratar(limpa(true)).await;
    ambiente
        .gravador
        .tratar(EventoMotor::FimSincronizacaoAppState(completo()))
        .await;
    let terceira = ambiente
        .gravador
        .ressincronizar()
        .await
        .expect("terceira subida");

    assert_eq!(marca_antes_do_fim, "", "sem o fim, a marca não é gravada");
    assert_eq!(
        (segunda, terceira, ressincronizacoes(&ambiente).len()),
        (true, false, 2),
        "a nova subida refaz a ressincronização; depois do fim, não repete"
    );
    assert_eq!(
        ambiente.linha("SELECT count(*) FROM mensagens"),
        ["0"],
        "o fim aplicou a limpeza adiada"
    );
    assert_eq!(
        ambiente
            .historico
            .meta("appstate_ressincronizado")
            .expect("meta"),
        "2"
    );
}

#[tokio::test]
async fn fim_sem_a_colecao_das_limpezas_mantem_os_adiados() {
    let ambiente = Ambiente::novo();
    duas_mensagens(&ambiente).await;
    programar_ressincronizacao(&ambiente, Ok(completo()));
    ambiente.gravador.tratar(limpa(true)).await;
    ambiente.gravador.concluir_pendentes().await;

    ambiente
        .gravador
        .tratar(EventoMotor::FimSincronizacaoAppState(
            RelatorioSincronizacao {
                sincronizadas: vec![ColecaoAppState::Regular],
                ..RelatorioSincronizacao::default()
            },
        ))
        .await;
    assert_eq!(
        ambiente.linha("SELECT count(*) FROM mensagens"),
        ["2"],
        "o fim de outra coleção não aplica as limpezas"
    );

    ambiente
        .gravador
        .tratar(EventoMotor::FimSincronizacaoAppState(completo()))
        .await;
    assert_eq!(ambiente.linha("SELECT count(*) FROM mensagens"), ["0"]);
}

#[tokio::test]
async fn ressincronizacao_com_falha_nao_marca() {
    let ambiente = Ambiente::novo();
    programar_ressincronizacao(&ambiente, Err(ErroMotor::Motor("rede caiu".to_owned())));
    programar_ressincronizacao(&ambiente, Ok(incompleto()));

    let com_erro = ambiente.gravador.ressincronizar().await;
    let incompleta = ambiente.gravador.ressincronizar().await;

    assert!(com_erro.is_err(), "deveria devolver o erro: {com_erro:?}");
    assert!(
        incompleta.is_err(),
        "deveria devolver o erro: {incompleta:?}"
    );
    assert_eq!(
        ambiente
            .historico
            .meta("appstate_ressincronizado")
            .expect("meta"),
        "",
        "não pode marcar como feito"
    );
}

#[tokio::test]
async fn lida_do_celular_respeita_intervalo() {
    let ambiente = Ambiente::novo();
    ambiente
        .gravar(msg_grupo("A1", MARCOS, false, 100, texto("um")))
        .await;
    ambiente
        .gravar(msg_grupo("A2", MARCOS, false, 200, texto("dois")))
        .await;

    ambiente
        .gravador
        .tratar(lida(true, Some(150), Some(100)))
        .await;
    assert_eq!(
        ambiente.linha("SELECT lida_ate FROM conversas"),
        ["100"],
        "só até a mensagem que o celular leu"
    );
    ambiente.gravador.tratar(lida(true, Some(210), None)).await;
    assert_eq!(
        ambiente.linha("SELECT lida_ate FROM conversas"),
        ["210"],
        "sem intervalo, vale o horário da ação"
    );
}

/// Na ressincronização completa a ordem das ações não é garantida: um "limpar conversa" que
/// chegue antes da estrela não pode levar a mensagem que o celular manteve por ter estrela.
#[tokio::test]
async fn ressincronizacao_limpa_depois_das_estrelas() {
    let ambiente = Ambiente::novo();
    duas_mensagens(&ambiente).await;
    programar_ressincronizacao(&ambiente, Ok(completo()));
    ambiente
        .gravador
        .ressincronizar()
        .await
        .expect("ressincronizar");

    ambiente.gravador.tratar(limpa(true)).await;
    ambiente.gravador.tratar(estrela("A1", true)).await;
    ambiente
        .gravador
        .tratar(EventoMotor::FimSincronizacaoAppState(completo()))
        .await;
    ambiente.gravador.concluir_pendentes().await;

    assert_eq!(
        ambiente.linha("SELECT group_concat(id) FROM mensagens"),
        ["A1"],
        "a favorita do celular fica e a outra sai"
    );
    assert_eq!(
        ressincronizacoes(&ambiente).len(),
        1,
        "com a ressincronização em andamento, o adiado não pede outra"
    );
}

/// A sincronização que segue o pareamento não tem fim: o primeiro adiado pede uma
/// ressincronização, e a limpeza espera o fim dela, depois das estrelas.
#[tokio::test]
async fn primeira_sincronizacao_depois_do_pareamento_preserva_a_estrela() {
    let ambiente = Ambiente::novo();
    duas_mensagens(&ambiente).await;
    programar_ressincronizacao(&ambiente, Ok(completo()));

    ambiente.gravador.tratar(limpa(true)).await;
    ambiente.gravador.concluir_pendentes().await;
    assert_eq!(
        ambiente.linha("SELECT group_concat(id) FROM mensagens"),
        ["A1,A2"],
        "a limpeza da sincronização completa não se aplica na hora"
    );
    assert_eq!(
        ressincronizacoes(&ambiente),
        [format!(
            "{:?}",
            (
                &[ColecaoAppState::RegularAlta][..],
                ModoRessincronizacao::Incremental
            )
        )],
        "o adiado sem ressincronização em andamento pede uma"
    );
    ambiente.gravador.tratar(estrela("A1", true)).await;
    ambiente
        .gravador
        .tratar(EventoMotor::FimSincronizacaoAppState(completo()))
        .await;

    assert_eq!(
        ambiente.linha("SELECT group_concat(id) FROM mensagens"),
        ["A1"],
        "a favorita do celular fica e a outra sai"
    );
}

#[tokio::test]
async fn adiados_ficam_pendentes_com_erro_ou_fim_incompleto() {
    let ambiente = Ambiente::novo();
    duas_mensagens(&ambiente).await;
    ambiente.gravador.tratar(estrela("A1", false)).await;
    programar_ressincronizacao(&ambiente, Err(ErroMotor::Motor("rede caiu".to_owned())));

    ambiente.gravador.tratar(limpa(true)).await;
    ambiente.gravador.concluir_pendentes().await;
    ambiente
        .gravador
        .tratar(EventoMotor::FimSincronizacaoAppState(incompleto()))
        .await;
    assert_eq!(
        ambiente.linha("SELECT group_concat(id) FROM mensagens"),
        ["A1,A2"],
        "na dúvida, não apaga"
    );

    ambiente
        .gravador
        .tratar(EventoMotor::FimSincronizacaoAppState(completo()))
        .await;
    assert_eq!(
        ambiente.linha("SELECT group_concat(id) FROM mensagens"),
        ["A1"],
        "o próximo fim completo aplica a fila"
    );
}

#[tokio::test]
async fn apagar_para_mim_so_espera_na_sincronizacao_completa() {
    let ambiente = Ambiente::novo();
    duas_mensagens(&ambiente).await;
    programar_ressincronizacao(&ambiente, Ok(completo()));

    ambiente
        .gravador
        .tratar(apagada_para_mim("A1", false))
        .await;
    ambiente.gravador.tratar(apagada_para_mim("A2", true)).await;
    ambiente.gravador.concluir_pendentes().await;
    assert_eq!(
        ambiente.linha("SELECT group_concat(id) FROM mensagens"),
        ["A2"],
        "fora da sincronização completa apaga na hora; nela, espera o fim"
    );

    ambiente
        .gravador
        .tratar(EventoMotor::FimSincronizacaoAppState(completo()))
        .await;
    assert_eq!(ambiente.linha("SELECT count(*) FROM mensagens"), ["0"]);
}

#[tokio::test]
async fn contato_da_agenda_sobrescreve_o_nome() {
    let ambiente = Ambiente::novo();
    ambiente
        .historico
        .salvar_contato(
            &Contato {
                jid: "123456@lid".to_owned(),
                numero: String::new(),
                nome: "Marcos".to_owned(),
                ..Default::default()
            },
            false,
        )
        .expect("contato com o nome de exibição");
    let mut contato = acao::ContactAction::default();
    contato.full_name = Some("Marcos Silva".to_owned());
    contato.pn_jid = Some(MARCOS.to_owned());

    ambiente
        .gravador
        .tratar(EventoMotor::Contato(mudanca("123456@lid", None, contato)))
        .await;

    assert_eq!(
        ambiente.linha("SELECT nome, numero FROM contatos WHERE jid = '123456@lid'"),
        ["Marcos Silva", "556299990000"]
    );
}

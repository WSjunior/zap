//! Chamadas das telas novas ao serviço, sobre o [`Transporte`]: cada função é a sequência de
//! rotas de uma ação (gravar e reler, consultar duas rotas juntas), testada com o dublê.

use serde_json::json;

use zap_api::{
    Agendamento, Automacao, ConfiguracaoAgente, Contato, CorpoChamada, CorpoLigar, EstadoAutomacao,
    GruposComunidade, InfoGrupo, Interacao, ItemTranscricao, ListaAgendamentos, ListaContatos,
    RespostaInteracao, ResumoEnvios, TranscricaoChamada,
};

use crate::acoes::{rota_conversa, rota_da_mensagem};
use crate::api::{Conversa, Resultado, Transporte, codificar};
use crate::modelo::agente::{Estatisticas, PainelAgente};

/// O que a tela "Agente" lê no socket da própria conta: `GET /conta`, o estado da fila (no
/// `GET /automacao`), `GET /estatisticas` e os contatos da conta. A falha só das estatísticas
/// não impede a tela.
pub(crate) fn agente(t: &impl Transporte) -> Resultado<PainelAgente> {
    let config = t.obter("/conta")?;
    let automacao: EstadoAutomacao = t.obter("/automacao")?;
    let estatisticas = match t.obter::<ResumoEnvios>("/estatisticas") {
        Ok(r) => Estatisticas::Tabela(r),
        Err(e) => Estatisticas::Falha(e.to_string()),
    };
    Ok(PainelAgente {
        config,
        estado: automacao.estado.unwrap_or_default(),
        estatisticas,
        contatos: contatos(t, "", "")?,
    })
}

/// `POST /chamadas/ligar`: liga para a conversa direta `para` (com `video`, já com a câmera) e
/// devolve o ID da chamada.
pub(crate) fn ligar(t: &impl Transporte, para: &str, video: bool) -> Resultado<String> {
    let CorpoChamada { id } = t.enviar(
        "/chamadas/ligar",
        &CorpoLigar {
            para: para.to_owned(),
            video,
        },
    )?;
    Ok(id)
}

/// Encaminha as mensagens `ids` da `conversa` aos `destinos` e, com `texto`, manda depois a
/// mensagem a cada um, como o "Adicione uma mensagem" do WhatsApp.
pub(crate) fn encaminhar(
    t: &impl Transporte,
    conversa: &str,
    ids: &[String],
    destinos: &[String],
    texto: &str,
) -> Resultado<()> {
    for id in ids {
        t.enviar::<serde_json::Value>(
            &rota_da_mensagem(conversa, id, "encaminhar"),
            &json!({ "destinos": destinos }),
        )?;
    }
    let texto = texto.trim();
    if !texto.is_empty() {
        for destino in destinos {
            t.enviar::<serde_json::Value>(
                &rota_conversa(destino, "mensagens"),
                &json!({ "texto": texto }),
            )?;
        }
    }
    Ok(())
}

/// `GET /chamadas/transcricao?id=`: as falas da ligação `id`, na ordem.
pub(crate) fn transcricao(t: &impl Transporte, id: &str) -> Resultado<Vec<ItemTranscricao>> {
    let TranscricaoChamada { itens } =
        t.obter(&format!("/chamadas/transcricao?id={}", codificar(id)))?;
    Ok(itens)
}

/// `POST /conta`: grava quem pode pedir ao agente e devolve o que ficou gravado.
pub(crate) fn salvar_agente(
    t: &impl Transporte,
    config: &ConfiguracaoAgente,
) -> Resultado<ConfiguracaoAgente> {
    t.enviar("/conta", config)
}

/// A automação da conta aberta (`GET /automacao`) e os contatos dela, para os nomes das listas.
pub(crate) fn automacao(t: &impl Transporte) -> Resultado<(Automacao, Vec<Contato>)> {
    let estado: EstadoAutomacao = t.obter("/automacao")?;
    Ok((estado.config, contatos(t, "", "")?))
}

/// `GET /api/contatos?q=`: os contatos da conta aberta ou, com `conta`, os de uma conta de agente
/// pela principal (`&conta=`).
pub(crate) fn contatos(t: &impl Transporte, termo: &str, conta: &str) -> Resultado<Vec<Contato>> {
    let mut rota = format!("/api/contatos?q={}", codificar(termo));
    if !conta.is_empty() {
        rota.push_str("&conta=");
        rota.push_str(&codificar(conta));
    }
    let lista: ListaContatos = t.obter(&rota)?;
    Ok(lista.contatos)
}

/// `POST /automacao`: grava a automação da conta aberta.
pub(crate) fn salvar_automacao(t: &impl Transporte, config: &Automacao) -> Resultado<()> {
    t.enviar::<serde_json::Value>("/automacao", config)?;
    Ok(())
}

/// Grupos de uma comunidade (`GET /api/comunidades/{jid}`).
pub(crate) fn comunidade(t: &impl Transporte, jid: &str) -> Resultado<Vec<Conversa>> {
    let g: GruposComunidade = t.obter(&format!("/api/comunidades/{}", codificar(jid)))?;
    Ok(g.grupos)
}

/// Menu interativo de uma mensagem; `None` quando a rota devolve `null`.
pub(crate) fn interacao(
    t: &impl Transporte,
    conversa: &str,
    id: &str,
) -> Resultado<Option<Interacao>> {
    t.obter(&rota_interacao(conversa, id))
}

/// Escolhe uma opção do menu interativo.
pub(crate) fn responder_interacao(
    t: &impl Transporte,
    conversa: &str,
    id: &str,
    opcao: &str,
) -> Resultado<RespostaInteracao> {
    t.enviar(&rota_interacao(conversa, id), &json!({ "opcao": opcao }))
}

/// Grava um agendamento (novo com `id` 0, ou edição) e devolve o salvo.
pub(crate) fn salvar_agendamento(t: &impl Transporte, a: &Agendamento) -> Resultado<Agendamento> {
    t.enviar("/api/agendamentos", a)
}

/// Pausa ou ativa um agendamento (o mesmo `POST` com o id) e relê a lista.
pub(crate) fn alternar_agendamento(
    t: &impl Transporte,
    a: &Agendamento,
) -> Resultado<Vec<Agendamento>> {
    let mut novo = a.clone();
    novo.ativo = !a.ativo;
    salvar_agendamento(t, &novo)?;
    let lista: ListaAgendamentos = t.obter("/api/agendamentos")?;
    Ok(lista.agendamentos)
}

/// Troca o nome do grupo e relê os dados.
pub(crate) fn renomear_grupo(t: &impl Transporte, jid: &str, nome: &str) -> Resultado<InfoGrupo> {
    t.enviar::<serde_json::Value>(&rota_grupo(jid, "/nome"), &json!({ "nome": nome }))?;
    t.obter(&rota_grupo(jid, ""))
}

/// Troca a descrição do grupo e relê os dados.
pub(crate) fn descrever_grupo(
    t: &impl Transporte,
    jid: &str,
    descricao: &str,
) -> Resultado<InfoGrupo> {
    t.enviar::<serde_json::Value>(
        &rota_grupo(jid, "/descricao"),
        &json!({ "descricao": descricao }),
    )?;
    t.obter(&rota_grupo(jid, ""))
}

/// Remove a foto do grupo e relê os dados.
pub(crate) fn remover_foto_grupo(t: &impl Transporte, jid: &str) -> Resultado<InfoGrupo> {
    t.enviar::<serde_json::Value>(&rota_grupo(jid, "/foto/remover"), &json!({}))?;
    t.obter(&rota_grupo(jid, ""))
}

/// Bytes da mídia de uma mensagem; com `reenviar`, pede antes ao celular que a envie de novo.
pub(crate) fn midia(
    t: &impl Transporte,
    conversa: &str,
    id: &str,
    reenviar: bool,
) -> Resultado<Vec<u8>> {
    let resto = if reenviar {
        "midia?reenviar=1"
    } else {
        "midia"
    };
    t.bytes(&rota_da_mensagem(conversa, id, resto))
}

fn rota_interacao(conversa: &str, id: &str) -> String {
    rota_da_mensagem(conversa, id, "interacao")
}

fn rota_grupo(jid: &str, resto: &str) -> String {
    rota_conversa(jid, &format!("grupo{resto}"))
}

#[cfg(test)]
mod testes {
    use serde_json::json;

    use super::*;
    use crate::falso::TransporteFalso;

    const CONTA: &str = r#"{"dono":"5511900000001@s.whatsapp.net",
        "autorizados":["5511900000001@s.whatsapp.net","5511900000002@s.whatsapp.net"],
        "grupos":["120363000000000001@g.us"]}"#;

    #[test]
    fn agente_le_a_conta_a_fila_as_estatisticas_e_os_contatos_no_proprio_socket() {
        let t = TransporteFalso::default();
        t.responde("GET /conta", CONTA)
            .responde(
                "GET /automacao",
                r#"{"config":{"silenciarArquivar":true,"permitidas":[]},
                    "estado":{"pendente":2,"agente_visto":"10","agente_nome":"Hermes"}}"#,
            )
            .responde(
                "GET /estatisticas",
                r#"{"hoje":{"enviados":3},"total":{"enviados":40}}"#,
            )
            .responde(
                "GET /api/contatos?q=",
                r#"{"contatos":[{"jid":"5511900000002@s.whatsapp.net","nome":"Ana"}]}"#,
            );
        let p = agente(&t).unwrap();
        assert_eq!(p.config.dono, "5511900000001@s.whatsapp.net");
        assert_eq!(p.config.grupos, ["120363000000000001@g.us"]);
        assert_eq!(p.estado.contagens["pendente"], 2);
        assert_eq!(p.estado.agente_nome, "Hermes");
        let Estatisticas::Tabela(r) = &p.estatisticas else {
            panic!("{:?}", p.estatisticas);
        };
        assert_eq!((r.hoje.enviados, r.total.enviados), (3, 40));
        assert_eq!(p.contatos[0].nome, "Ana");
        assert!(
            t.rotas().iter().all(|r| !r.contains("conta=")),
            "a conta aberta lê tudo no próprio socket: {:?}",
            t.rotas()
        );
    }

    #[test]
    fn agente_sem_estatisticas_mostra_o_motivo_e_sem_conta_falha() {
        let t = TransporteFalso::default();
        t.responde("GET /conta", CONTA)
            .responde("GET /automacao", r#"{"config":{},"estado":null}"#)
            .recusa("GET /estatisticas", 503, "estatísticas indisponíveis")
            .responde("GET /api/contatos?q=", r#"{"contatos":[]}"#);
        let p = agente(&t).unwrap();
        assert_eq!(
            p.estatisticas,
            Estatisticas::Falha("estatísticas indisponíveis".into())
        );
        assert_eq!(p.estado, zap_api::EstadoAgente::default());

        let t = TransporteFalso::default();
        t.recusa("GET /conta", 404, "404 page not found");
        assert_eq!(agente(&t).unwrap_err().codigo(), Some(404));
    }

    #[test]
    fn tela_chamada_ligar_manda_a_conversa_e_devolve_o_id() {
        let t = TransporteFalso::default();
        t.responde("POST /chamadas/ligar", r#"{"id":"SAIDA1"}"#)
            .responde("POST /chamadas/ligar", r#"{"id":"SAIDA2"}"#);

        assert_eq!(
            ligar(&t, "5511900000001@s.whatsapp.net", false).unwrap(),
            "SAIDA1"
        );
        ligar(&t, "5511900000001@s.whatsapp.net", true).unwrap();
        assert_eq!(
            t.chamadas()[0].corpo,
            Some(json!({"para": "5511900000001@s.whatsapp.net"}))
        );
        assert_eq!(
            t.chamadas()[1].corpo,
            Some(json!({"para": "5511900000001@s.whatsapp.net", "video": true}))
        );

        let t = TransporteFalso::default();
        t.recusa(
            "POST /chamadas/ligar",
            409,
            "já há uma chamada em andamento",
        );
        assert_eq!(
            ligar(&t, "5511900000001@s.whatsapp.net", false)
                .unwrap_err()
                .codigo(),
            Some(409)
        );
    }

    #[test]
    fn tela_chamada_transcricao_pelo_id_codificado() {
        let t = TransporteFalso::default();
        t.responde(
            "GET /chamadas/transcricao?id=A%2BB",
            r#"{"itens":[{"quem":"agente","texto":"Mandei.","em_ms":1500}]}"#,
        );

        let itens = transcricao(&t, "A+B").unwrap();

        assert_eq!(
            itens,
            [ItemTranscricao {
                quem: "agente".into(),
                texto: "Mandei.".into(),
                em_ms: 1500,
            }]
        );
    }

    #[test]
    fn salvar_agente_manda_dono_autorizados_e_grupos_e_devolve_o_gravado() {
        let t = TransporteFalso::default();
        t.responde("POST /conta", CONTA);
        let corpo = ConfiguracaoAgente {
            dono: "5511900000001".into(),
            autorizados: vec!["5511900000002@s.whatsapp.net".into()],
            grupos: vec!["120363000000000001@g.us".into()],
        };
        let gravada = salvar_agente(&t, &corpo).unwrap();
        assert_eq!(gravada.autorizados.len(), 2);
        assert_eq!(
            t.chamadas()[0].corpo,
            Some(json!({"dono": "5511900000001",
                "autorizados": ["5511900000002@s.whatsapp.net"],
                "grupos": ["120363000000000001@g.us"]}))
        );
    }

    #[test]
    fn automacao_le_a_config_e_os_contatos_da_conta_aberta() {
        let t = TransporteFalso::default();
        t.responde(
            "GET /automacao",
            r#"{"config":{"silenciarArquivar":true,"permitidas":["1@g.us"]},"estado":null}"#,
        )
        .responde(
            "GET /api/contatos?q=",
            r#"{"contatos":[{"jid":"5511@s.whatsapp.net","nome":"Ana","numero":"5511"}]}"#,
        );
        let (config, contatos) = automacao(&t).unwrap();
        assert!(config.silenciar_arquivar);
        assert_eq!(config.permitidas, ["1@g.us"]);
        assert_eq!(contatos[0].nome, "Ana");
    }

    #[test]
    fn salvar_automacao_grava_na_conta_aberta() {
        let t = TransporteFalso::default();
        t.responde("POST /automacao", r#"{"ok":true}"#);
        let config = Automacao {
            silenciar_arquivar: true,
            permitidas: vec!["1@g.us".into()],
        };
        salvar_automacao(&t, &config).unwrap();
        assert_eq!(
            t.chamadas()[0].corpo,
            Some(json!({"silenciarArquivar": true, "permitidas": ["1@g.us"]}))
        );
    }

    #[test]
    fn busca_de_contatos_codifica_o_termo_e_a_conta_de_agente() {
        let t = TransporteFalso::default();
        t.responde(
            "GET /api/contatos?q=s%C3%A3o%20jo&conta=loja",
            r#"{"contatos":[]}"#,
        )
        .responde("GET /api/contatos?q=ana", r#"{"contatos":[]}"#);
        assert!(contatos(&t, "são jo", "loja").unwrap().is_empty());
        assert!(contatos(&t, "ana", "").unwrap().is_empty());
    }

    #[test]
    fn comunidade_pede_os_grupos_pelo_jid() {
        let t = TransporteFalso::default();
        t.responde(
            "GET /api/comunidades/c%40g.us",
            r#"{"grupos":[{"jid":"1@g.us","nome":"Avisos","ehAvisos":true}]}"#,
        );
        let g = comunidade(&t, "c@g.us").unwrap();
        assert!(g[0].eh_avisos);
    }

    #[test]
    fn interacao_nula_vira_none() {
        let t = TransporteFalso::default();
        t.responde(
            "GET /api/conversas/5564%40s.whatsapp.net/mensagens/AB/interacao",
            "null",
        );
        assert_eq!(interacao(&t, "5564@s.whatsapp.net", "AB").unwrap(), None);
    }

    #[test]
    fn responder_interacao_manda_o_id_da_opcao() {
        let t = TransporteFalso::default();
        t.responde(
            "POST /api/conversas/5564%40s.whatsapp.net/mensagens/AB/interacao",
            r#"{"estado":"aguardando","mensagem":"Decisão enviada"}"#,
        );
        let r = responder_interacao(&t, "5564@s.whatsapp.net", "AB", "aprovar").unwrap();
        assert_eq!(r.estado, "aguardando");
        assert_eq!(t.chamadas()[0].corpo, Some(json!({"opcao": "aprovar"})));
    }

    #[test]
    fn alternar_agendamento_grava_com_o_id_e_rele_a_lista() {
        let t = TransporteFalso::default();
        t.responde("POST /api/agendamentos", r#"{"id":7,"ativo":false}"#)
            .responde(
                "GET /api/agendamentos",
                r#"{"agendamentos":[{"id":7,"ativo":false}]}"#,
            );
        let a = Agendamento {
            id: 7,
            conta: "pessoal".into(),
            conversa: "1@g.us".into(),
            ativo: true,
            ..Default::default()
        };
        let lista = alternar_agendamento(&t, &a).unwrap();
        assert!(!lista[0].ativo);
        let corpo = t.chamadas()[0].corpo.clone().unwrap();
        assert_eq!(corpo["id"], 7);
        assert_eq!(corpo["ativo"], false);
        assert_eq!(corpo["conversa"], "1@g.us");
        assert_eq!(
            t.rotas(),
            ["POST /api/agendamentos", "GET /api/agendamentos"]
        );
    }

    #[test]
    fn renomear_e_descrever_regravam_e_releem_o_grupo() {
        let t = TransporteFalso::default();
        t.responde("POST /api/conversas/1%40g.us/grupo/nome", r#"{"ok":true}"#)
            .responde("GET /api/conversas/1%40g.us/grupo", r#"{"nome":"Novo"}"#)
            .responde(
                "POST /api/conversas/1%40g.us/grupo/descricao",
                r#"{"ok":true}"#,
            )
            .responde(
                "GET /api/conversas/1%40g.us/grupo",
                r#"{"nome":"Novo","descricao":"D"}"#,
            );
        assert_eq!(renomear_grupo(&t, "1@g.us", "Novo").unwrap().nome, "Novo");
        assert_eq!(descrever_grupo(&t, "1@g.us", "D").unwrap().descricao, "D");
        let corpos: Vec<_> = t.chamadas().into_iter().filter_map(|c| c.corpo).collect();
        assert_eq!(corpos, [json!({"nome": "Novo"}), json!({"descricao": "D"})]);
    }

    #[test]
    fn encaminhar_manda_cada_mensagem_e_depois_o_texto_a_cada_destino() {
        let t = TransporteFalso::default();
        t.responde(
            "POST /api/conversas/1%40g.us/mensagens/A/encaminhar",
            r#"{"ok":true}"#,
        )
        .responde(
            "POST /api/conversas/1%40g.us/mensagens/B/encaminhar",
            r#"{"ok":true}"#,
        )
        .responde("POST /api/conversas/2%40g.us/mensagens", r#"{"id":"X"}"#)
        .responde(
            "POST /api/conversas/3%40s.whatsapp.net/mensagens",
            r#"{"id":"Y"}"#,
        );
        let destinos = ["2@g.us".to_owned(), "3@s.whatsapp.net".to_owned()];
        let ids = ["A".to_owned(), "B".to_owned()];
        encaminhar(&t, "1@g.us", &ids, &destinos, "  olha isso  ").unwrap();
        assert_eq!(
            t.rotas(),
            [
                "POST /api/conversas/1%40g.us/mensagens/A/encaminhar",
                "POST /api/conversas/1%40g.us/mensagens/B/encaminhar",
                "POST /api/conversas/2%40g.us/mensagens",
                "POST /api/conversas/3%40s.whatsapp.net/mensagens",
            ]
        );
        let corpos: Vec<_> = t.chamadas().into_iter().filter_map(|c| c.corpo).collect();
        assert_eq!(corpos[0], json!({"destinos": destinos}));
        assert_eq!(corpos[2], json!({"texto": "olha isso"}));
    }

    #[test]
    fn encaminhar_sem_texto_nao_manda_mensagem() {
        let t = TransporteFalso::default();
        t.responde(
            "POST /api/conversas/1%40g.us/mensagens/A/encaminhar",
            r#"{"ok":true}"#,
        );
        encaminhar(&t, "1@g.us", &["A".to_owned()], &["2@g.us".to_owned()], " ").unwrap();
        assert_eq!(
            t.rotas(),
            ["POST /api/conversas/1%40g.us/mensagens/A/encaminhar"]
        );
    }

    #[test]
    fn remover_foto_manda_corpo_vazio_e_rele() {
        let t = TransporteFalso::default();
        t.responde(
            "POST /api/conversas/1%40g.us/grupo/foto/remover",
            r#"{"ok":true}"#,
        )
        .responde("GET /api/conversas/1%40g.us/grupo", r#"{"nome":"G"}"#);
        remover_foto_grupo(&t, "1@g.us").unwrap();
        assert_eq!(t.chamadas()[0].corpo, Some(json!({})));
        assert_eq!(
            t.rotas(),
            [
                "POST /api/conversas/1%40g.us/grupo/foto/remover",
                "GET /api/conversas/1%40g.us/grupo"
            ]
        );
    }

    #[test]
    fn midia_vencida_traz_o_codigo_410_e_o_reenvio_pede_ao_celular() {
        let t = TransporteFalso::default();
        t.recusa(
            "GET /api/conversas/1%40g.us/mensagens/X/midia",
            410,
            "Mídia indisponível",
        )
        .responde(
            "GET /api/conversas/1%40g.us/mensagens/X/midia?reenviar=1",
            "dados",
        );
        assert_eq!(
            midia(&t, "1@g.us", "X", false).unwrap_err().codigo(),
            Some(410)
        );
        assert_eq!(midia(&t, "1@g.us", "X", true).unwrap(), b"dados");
    }
}

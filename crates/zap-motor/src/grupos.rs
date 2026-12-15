//! Grupos da whatsapp-rust no formato do contrato.

use wacore_binary::Jid;
use whatsapp_rust::{GroupMetadata, GroupParticipant, JoinGroupResult, ParticipantChangeResponse};

use zap_motor_contrato::{EntradaGrupo, InfoGrupo, ParticipanteGrupo, ResultadoParticipante};

/// Os dados do grupo que o serviço grava no banco e mostra na prévia de convite. Temporizador
/// zerado é temporizador desligado.
pub(crate) fn info_grupo(grupo: GroupMetadata) -> InfoGrupo {
    InfoGrupo {
        jid: grupo.id,
        nome: grupo.subject.unwrap_or_default(),
        descricao: grupo.description,
        descricao_id: grupo.description_id,
        participantes: grupo.participants.into_iter().map(participante).collect(),
        quantidade_participantes: grupo.participant_count,
        so_admins_enviam: grupo.is_announcement,
        so_admins_editam: grupo.is_locked,
        aprovacao_entrada: grupo.membership_approval,
        temporizador: grupo
            .ephemeral
            .and_then(|temporario| temporario.expiration)
            .filter(|segundos| *segundos > 0),
        comunidade: grupo.is_parent_group,
        avisos: grupo.is_default_sub_group,
        comunidade_pai: grupo.parent_group_jid,
        criado_em: grupo.creation_time,
    }
}

/// O grupo recém-criado, com o erro de cada participante que o servidor não adicionou. A recusa
/// de quem não veio na lista de participantes entra como participante novo, só com o JID e o
/// erro.
pub(crate) fn grupo_criado(grupo: GroupMetadata, erros: Vec<(Jid, String)>) -> InfoGrupo {
    let mut info = info_grupo(grupo);
    for (jid, erro) in erros {
        let mesmo = |p: &&mut ParticipanteGrupo| {
            p.jid == jid || p.telefone.as_ref() == Some(&jid) || p.lid.as_ref() == Some(&jid)
        };
        match info.participantes.iter_mut().find(mesmo) {
            Some(participante) => participante.erro = Some(erro),
            None => info.participantes.push(ParticipanteGrupo {
                telefone: jid.is_pn().then(|| jid.clone()),
                lid: jid.is_lid().then(|| jid.clone()),
                jid,
                admin: false,
                super_admin: false,
                erro: Some(erro),
            }),
        }
    }
    info
}

/// O resultado da mudança de participantes, com o código de erro do servidor por participante.
pub(crate) fn resultado_participante(resposta: ParticipantChangeResponse) -> ResultadoParticipante {
    ResultadoParticipante {
        jid: resposta.jid,
        telefone: resposta.phone_number,
        erro: resposta.error,
    }
}

/// A entrada pelo link: no grupo ou à espera de aprovação.
pub(crate) fn entrada_grupo(resultado: JoinGroupResult) -> EntradaGrupo {
    match resultado {
        JoinGroupResult::Joined(grupo) => EntradaGrupo::Entrou(grupo),
        JoinGroupResult::PendingApproval(grupo) => EntradaGrupo::Pendente(grupo),
    }
}

/// O participante com o telefone e o `@lid` que se conhecem: o servidor manda o outro lado em
/// `phone_number` ou `lid`, e o próprio `jid` já é um dos dois.
fn participante(participante: GroupParticipant) -> ParticipanteGrupo {
    let admin = participante.is_admin();
    let super_admin = participante.is_super_admin();
    let GroupParticipant {
        jid,
        phone_number,
        lid,
        ..
    } = participante;
    ParticipanteGrupo {
        telefone: phone_number.or_else(|| jid.is_pn().then(|| jid.clone())),
        lid: lid.or_else(|| jid.is_lid().then(|| jid.clone())),
        jid,
        admin,
        super_admin,
        erro: None,
    }
}

#[cfg(test)]
mod tests {
    use wacore_binary::Jid;
    use whatsapp_rust::{
        GroupEphemeralSettings, GroupMetadata, GroupParticipant, JoinGroupResult, ParticipantType,
    };

    use zap_motor_contrato::{EntradaGrupo, InfoGrupo, ParticipanteGrupo};

    use super::{entrada_grupo, grupo_criado, info_grupo};

    fn jid(texto: &str) -> Jid {
        texto.parse().expect("JID")
    }

    fn metadados() -> GroupMetadata {
        let mut admin = GroupParticipant::new(jid("100000000000001@lid"));
        admin.phone_number = Some(jid("5562900000001@s.whatsapp.net"));
        admin.participant_type = ParticipantType::SuperAdmin;
        let mut membro = GroupParticipant::new(jid("5562900000002@s.whatsapp.net"));
        membro.lid = Some(jid("100000000000002@lid"));
        let mut grupo = GroupMetadata::new(jid("120363000000000001@g.us"));
        grupo.subject = Some("Família".to_owned());
        grupo.description = Some("Combinados".to_owned());
        grupo.description_id = Some("DESC1".to_owned());
        grupo.participants = vec![admin, membro];
        grupo.participant_count = Some(2);
        grupo.is_announcement = true;
        grupo.is_locked = false;
        grupo.membership_approval = true;
        grupo.ephemeral = Some(GroupEphemeralSettings {
            expiration: Some(604_800),
            trigger: None,
        });
        grupo.parent_group_jid = Some(jid("120363000000000009@g.us"));
        grupo.creation_time = Some(1_700_000_000);
        grupo
    }

    #[test]
    fn grupo_sai_com_participantes_nos_dois_enderecamentos() {
        let info = info_grupo(metadados());

        assert_eq!(
            info,
            InfoGrupo {
                jid: jid("120363000000000001@g.us"),
                nome: "Família".to_owned(),
                descricao: Some("Combinados".to_owned()),
                descricao_id: Some("DESC1".to_owned()),
                participantes: vec![
                    ParticipanteGrupo {
                        jid: jid("100000000000001@lid"),
                        telefone: Some(jid("5562900000001@s.whatsapp.net")),
                        lid: Some(jid("100000000000001@lid")),
                        admin: true,
                        super_admin: true,
                        erro: None,
                    },
                    ParticipanteGrupo {
                        jid: jid("5562900000002@s.whatsapp.net"),
                        telefone: Some(jid("5562900000002@s.whatsapp.net")),
                        lid: Some(jid("100000000000002@lid")),
                        admin: false,
                        super_admin: false,
                        erro: None,
                    },
                ],
                quantidade_participantes: Some(2),
                so_admins_enviam: true,
                so_admins_editam: false,
                aprovacao_entrada: true,
                temporizador: Some(604_800),
                comunidade: false,
                avisos: false,
                comunidade_pai: Some(jid("120363000000000009@g.us")),
                criado_em: Some(1_700_000_000),
            }
        );
    }

    #[test]
    fn temporizador_zerado_e_desligado() {
        let mut grupo = metadados();
        grupo.ephemeral = Some(GroupEphemeralSettings {
            expiration: Some(0),
            trigger: None,
        });
        grupo.subject = None;

        let info = info_grupo(grupo);

        assert_eq!((info.temporizador, info.nome.as_str()), (None, ""));
    }

    #[test]
    fn entrada_a_espera_de_aprovacao_fica_pendente() {
        assert_eq!(
            entrada_grupo(JoinGroupResult::PendingApproval(jid(
                "120363000000000001@g.us"
            ))),
            EntradaGrupo::Pendente(jid("120363000000000001@g.us"))
        );
    }

    #[test]
    fn erros_da_criacao_vem_do_atributo_error_de_cada_participante() {
        use wacore_binary::builder::NodeBuilder;
        let participante = |user: &str, erro: Option<&str>| {
            let mut no = NodeBuilder::new("participant").attr("jid", Jid::pn(user));
            if let Some(erro) = erro {
                no = no.attr("error", erro);
            }
            no.build()
        };
        let resposta = NodeBuilder::new("iq")
            .children([NodeBuilder::new("group")
                .attr("id", "120363999")
                .children([
                    participante("556211110000", Some("403")),
                    participante("556299990000", None),
                ])
                .build()])
            .build();

        let erros = whatsapp_rust::create_group_participant_errors(&resposta.as_node_ref());

        assert_eq!(erros, [(Jid::pn("556211110000"), "403".to_owned())]);
    }

    #[test]
    fn grupo_criado_marca_o_erro_em_quem_nao_entrou() {
        let erros = vec![
            (jid("5562900000002@s.whatsapp.net"), "403".to_owned()),
            (jid("5562900000003@s.whatsapp.net"), "408".to_owned()),
        ];

        let info = grupo_criado(metadados(), erros);

        let erro_de = |alvo: &str| {
            info.participantes
                .iter()
                .find(|p| p.jid == jid(alvo))
                .map(|p| p.erro.clone())
        };
        assert_eq!(erro_de("100000000000001@lid"), Some(None), "quem entrou");
        assert_eq!(
            erro_de("5562900000002@s.whatsapp.net"),
            Some(Some("403".to_owned())),
            "{info:?}"
        );
        assert_eq!(
            erro_de("5562900000003@s.whatsapp.net"),
            Some(Some("408".to_owned())),
            "recusa fora da lista: {info:?}"
        );
    }
}

//! O número de telefone como a janela mostra: o `@lid` não é telefone e nunca aparece.

use zap_api::ParticipanteGrupo;

/// O que vai no lugar do nome de quem não tem nome nem telefone conhecido.
pub(crate) const SEM_NOME: &str = "Sem nome";

/// "+5564..." do JID de telefone (`@s.whatsapp.net`, com ou sem aparelho) ou do número puro;
/// `None` para `@lid`, grupo ou vazio.
pub(crate) fn numero_exibido(jid: &str) -> Option<String> {
    let (usuario, servidor) = jid.split_once('@').unwrap_or((jid, "s.whatsapp.net"));
    let usuario = usuario.split(':').next().unwrap_or_default();
    (servidor == "s.whatsapp.net" && !usuario.is_empty()).then(|| format!("+{usuario}"))
}

/// O telefone do participante: o da conversa direta com ele ou o do próprio JID.
pub(crate) fn numero_do_participante(p: &ParticipanteGrupo) -> Option<String> {
    numero_exibido(&p.telefone).or_else(|| numero_exibido(&p.jid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numero_sem_dominio_nem_aparelho_e_nunca_do_lid() {
        assert_eq!(
            numero_exibido("5511900000002@s.whatsapp.net").as_deref(),
            Some("+5511900000002")
        );
        assert_eq!(
            numero_exibido("5511900000002:12@s.whatsapp.net").as_deref(),
            Some("+5511900000002")
        );
        assert_eq!(
            numero_exibido("5511900000002").as_deref(),
            Some("+5511900000002")
        );
        assert_eq!(numero_exibido("123456789012345@lid"), None);
        assert_eq!(numero_exibido("120363000000000000@g.us"), None);
        assert_eq!(numero_exibido(""), None);
    }

    #[test]
    fn numero_do_participante_pela_conversa_ou_pelo_jid() {
        let p = |jid: &str, telefone: &str| ParticipanteGrupo {
            jid: jid.to_owned(),
            telefone: telefone.to_owned(),
            ..ParticipanteGrupo::default()
        };
        assert_eq!(
            numero_do_participante(&p("1@lid", "5511900000003@s.whatsapp.net")).as_deref(),
            Some("+5511900000003")
        );
        assert_eq!(
            numero_do_participante(&p("5511900000004@s.whatsapp.net", "")).as_deref(),
            Some("+5511900000004")
        );
        assert_eq!(numero_do_participante(&p("1@lid", "1@lid")), None);
    }
}

//! Edição dos dados do grupo no próprio lugar (nome e descrição) e o menu da foto.

use zap_api::InfoGrupo;

/// Limite do nome do grupo no WhatsApp.
pub(crate) const LIMITE_NOME: usize = 100;
/// Limite da descrição do grupo no WhatsApp.
pub(crate) const LIMITE_DESCRICAO: usize = 2048;

/// O que o clique na foto grande faz.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CliqueFoto {
    /// Sem permissão: nada.
    Nada,
    /// Grupo sem foto: abre o seletor de arquivo direto.
    Seletor,
    /// Grupo com foto: menu "Carregar foto / Remover foto".
    Menu,
}

/// Nome a salvar: `Err` com o aviso quando vazio, `Ok(None)` quando igual ao atual (a rota não é
/// chamada).
pub(crate) fn conferir_nome(novo: &str, atual: &str) -> Result<Option<String>, &'static str> {
    let novo = novo.trim();
    if novo.is_empty() {
        Err("O nome do grupo não pode ficar vazio")
    } else if novo == atual.trim() {
        Ok(None)
    } else {
        Ok(Some(novo.to_owned()))
    }
}

/// Descrição a salvar (pode ficar vazia); `None` quando igual à atual.
pub(crate) fn conferir_descricao(nova: &str, atual: &str) -> Option<String> {
    let nova = nova.trim();
    (nova != atual.trim()).then(|| nova.to_owned())
}

/// Caracteres que ainda cabem no campo.
pub(crate) fn restantes(texto: &str, limite: usize) -> usize {
    limite.saturating_sub(texto.chars().count())
}

/// Quem pode editar os dados do grupo.
pub(crate) fn pode_editar(info: &InfoGrupo) -> bool {
    info.sou_admin || info.pode_editar
}

pub(crate) fn clique_foto(info: &InfoGrupo, foto_id: &str) -> CliqueFoto {
    match (pode_editar(info), foto_id.is_empty()) {
        (false, _) => CliqueFoto::Nada,
        (true, true) => CliqueFoto::Seletor,
        (true, false) => CliqueFoto::Menu,
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn nome_vazio_recusado_e_igual_nao_chama_a_rota() {
        assert_eq!(
            conferir_nome("   ", "Teste"),
            Err("O nome do grupo não pode ficar vazio")
        );
        assert_eq!(conferir_nome(" Teste ", "Teste"), Ok(None));
        assert_eq!(
            conferir_nome(" Teste 2 ", "Teste"),
            Ok(Some("Teste 2".into()))
        );
    }

    #[test]
    fn descricao_pode_ficar_vazia() {
        assert_eq!(conferir_descricao("", "Avisos"), Some(String::new()));
        assert_eq!(conferir_descricao("Avisos\n", "Avisos"), None);
        assert_eq!(
            conferir_descricao("Novos avisos", "Avisos"),
            Some("Novos avisos".into())
        );
    }

    #[test]
    fn contador_regressivo_em_caracteres() {
        assert_eq!(
            restantes("Família Lima — Almoço de domingo", LIMITE_NOME),
            68
        );
        assert_eq!(restantes("", LIMITE_NOME), 100);
        assert_eq!(restantes(&"a".repeat(120), LIMITE_NOME), 0);
    }

    #[test]
    fn clique_na_foto_por_permissao_e_foto() {
        let admin = InfoGrupo {
            sou_admin: true,
            ..Default::default()
        };
        let editor = InfoGrupo {
            pode_editar: true,
            ..Default::default()
        };
        assert!(pode_editar(&admin) && pode_editar(&editor));
        assert!(!pode_editar(&InfoGrupo::default()));
        assert_eq!(clique_foto(&admin, "123"), CliqueFoto::Menu);
        assert_eq!(clique_foto(&editor, ""), CliqueFoto::Seletor);
        assert_eq!(clique_foto(&InfoGrupo::default(), "123"), CliqueFoto::Nada);
    }
}

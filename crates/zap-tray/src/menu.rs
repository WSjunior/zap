//! O menu da bandeja do Windows descrito a partir do [`Visual`], puro e testado também no Linux:
//! as linhas na ordem, cada uma com o ID que volta no clique. O menu do Linux é o do `ksni`, em
//! `bandeja.rs`, com os mesmos textos.

use crate::nucleo::{ItemMenu, Visual};

/// Uma linha do menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Linha {
    /// Item de texto; sem `item`, só informa (fica desabilitado).
    Item {
        rotulo: String,
        item: Option<ItemMenu>,
        habilitado: bool,
    },
    /// Item com marca (o modo anônimo).
    Marca {
        rotulo: String,
        item: ItemMenu,
        habilitado: bool,
        marcado: bool,
    },
    Separador,
}

/// O ID da linha de informação, que não dispara nada.
pub(crate) const ID_INFO: &str = "info";

/// As linhas do menu do `visual`. O "Pausar até amanhã" sai do menu durante a pausa: o menu do
/// Windows não esconde item, então a linha some.
pub(crate) fn linhas(visual: &Visual) -> Vec<Linha> {
    let mut linhas = vec![
        acao("Abrir zap", ItemMenu::Abrir),
        Linha::Item {
            rotulo: visual.info.clone(),
            item: None,
            habilitado: false,
        },
        Linha::Separador,
        acao(visual.pausar, ItemMenu::Pausar),
    ];
    if visual.pausar_amanha {
        linhas.push(acao("Pausar até amanhã", ItemMenu::PausarAteAmanha));
    }
    linhas.extend([
        Linha::Separador,
        Linha::Marca {
            rotulo: "Modo anônimo (não marcar como lida)".to_owned(),
            item: ItemMenu::Anonimo,
            habilitado: visual.anonimo_habilitado,
            marcado: visual.anonimo_marcado,
        },
        Linha::Separador,
        acao("Sair do ícone", ItemMenu::Sair),
    ]);
    linhas
}

/// O ID do item no menu do Windows.
pub(crate) fn id(item: ItemMenu) -> &'static str {
    match item {
        ItemMenu::Abrir => "abrir",
        ItemMenu::Pausar => "pausar",
        ItemMenu::PausarAteAmanha => "pausar-ate-amanha",
        ItemMenu::Anonimo => "anonimo",
        ItemMenu::Sair => "sair",
    }
}

/// O item do clique pelo ID; a linha de informação e IDs de fora não disparam nada.
pub(crate) fn item_do_id(id_clicado: &str) -> Option<ItemMenu> {
    [
        ItemMenu::Abrir,
        ItemMenu::Pausar,
        ItemMenu::PausarAteAmanha,
        ItemMenu::Anonimo,
        ItemMenu::Sair,
    ]
    .into_iter()
    .find(|item| id(*item) == id_clicado)
}

fn acao(rotulo: &str, item: ItemMenu) -> Linha {
    Linha::Item {
        rotulo: rotulo.to_owned(),
        item: Some(item),
        habilitado: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nucleo::{Nucleo, RETOMAR};

    /// O menu em texto, no mesmo formato do teste do menu do `ksni`.
    fn texto(linhas: &[Linha]) -> Vec<String> {
        linhas
            .iter()
            .map(|linha| match linha {
                Linha::Item {
                    rotulo, habilitado, ..
                } => format!("{rotulo}{}", if *habilitado { "" } else { " (off)" }),
                Linha::Marca {
                    rotulo,
                    habilitado,
                    marcado,
                    ..
                } => format!(
                    "[{}] {rotulo}{}",
                    if *marcado { "x" } else { " " },
                    if *habilitado { "" } else { " (off)" }
                ),
                Linha::Separador => "---".to_owned(),
            })
            .collect()
    }

    fn visual() -> Visual {
        Nucleo::new(true, jiff::tz::TimeZone::UTC).visual().clone()
    }

    #[test]
    fn menu_com_os_textos_do_linux() {
        assert_eq!(
            texto(&linhas(&visual())),
            [
                "Abrir zap",
                "Conectando ao zap serve... (off)",
                "---",
                "Pausar notificações por 1 hora",
                "Pausar até amanhã",
                "---",
                "[ ] Modo anônimo (não marcar como lida) (off)",
                "---",
                "Sair do ícone",
            ]
        );
    }

    #[test]
    fn durante_a_pausa_o_pausar_ate_amanha_sai() {
        let mut visual = visual();
        visual.pausar = RETOMAR;
        visual.pausar_amanha = false;
        visual.anonimo_marcado = true;
        visual.anonimo_habilitado = true;
        let menu = texto(&linhas(&visual));
        assert_eq!(menu[3], "Retomar notificações");
        assert_eq!(menu[4], "---");
        assert_eq!(menu[5], "[x] Modo anônimo (não marcar como lida)");
        assert!(!menu.iter().any(|l| l == "Pausar até amanhã"));
    }

    #[test]
    fn cada_id_volta_ao_seu_item() {
        for linha in linhas(&visual()) {
            let item = match linha {
                Linha::Item {
                    item: Some(item), ..
                }
                | Linha::Marca { item, .. } => item,
                Linha::Item { item: None, .. } | Linha::Separador => continue,
            };
            assert_eq!(item_do_id(id(item)), Some(item));
        }
        assert_eq!(item_do_id(ID_INFO), None);
        assert_eq!(item_do_id("outro"), None);
    }
}

//! O ícone na bandeja (StatusNotifierItem, pelo `ksni`) com o menu. Mostra o [`Visual`] do
//! núcleo; cada item do menu e o clique no ícone viram uma [`Entrada::Menu`] para o laço.

use std::sync::mpsc::Sender;

use ksni::menu::{CheckmarkItem, StandardItem};
use ksni::{Icon, MenuItem, ToolTip};

use crate::icones::pixmap;
use crate::nucleo::{Entrada, ItemMenu, Visual};

/// O estado que o `ksni` publica no D-Bus.
pub(crate) struct Bandeja {
    visual: Visual,
    pixmap: Vec<Icon>,
    entradas: Sender<Entrada>,
}

impl Bandeja {
    pub(crate) fn new(visual: Visual, entradas: Sender<Entrada>) -> Self {
        let pixmap = desenhar(&visual);
        Self {
            visual,
            pixmap,
            entradas,
        }
    }

    /// Troca o que o ícone e o menu mostram.
    pub(crate) fn mostrar(&mut self, visual: Visual) {
        if visual.icone != self.visual.icone {
            self.pixmap = desenhar(&visual);
        }
        self.visual = visual;
    }

    fn enviar(&self, item: ItemMenu) {
        // O laço já saiu: o tray está fechando.
        let _ = self.entradas.send(Entrada::Menu(item));
    }
}

impl ksni::Tray for Bandeja {
    fn id(&self) -> String {
        "zap".to_owned()
    }

    fn title(&self) -> String {
        "zap".to_owned()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.pixmap.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.visual.dica.clone(),
            ..ToolTip::default()
        }
    }

    /// O clique no ícone abre a janela.
    fn activate(&mut self, _x: i32, _y: i32) {
        self.enviar(ItemMenu::Abrir);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let visual = &self.visual;
        vec![
            item("Abrir zap", ItemMenu::Abrir),
            StandardItem {
                label: visual.info.clone(),
                enabled: false,
                ..StandardItem::default()
            }
            .into(),
            MenuItem::Separator,
            item(visual.pausar, ItemMenu::Pausar),
            StandardItem {
                label: "Pausar até amanhã".to_owned(),
                visible: visual.pausar_amanha,
                activate: Box::new(|bandeja: &mut Self| {
                    bandeja.enviar(ItemMenu::PausarAteAmanha);
                }),
                ..StandardItem::default()
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: "Modo anônimo (não marcar como lida)".to_owned(),
                enabled: visual.anonimo_habilitado,
                checked: visual.anonimo_marcado,
                activate: Box::new(|bandeja: &mut Self| bandeja.enviar(ItemMenu::Anonimo)),
                ..CheckmarkItem::default()
            }
            .into(),
            MenuItem::Separator,
            item("Sair do ícone", ItemMenu::Sair),
        ]
    }
}

/// Item simples do menu que manda `acao` ao laço.
fn item(rotulo: &str, acao: ItemMenu) -> MenuItem<Bandeja> {
    StandardItem {
        label: rotulo.to_owned(),
        activate: Box::new(move |bandeja: &mut Bandeja| bandeja.enviar(acao)),
        ..StandardItem::default()
    }
    .into()
}

fn desenhar(visual: &Visual) -> Vec<Icon> {
    match pixmap(visual.icone.png()) {
        Ok(icone) => vec![icone],
        Err(erro) => {
            log::warn!("ícone inválido: {erro}");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};

    use ksni::Tray as _;

    use super::*;
    use crate::icones::Icone;
    use crate::nucleo::{Nucleo, RETOMAR};

    fn bandeja() -> (Bandeja, Receiver<Entrada>) {
        let (envio, recebe) = channel();
        (
            Bandeja::new(
                Nucleo::new(true, jiff::tz::TimeZone::UTC).visual().clone(),
                envio,
            ),
            recebe,
        )
    }

    /// O menu em texto: `---` é separador, `[x]`/`[ ]` a marca, `(off)` desabilitado e
    /// `(oculto)` invisível.
    fn texto(menu: &[MenuItem<Bandeja>]) -> Vec<String> {
        menu.iter()
            .map(|item| match item {
                MenuItem::Standard(i) => format!(
                    "{}{}{}",
                    i.label,
                    if i.enabled { "" } else { " (off)" },
                    if i.visible { "" } else { " (oculto)" }
                ),
                MenuItem::Separator => "---".to_owned(),
                MenuItem::Checkmark(i) => format!(
                    "[{}] {}{}",
                    if i.checked { "x" } else { " " },
                    i.label,
                    if i.enabled { "" } else { " (off)" }
                ),
                MenuItem::SubMenu(_) | MenuItem::RadioGroup(_) => "?".to_owned(),
            })
            .collect()
    }

    #[test]
    fn menu_com_os_textos_do_go() {
        let (bandeja, _recebe) = bandeja();
        assert_eq!(
            texto(&bandeja.menu()),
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
        assert_eq!(bandeja.title(), "zap");
        assert_eq!(bandeja.tool_tip().title, "zap: conectando...");
    }

    #[test]
    fn menu_segue_o_visual() {
        let (mut bandeja, _recebe) = bandeja();
        let mut visual = Nucleo::new(true, jiff::tz::TimeZone::UTC).visual().clone();
        visual.icone = Icone::Contador(3);
        visual.info = "3 não lidas em 1 conversa".to_owned();
        visual.pausar = RETOMAR;
        visual.pausar_amanha = false;
        visual.anonimo_marcado = true;
        visual.anonimo_habilitado = true;
        bandeja.mostrar(visual);
        let menu = texto(&bandeja.menu());
        assert_eq!(menu[1], "3 não lidas em 1 conversa (off)");
        assert_eq!(menu[3], "Retomar notificações");
        assert_eq!(menu[4], "Pausar até amanhã (oculto)");
        assert_eq!(menu[6], "[x] Modo anônimo (não marcar como lida)");
        let esperado = pixmap(Icone::Contador(3).png()).expect("pixmap");
        let pixmaps = bandeja.icon_pixmap();
        assert_eq!(pixmaps.len(), 1);
        assert!(pixmaps[0].data == esperado.data, "o pixmap é o do ícone n3");
    }

    #[test]
    fn cada_item_manda_a_sua_acao_ao_laco() {
        let (mut bandeja, recebe) = bandeja();
        for item in bandeja.menu() {
            match item {
                MenuItem::Standard(i) => (i.activate)(&mut bandeja),
                MenuItem::Checkmark(i) => (i.activate)(&mut bandeja),
                MenuItem::Separator | MenuItem::SubMenu(_) | MenuItem::RadioGroup(_) => {}
            }
        }
        bandeja.activate(0, 0);
        let enviados: Vec<_> = recebe
            .try_iter()
            .map(|entrada| match entrada {
                Entrada::Menu(item) => item,
                outra => panic!("entrada inesperada: {outra:?}"),
            })
            .collect();
        assert_eq!(
            enviados,
            [
                ItemMenu::Abrir,
                ItemMenu::Pausar,
                ItemMenu::PausarAteAmanha,
                ItemMenu::Anonimo,
                ItemMenu::Sair,
                ItemMenu::Abrir,
            ]
        );
    }
}

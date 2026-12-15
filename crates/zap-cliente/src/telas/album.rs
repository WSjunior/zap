//! O álbum: as fotos e os vídeos mandados juntos, num balão só.

use gpui::{AnyElement, Context, div, prelude::*, px};

use crate::api::Mensagem;
use crate::app::Zap;
use crate::modelo::album::{ALTURA, CELULAS, celulas};
use crate::modelo::quadro::LADO;
use crate::telas::visual::Moldura;

impl Zap {
    /// O quadro com as células. Sem a marca do álbum, cada foto leva a própria hora.
    pub(super) fn render_album(
        &mut self,
        itens: &[Mensagem],
        hora_em_cada: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let medidas: Vec<(u32, u32)> = itens
            .iter()
            .map(|m| m.midia.as_ref().map_or((0, 0), |d| (d.largura, d.altura)))
            .collect();
        // A última célula também conta entre as que faltam, porque fica coberta.
        let escondidas = (itens.len() > CELULAS).then(|| itens.len() - CELULAS + 1);
        let mut quadro = div().relative().flex_none().w(px(LADO)).h(px(ALTURA));
        for (i, (m, c)) in itens.iter().zip(celulas(&medidas)).enumerate() {
            let restantes = escondidas
                .filter(|_| i + 1 == CELULAS)
                .map(|quantas| (quantas, itens[0].clone()));
            let meta = (hora_em_cada && restantes.is_none()).then(|| self.meta(m, gpui::white()));
            let moldura = Moldura {
                largura: c.largura,
                altura: c.altura,
                sombra: m.texto.is_empty() && restantes.is_none(),
                meta,
                restantes,
            };
            quadro = quadro.child(
                div()
                    .absolute()
                    .left(px(c.x))
                    .top(px(c.y))
                    .child(self.render_na_moldura(m, moldura, cx)),
            );
        }
        quadro.into_any_element()
    }
}

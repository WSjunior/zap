//! Cores e medidas da interface, medidas no WhatsApp Web. Valores que a medição não
//! alcançou num dos temas estão marcados como "não medido" e seguem o tema da mesma família.

use gpui::{Hsla, Pixels, px, rgb, rgba};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Aparencia {
    #[default]
    Claro,
    Escuro,
}

#[derive(Debug, Clone)]
pub(crate) struct Tema {
    pub aparencia: Aparencia,
    pub fundo_navegacao: Hsla,
    pub icone_navegacao: Hsla,
    pub icone_navegacao_ativo: Hsla,
    pub fundo_botao_ativo: Hsla,
    pub fundo_lista: Hsla,
    pub fundo_busca: Hsla,
    pub fundo_item_ativo: Hsla,
    pub fundo_item_hover: Hsla,
    pub texto: Hsla,
    pub texto_secundario: Hsla,
    pub destaque: Hsla,
    pub fundo_selo: Hsla,
    pub texto_selo: Hsla,
    pub fundo_chip: Hsla,
    pub fundo_chip_ativo: Hsla,
    pub texto_chip_ativo: Hsla,
    pub fundo_conversa: Hsla,
    pub fundo_cabecalho: Hsla,
    pub balao_entrada: Hsla,
    pub balao_saida: Hsla,
    pub meta_balao: Hsla,
    pub link: Hsla,
    pub tique_lido: Hsla,
    pub fundo_menu: Hsla,
    pub borda_menu: Hsla,
    pub fundo_menu_hover: Hsla,
    pub fundo_dialogo: Hsla,
    pub sobreposicao: Hsla,
    pub fundo_compositor: Hsla,
    pub divisoria: Hsla,
    /// Borda da caixinha de marcar desmarcada.
    pub borda_caixa: Hsla,
    pub fundo_sistema: Hsla,
    pub fundo_citacao: Hsla,
    pub fundo_visualizador: Hsla,
    pub perigo: Hsla,
    pub autores: [Hsla; 10],
}

/// Medidas (iguais nos dois temas).
pub(crate) mod medida {
    use super::*;

    pub(crate) const NAVEGACAO: Pixels = px(64.);
    pub(crate) const CABECALHO: Pixels = px(64.);
    pub(crate) const CELULA_LISTA: Pixels = px(72.);
    pub(crate) const AVATAR_LISTA: Pixels = px(48.);
    pub(crate) const AVATAR_CABECALHO: Pixels = px(40.);
    pub(crate) const BOTAO: Pixels = px(40.);
    pub(crate) const ICONE: Pixels = px(24.);
    pub(crate) const BALAO_RAIO: Pixels = px(7.5);
    pub(crate) const PAINEL_DIREITO: Pixels = px(420.);
    pub(crate) const DIALOGO: Pixels = px(500.);
    pub(crate) const DIALOGO_AVISO: Pixels = px(400.);
}

/// Tamanhos de fonte em px (1rem = 16 px no WhatsApp Web).
pub(crate) mod fonte {
    use super::*;

    pub(crate) const TITULO_ITEM: Pixels = px(16.);
    pub(crate) const META_ITEM: Pixels = px(12.);
    pub(crate) const PREVIA: Pixels = px(14.);
    pub(crate) const BALAO: Pixels = px(14.2);
    pub(crate) const HORA_BALAO: Pixels = px(12.);
    pub(crate) const AUTOR: Pixels = px(12.8);
    pub(crate) const COMPOSITOR: Pixels = px(15.);
    pub(crate) const MENU: Pixels = px(14.5);
    pub(crate) const TITULO_PAINEL: Pixels = px(16.);
    pub(crate) const TITULO_APP: Pixels = px(22.);
}

fn c(v: u32) -> Hsla {
    rgb(v).into()
}

fn a(v: u32) -> Hsla {
    rgba(v).into()
}

impl Tema {
    pub(crate) fn de(aparencia: Aparencia) -> Self {
        match aparencia {
            Aparencia::Claro => Self::claro(),
            Aparencia::Escuro => Self::escuro(),
        }
    }

    pub(crate) fn escuro() -> Self {
        Self {
            aparencia: Aparencia::Escuro,
            fundo_navegacao: c(0x1d1f1f),
            icone_navegacao: a(0xffffff99),
            icone_navegacao_ativo: c(0xfafafa),
            fundo_botao_ativo: a(0xffffff1a),
            fundo_lista: c(0x161717),
            fundo_busca: a(0xffffff1a),
            fundo_item_ativo: a(0xffffff1a),
            fundo_item_hover: a(0xffffff0f),
            texto: c(0xfafafa),
            texto_secundario: a(0xffffff99),
            destaque: c(0x21c063),
            fundo_selo: c(0x21c063),
            texto_selo: c(0x0a0a0a),
            fundo_chip: a(0xffffff1a),
            fundo_chip_ativo: c(0x103529),
            texto_chip_ativo: c(0xd9fdd3),
            fundo_conversa: c(0x161717),
            fundo_cabecalho: c(0x161717),
            balao_entrada: c(0x242626),
            balao_saida: c(0x144d37),
            meta_balao: a(0xffffff99),
            link: c(0x21c063),
            tique_lido: c(0x53bdeb),
            fundo_menu: c(0x1d1f1f),
            borda_menu: a(0xffffff1a),
            fundo_menu_hover: a(0xffffff14),
            fundo_dialogo: c(0x1d1f1f),
            sobreposicao: a(0x00000099),
            fundo_compositor: c(0x242626),
            divisoria: a(0xffffff1a),
            borda_caixa: c(0x757778),
            fundo_sistema: c(0x1d1f1f),
            fundo_citacao: a(0x0000002e),
            fundo_visualizador: c(0x161717),
            perigo: c(0xf15c6d),
            autores: [
                c(0xfc9775),
                c(0x53bdeb),
                c(0xa5b337),
                c(0x06cf9c),
                c(0xff72a1),
                c(0xffd279),
                c(0xa791ff),
                c(0x25d366),
                c(0xfa6533),
                c(0xdfa3f0),
            ],
        }
    }

    pub(crate) fn claro() -> Self {
        Self {
            aparencia: Aparencia::Claro,
            fundo_navegacao: c(0xf7f5f3),
            icone_navegacao: a(0x00000099),
            icone_navegacao_ativo: c(0x0a0a0a),
            fundo_botao_ativo: a(0x0000001a),
            fundo_lista: c(0xffffff),
            fundo_busca: a(0xc2bdb826),
            fundo_item_ativo: a(0xc2bdb826),
            fundo_item_hover: a(0xc2bdb81a),
            texto: c(0x0a0a0a),
            texto_secundario: a(0x00000099),
            // Não medido no claro: o verde do selo e da hora com não lidas.
            destaque: c(0x1daa61),
            fundo_selo: c(0x1daa61),
            texto_selo: c(0xffffff),
            fundo_chip: a(0xc2bdb826),
            fundo_chip_ativo: c(0xd9fdd3),
            texto_chip_ativo: c(0x15603e),
            fundo_conversa: c(0xf5f1eb),
            fundo_cabecalho: c(0xffffff),
            balao_entrada: c(0xffffff),
            balao_saida: c(0xd9fdd3),
            meta_balao: a(0x00000099),
            link: c(0x1b8755),
            tique_lido: c(0x027eb5),
            fundo_menu: c(0xffffff),
            borda_menu: a(0x0000001a),
            fundo_menu_hover: a(0x0000000d),
            fundo_dialogo: c(0xffffff),
            sobreposicao: a(0xffffffb3),
            fundo_compositor: c(0xffffff),
            divisoria: a(0x0000001a),
            borda_caixa: c(0x8696a0),
            fundo_sistema: c(0xffffff),
            fundo_citacao: a(0x0000000d),
            fundo_visualizador: c(0xffffff),
            perigo: c(0xd42a3c),
            autores: [
                c(0xc4532d),
                c(0x027eb5),
                c(0x6b7a1a),
                c(0x008069),
                c(0xc22f6b),
                c(0x9b6b00),
                c(0x5e47de),
                c(0x1b8755),
                c(0xc4402b),
                c(0x9c4dba),
            ],
        }
    }

    /// Cor estável do nome de um autor em grupo (lev. §8: paleta por participante).
    pub(crate) fn cor_autor(&self, remetente: &str) -> Hsla {
        let h = remetente
            .bytes()
            .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
        self.autores[(h as usize) % self.autores.len()]
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn cor_do_autor_e_estavel_e_varia() {
        let t = Tema::escuro();
        assert_eq!(
            t.cor_autor("5511@s.whatsapp.net"),
            t.cor_autor("5511@s.whatsapp.net")
        );
        let distintas: std::collections::HashSet<_> = (0..40)
            .map(|i| format!("{i}@s.whatsapp.net"))
            .map(|r| t.autores.iter().position(|c| *c == t.cor_autor(&r)))
            .collect();
        assert!(distintas.len() > 3);
    }

    #[test]
    fn cores_medidas_do_escuro() {
        let t = Tema::escuro();
        assert_eq!(t.balao_saida, Hsla::from(rgb(0x144d37)));
        assert_eq!(t.balao_entrada, Hsla::from(rgb(0x242626)));
    }
}

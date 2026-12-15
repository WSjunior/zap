//! Painel de emojis acima do compositor (lev. §4.6): busca, recentes e categorias.

use emojis::Group;
use gpui::{Context, SharedString, Window, deferred, div, prelude::*, px, uniform_list};

use crate::app::Zap;
use crate::ui::icone::{Icone, icone};

const POR_LINHA: usize = 12;
const LADO: f32 = 44.;
const LARGURA: f32 = 560.;
const ALTURA: f32 = 490.;
/// Do canto esquerdo da conversa ao meio do botão que abre o painel.
const BOTAO: f32 = 84.;

const RECENTES: &str = "Recentes";

/// Linha do painel: título de categoria ou uma fileira de emojis.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LinhaEmoji {
    Titulo(&'static str),
    Fileira(Vec<&'static str>),
}

pub(crate) const CATEGORIAS: [(&[Group], &str, Icone); 8] = [
    (
        &[Group::SmileysAndEmotion, Group::PeopleAndBody],
        "Smileys e pessoas",
        Icone::Humor,
    ),
    (
        &[Group::AnimalsAndNature],
        "Animais e natureza",
        Icone::CategoriaNatureza,
    ),
    (
        &[Group::FoodAndDrink],
        "Comidas e bebidas",
        Icone::CategoriaComida,
    ),
    (
        &[Group::Activities],
        "Atividades",
        Icone::CategoriaAtividade,
    ),
    (
        &[Group::TravelAndPlaces],
        "Viagens e lugares",
        Icone::CategoriaViagem,
    ),
    (&[Group::Objects], "Objetos", Icone::CategoriaObjetos),
    (&[Group::Symbols], "Símbolos", Icone::CategoriaSimbolos),
    (&[Group::Flags], "Bandeiras", Icone::CategoriaBandeiras),
];

/// A categoria da linha que está no topo do painel.
fn categoria_em(linhas: &[LinhaEmoji], topo: usize) -> Option<&'static str> {
    linhas.iter().take(topo + 1).rev().find_map(|l| match l {
        LinhaEmoji::Titulo(titulo) => Some(*titulo),
        LinhaEmoji::Fileira(_) => None,
    })
}

fn fileiras(saida: &mut Vec<LinhaEmoji>, lista: Vec<&'static str>) {
    for pedaco in lista.chunks(POR_LINHA) {
        saida.push(LinhaEmoji::Fileira(pedaco.to_vec()));
    }
}

/// Monta as linhas do painel: com busca, só os resultados; sem, recentes e categorias.
pub(crate) fn linhas(busca: &str, recentes: &[String]) -> Vec<LinhaEmoji> {
    let mut saida = Vec::new();
    let termo = busca.trim().to_lowercase();
    if !termo.is_empty() {
        let achados: Vec<&'static str> = emojis::iter()
            .filter(|e| e.name().contains(&termo) || e.shortcodes().any(|s| s.contains(&termo)))
            .map(|e| e.as_str())
            .collect();
        fileiras(&mut saida, achados);
        return saida;
    }
    let recentes: Vec<&'static str> = recentes
        .iter()
        .filter_map(|r| emojis::get(r))
        .map(|e| e.as_str())
        .collect();
    if !recentes.is_empty() {
        saida.push(LinhaEmoji::Titulo(RECENTES));
        fileiras(&mut saida, recentes);
    }
    for (grupos, titulo, _) in CATEGORIAS {
        saida.push(LinhaEmoji::Titulo(titulo));
        let emojis = grupos.iter().flat_map(|g| g.emojis());
        fileiras(&mut saida, emojis.map(|e| e.as_str()).collect());
    }
    saida
}

impl Zap {
    /// O painel sobre a conversa, centrado no botão que o abre.
    pub(crate) fn render_emoji(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let busca = self.emoji_busca.read(cx).texto().to_owned();
        let todas = linhas(&busca, &self.config.emojis_recentes);
        let n = todas.len();
        let vazio = n == 0;
        let rolado: f32 = self.emoji_rolagem.0.borrow().base_handle.offset().y.into();
        let acesa = if busca.trim().is_empty() {
            categoria_em(&todas, (-rolado / LADO).max(0.) as usize)
        } else {
            None
        };
        let pesquisando = crate::ui::campo::focado(&self.emoji_busca, window, cx);
        let recentes =
            (!self.config.emojis_recentes.is_empty()).then_some((RECENTES, Icone::Relogio));
        let abas = recentes
            .into_iter()
            .chain(CATEGORIAS.iter().map(|(_, titulo, i)| (*titulo, *i)));
        let painel = div()
            .id("painel-emoji")
            .absolute()
            .bottom(gpui::relative(1.))
            .left(px(BOTAO - LARGURA / 2.))
            .w(px(LARGURA))
            .h(px(ALTURA))
            .mb(px(5.))
            .flex()
            .flex_col()
            .rounded(px(16.))
            .overflow_hidden()
            .bg(t.fundo_menu)
            .border_1()
            .border_color(t.borda_menu)
            .shadow_lg()
            .occlude()
            .child(
                div()
                    .h(px(50.))
                    .flex_none()
                    .flex()
                    .justify_around()
                    .children(abas.enumerate().map(|(i, (titulo, ic))| {
                        let ativa = acesa == Some(titulo);
                        div()
                            .id(("categoria", i))
                            .w(px(40.))
                            .h_full()
                            .relative()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icone(
                                ic,
                                px(24.),
                                if ativa { t.texto } else { t.texto_secundario },
                            ))
                            .when(ativa, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .bottom(px(2.))
                                        .w(px(24.))
                                        .h(px(4.))
                                        .rounded_full()
                                        .bg(t.destaque),
                                )
                            })
                            .on_click(cx.listener(move |z, _, _, cx| {
                                z.emoji_busca.update(cx, |c, cx| c.limpar(cx));
                                let ls = linhas("", &z.config.emojis_recentes);
                                if let Some(pos) =
                                    ls.iter().position(|l| *l == LinhaEmoji::Titulo(titulo))
                                {
                                    z.emoji_rolagem
                                        .scroll_to_item_strict(pos, gpui::ScrollStrategy::Top);
                                }
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .mx(px(15.))
                    .mt(px(6.))
                    .mb(px(8.))
                    .h(px(42.))
                    .flex_none()
                    .px(px(16.))
                    .rounded_full()
                    .bg(t.fundo_lista)
                    .border_2()
                    .border_color(if pesquisando { t.destaque } else { t.divisoria })
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(icone(Icone::Pesquisar, px(20.), t.texto_secundario))
                    .child(div().flex_1().child(self.emoji_busca.clone())),
            )
            .when(vazio, |d| {
                d.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(t.texto_secundario)
                        .child("Nenhum emoji encontrado"),
                )
            })
            .when(!vazio, |d| {
                d.child(
                    uniform_list(
                        "emojis",
                        n,
                        cx.processor(move |z, faixa: std::ops::Range<usize>, _, cx| {
                            let t = z.tema.clone();
                            faixa
                                .filter_map(|i| todas.get(i).cloned().map(|l| (i, l)))
                                .map(|(i, l)| match l {
                                    LinhaEmoji::Titulo(s) => div()
                                        .id(("titulo-emoji", i))
                                        .h(px(LADO))
                                        .px(px(17.))
                                        .flex()
                                        .items_end()
                                        .pb(px(10.))
                                        .text_size(px(14.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(t.texto_secundario)
                                        .child(s)
                                        .into_any_element(),
                                    LinhaEmoji::Fileira(es) => div()
                                        .id(("fileira-emoji", i))
                                        .h(px(LADO))
                                        .px(px(12.))
                                        .flex()
                                        .children(es.into_iter().map(|e| {
                                            div()
                                                .id(SharedString::from(format!("emoji-{e}")))
                                                .size(px(LADO))
                                                .rounded(px(8.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(28.))
                                                .cursor_pointer()
                                                .hover(|d| d.bg(t.fundo_item_hover))
                                                .child(e)
                                                .on_click(cx.listener(move |z, _, w, cx| {
                                                    if let Some(m) = z.reagindo.take() {
                                                        z.emoji = false;
                                                        z.reagir(&m, e, cx);
                                                        return;
                                                    }
                                                    z.compositor
                                                        .update(cx, |c, cx| c.inserir(e, cx));
                                                    z.config.usar_emoji(e);
                                                    crate::ui::campo::focar(&z.compositor, w, cx);
                                                    cx.notify();
                                                }))
                                        }))
                                        .into_any_element(),
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.emoji_rolagem)
                    .flex_1(),
                )
            });
        // Por cima da lista de conversas, onde ele passa do canto.
        deferred(painel)
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn recentes_vem_primeiro_e_busca_filtra() {
        let ls = linhas("", &["😂".to_owned()]);
        assert_eq!(ls[0], LinhaEmoji::Titulo("Recentes"));
        assert_eq!(ls[1], LinhaEmoji::Fileira(vec!["😂"]));
        let achados = linhas("pizza", &[]);
        assert!(matches!(&achados[0], LinhaEmoji::Fileira(v) if v.contains(&"🍕")));
        assert!(linhas("xyzsemnada", &[]).is_empty());
    }

    #[test]
    fn categoria_acesa_e_a_da_linha_do_topo() {
        let ls = [
            LinhaEmoji::Titulo("Recentes"),
            LinhaEmoji::Fileira(vec!["😂"]),
            LinhaEmoji::Titulo("Objetos"),
            LinhaEmoji::Fileira(vec!["💡"]),
        ];
        assert_eq!(categoria_em(&ls, 0), Some("Recentes"));
        assert_eq!(categoria_em(&ls, 1), Some("Recentes"));
        assert_eq!(categoria_em(&ls, 3), Some("Objetos"));
        assert_eq!(categoria_em(&ls, 9), Some("Objetos"));
        assert_eq!(categoria_em(&[], 0), None);
    }
}

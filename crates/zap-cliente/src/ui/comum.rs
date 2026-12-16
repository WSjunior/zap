//! Peças pequenas repetidas nas telas: botão de ícone, avatar, chip, rótulo de seção.

use std::sync::Arc;

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, AnyView, App, Context, Div, ElementId, FontWeight,
    Hsla, Image, Pixels, Render, SharedString, Stateful, Transformation, Window, div, img,
    percentage, prelude::*, px, svg,
};

use crate::modelo::lista::iniciais;
use crate::tema::{Tema, medida};
use crate::ui::icone::{Icone, icone};

/// Caixinha de marcar do WhatsApp: quadrado de 18 px com canto de 4, borda cinza; marcada, verde
/// com o tique escuro.
pub(crate) fn caixa_marcar(marcada: bool, t: &Tema) -> Div {
    div()
        .size(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(18.))
                .rounded(px(4.))
                .border(px(1.67))
                .flex()
                .items_center()
                .justify_center()
                .when(marcada, |d| {
                    d.bg(t.destaque).border_color(t.destaque).child(icone(
                        Icone::Confirmar,
                        px(14.),
                        t.fundo_lista,
                    ))
                })
                .when(!marcada, |d| d.border_color(t.borda_caixa)),
        )
}

/// Botão redondo de 40 px com ícone de 24 px (lev. §8 Dimensões).
pub(crate) fn botao_icone(id: impl Into<ElementId>, i: Icone, t: &Tema) -> Stateful<Div> {
    botao_icone_cor(id, i, t.texto_secundario, t)
}

pub(crate) fn botao_icone_cor(
    id: impl Into<ElementId>,
    i: Icone,
    cor: gpui::Hsla,
    t: &Tema,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .size(medida::BOTAO)
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|d| d.bg(t.fundo_item_hover))
        .child(icone(i, medida::ICONE, cor))
}

/// O texto que aparece com o mouse parado sobre um elemento, para o `tooltip` dele.
pub(crate) fn dica(
    texto: impl Into<SharedString>,
    t: &Tema,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (texto, tema) = (texto.into(), t.clone());
    move |_, cx| {
        cx.new(|_| Dica {
            texto: texto.clone(),
            tema: tema.clone(),
        })
        .into()
    }
}

struct Dica {
    texto: SharedString,
    tema: Tema,
}

impl Render for Dica {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = &self.tema;
        div()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(t.fundo_menu)
            .border_1()
            .border_color(t.borda_menu)
            .text_size(px(13.))
            .text_color(t.texto)
            .font(crate::assets::fonte_da_tela())
            .child(self.texto.clone())
    }
}

/// Avatar redondo: foto, iniciais coloridas ou o boneco/ícone de grupo.
pub(crate) fn avatar(
    nome: &str,
    foto: Option<Arc<Image>>,
    tamanho: Pixels,
    grupo: bool,
    t: &Tema,
) -> AnyElement {
    if let Some(foto) = foto {
        return img(foto)
            .size(tamanho)
            .flex_none()
            .rounded_full()
            .into_any_element();
    }
    let ini = iniciais(nome);
    let numero = nome
        .chars()
        .all(|c| c.is_ascii_digit() || " +-()".contains(c));
    let base = div()
        .size(tamanho)
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center();
    if grupo || ini.is_empty() || numero {
        let i = if grupo {
            Icone::GrupoCheio
        } else {
            Icone::Contato
        };
        return base
            .bg(t.fundo_chip)
            .child(icone(i, tamanho * 0.55, t.texto_secundario))
            .into_any_element();
    }
    base.bg(t.cor_autor(nome).opacity(0.85))
        .text_color(gpui::white())
        .text_size(tamanho * 0.38)
        .font_weight(FontWeight::MEDIUM)
        .child(SharedString::from(ini))
        .into_any_element()
}

/// Chip de filtro da lista (Tudo, Não lidas...).
pub(crate) fn chip(
    id: impl Into<ElementId>,
    rotulo: impl Into<SharedString>,
    ativo: bool,
    t: &Tema,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .px(px(12.))
        .h(px(32.))
        .flex()
        .items_center()
        .rounded_full()
        .text_size(px(14.))
        .cursor_pointer()
        .border_1()
        .when(ativo, |d| {
            d.bg(t.fundo_chip_ativo)
                .text_color(t.texto_chip_ativo)
                .border_color(t.fundo_chip_ativo)
        })
        .when(!ativo, |d| {
            d.border_color(t.divisoria)
                .text_color(t.texto_secundario)
                .hover(|d| d.bg(t.fundo_item_hover))
        })
        .child(rotulo.into())
}

/// Linha de item de painel/configuração: ícone, título e subtítulo opcional.
pub(crate) fn item_painel(
    id: impl Into<ElementId>,
    i: Option<Icone>,
    titulo: impl Into<SharedString>,
    sub: Option<SharedString>,
    t: &Tema,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .w_full()
        .min_h(px(56.))
        .px(px(20.))
        .py(px(10.))
        .flex()
        .items_center()
        .gap(px(20.))
        .cursor_pointer()
        .hover(|d| d.bg(t.fundo_item_hover))
        .when_some(i, |d, i| {
            d.child(icone(i, medida::ICONE, t.texto_secundario))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().text_color(t.texto).child(titulo.into()))
                .when_some(sub, |d, s| {
                    d.child(div().text_sm().text_color(t.texto_secundario).child(s))
                }),
        )
}

/// Título de seção em verde, como "Membros" e "Conversas" nos painéis.
pub(crate) fn secao(texto: impl Into<SharedString>, t: &Tema) -> Div {
    div()
        .px(px(20.))
        .pt(px(16.))
        .pb(px(8.))
        .text_size(px(14.))
        .text_color(t.destaque)
        .child(texto.into())
}

/// Interruptor (toggle) usado em configurações e diálogos.
pub(crate) fn interruptor(id: impl Into<ElementId>, ligado: bool, t: &Tema) -> Stateful<Div> {
    chave(ligado, t).id(id.into()).cursor_pointer()
}

/// Desenho do interruptor, sem clique.
fn chave(ligado: bool, t: &Tema) -> Div {
    div()
        .w(px(36.))
        .h(px(20.))
        .flex_none()
        .rounded_full()
        .bg(if ligado { t.destaque } else { t.fundo_chip })
        .flex()
        .items_center()
        .when(ligado, |d| d.justify_end())
        .px(px(2.))
        .child(div().size(px(16.)).rounded_full().bg(gpui::white()))
}

/// Botão cheio de salvar de um rodapé; enquanto `salvando`, vira "Salvando…" apagado. O
/// chamador só liga o clique fora do `salvando`.
pub(crate) fn botao_salvar(
    id: impl Into<ElementId>,
    rotulo: &'static str,
    salvando: bool,
    t: &Tema,
) -> Stateful<Div> {
    let rotulo = if salvando { "Salvando…" } else { rotulo };
    botao_texto(id, rotulo, true, false, t).when(salvando, |b| b.opacity(0.45))
}

/// Botão de texto dos diálogos ("Cancelar", "Apagar"): contorno ou cheio.
pub(crate) fn botao_texto(
    id: impl Into<ElementId>,
    rotulo: impl Into<SharedString>,
    cheio: bool,
    perigo: bool,
    t: &Tema,
) -> Stateful<Div> {
    let cor = if perigo { t.perigo } else { t.destaque };
    div()
        .id(id.into())
        .px(px(24.))
        .h(px(40.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(14.))
        .when(cheio, |d| {
            d.bg(cor)
                .text_color(if t.aparencia == crate::tema::Aparencia::Escuro {
                    t.texto_selo
                } else {
                    gpui::white()
                })
                .hover(|d| d.opacity(0.9))
        })
        .when(!cheio, |d| {
            d.border_1()
                .border_color(t.divisoria)
                .text_color(cor)
                .hover(|d| d.bg(t.fundo_item_hover))
        })
        .child(rotulo.into())
}

/// Indicador girando (o `.spin` do mock): trilho claro e um quarto de arco na `cor`, uma volta
/// por segundo.
pub(crate) fn girador(
    id: impl Into<ElementId>,
    tamanho: Pixels,
    cor: Hsla,
    t: &Tema,
) -> AnyElement {
    let trilho = if t.aparencia == crate::tema::Aparencia::Escuro {
        gpui::white().opacity(0.18)
    } else {
        gpui::black().opacity(0.12)
    };
    girador_com_trilho(id, tamanho, cor, trilho)
}

pub(crate) fn girador_com_trilho(
    id: impl Into<ElementId>,
    tamanho: Pixels,
    cor: Hsla,
    trilho: Hsla,
) -> AnyElement {
    div()
        .relative()
        .size(tamanho)
        .flex_none()
        .child(
            svg()
                .path(Icone::GiradorTrilho.caminho())
                .absolute()
                .size(tamanho)
                .text_color(trilho),
        )
        .child(
            svg()
                .path(Icone::GiradorArco.caminho())
                .absolute()
                .size(tamanho)
                .text_color(cor)
                .with_animation(
                    id,
                    Animation::new(Duration::from_secs(1)).repeat(),
                    |s, volta| s.with_transformation(Transformation::rotate(percentage(volta))),
                ),
        )
        .into_any_element()
}

/// O anel do download sobre a mídia, como no WhatsApp Web: sem trilho, uma volta a cada 2 s.
pub(crate) fn girador_de_baixa(id: impl Into<ElementId>, tamanho: Pixels, cor: Hsla) -> AnyElement {
    svg()
        .path(Icone::GiradorBaixa.caminho())
        .size(tamanho)
        .text_color(cor)
        .with_animation(
            id,
            Animation::new(Duration::from_secs(2)).repeat(),
            |s, volta| s.with_transformation(Transformation::rotate(percentage(volta))),
        )
        .into_any_element()
}

/// Cor de um tom das regras da tela.
pub(crate) fn cor_do_tom(tom: crate::modelo::carga::Tom, t: &Tema) -> Hsla {
    use crate::modelo::carga::Tom;
    match tom {
        Tom::Normal => t.texto,
        Tom::Destaque => t.destaque,
        Tom::Secundario => t.texto_secundario,
        Tom::Perigo => t.perigo,
    }
}

/// "Carregando…" centralizado com o indicador girando.
pub(crate) fn carregando(id: impl Into<ElementId>, altura: Pixels, t: &Tema) -> Div {
    div()
        .h(altura)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(12.))
        .text_color(t.texto_secundario)
        .child(girador(id, px(28.), t.destaque, t))
        .child("Carregando…")
}

/// Erro centralizado (ícone, motivo); o botão "Tentar de novo" vai pelo chamador.
pub(crate) fn erro_centro(motivo: impl Into<SharedString>, altura: Pixels, t: &Tema) -> Div {
    div()
        .h(altura)
        .px(px(40.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(12.))
        .text_center()
        .child(icone(Icone::Erro, px(40.), t.perigo))
        .child(div().text_color(t.perigo).child(motivo.into()))
}

/// Linha com título, explicação opcional e interruptor à direita (`.linha-sw` do mock).
pub(crate) fn linha_com_interruptor(
    id: impl Into<ElementId>,
    titulo: impl Into<SharedString>,
    sub: Option<SharedString>,
    ligado: bool,
    t: &Tema,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .px(px(24.))
        .py(px(12.))
        .flex()
        .items_center()
        .gap(px(16.))
        .cursor_pointer()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(titulo.into())
                .when_some(sub, |d, s| {
                    d.child(
                        div()
                            .text_size(px(13.))
                            .text_color(t.texto_secundario)
                            .child(s),
                    )
                }),
        )
        .child(chave(ligado, t))
}

/// Rodapé fixo do painel lateral com os botões à direita (`.rodape-lat`).
pub(crate) fn rodape_lateral(t: &Tema) -> Div {
    div()
        .flex_none()
        .px(px(20.))
        .py(px(12.))
        .border_t_1()
        .border_color(t.divisoria)
        .bg(t.fundo_lista)
        .flex()
        .justify_end()
        .gap(px(12.))
}

/// Campo de uma linha com o sublinhado do mock: verde de 2 px com foco, divisória sem foco.
pub(crate) fn sublinhado(foco: bool, t: &Tema) -> Div {
    div()
        .py(px(6.))
        .text_size(px(16.))
        .when(foco, |d| d.border_b_2().border_color(t.destaque))
        .when(!foco, |d| {
            d.border_b_1().pb(px(7.)).border_color(t.divisoria)
        })
}

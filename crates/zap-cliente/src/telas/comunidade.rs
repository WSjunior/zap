//! Painel flutuante da comunidade: o Avisos e os grupos da comunidade, aberto pelo botão no
//! cabeçalho de um grupo de comunidade ou pelo título da comunidade na aba Comunidades.

use gpui::{
    AnyElement, Context, FontWeight, MouseButton, MouseDownEvent, Pixels, Point, SharedString,
    anchored, deferred, div, prelude::*, px,
};
use jiff::Timestamp;

use crate::api::Conversa;
use crate::app::Zap;
use crate::modelo::carga::Carga;
use crate::modelo::comunidade::{ordenar, previa_linha};
use crate::ui::comum::{avatar, botao_icone, carregando};
use crate::ui::icone::{Icone, icone};

/// Painel aberto.
pub(crate) struct PainelComunidade {
    jid: String,
    nome: String,
    posicao: Point<Pixels>,
    carga: Carga<Vec<Conversa>>,
}

impl Zap {
    /// Abre o painel junto do clique e lê `GET /api/comunidades/{jid}`.
    pub(crate) fn abrir_comunidade(
        &mut self,
        jid: String,
        nome: String,
        posicao: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.comunidade = Some(PainelComunidade {
            jid: jid.clone(),
            nome,
            posicao,
            carga: Carga::Carregando,
        });
        cx.notify();
        let consulta = jid.clone();
        self.chamar(
            cx,
            move |s| crate::rotas::comunidade(s, &consulta),
            move |z, r, _| {
                let Some(p) = z.comunidade.as_mut().filter(|p| p.jid == jid) else {
                    return;
                };
                p.carga = match r {
                    Ok(grupos) => Carga::Pronta(ordenar(grupos)),
                    Err(e) => Carga::Falhou(format!("Não foi possível carregar: {e}")),
                };
            },
        );
    }

    /// Botão da comunidade no cabeçalho de um grupo de comunidade (ícone com a seta).
    pub(crate) fn botao_comunidade(&self, c: &Conversa, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.tema;
        let (jid, nome) = (c.comunidade.clone(), c.comunidade_nome.clone());
        div()
            .id("botao-comunidade")
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .pl(px(6.))
            .pr(px(4.))
            .py(px(4.))
            .rounded(px(10.))
            .bg(t.fundo_item_hover)
            .cursor_pointer()
            .child(
                div()
                    .size(px(28.))
                    .rounded(px(10.))
                    .bg(t.fundo_chip)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icone(Icone::Comunidades, px(15.), t.texto_secundario)),
            )
            .child(icone(Icone::Expandir, px(20.), t.texto_secundario))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |z, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    z.abrir_comunidade(jid.clone(), nome.clone(), e.position, cx);
                }),
            )
            .into_any_element()
    }

    pub(crate) fn render_comunidade(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.tema.clone();
        let p = self.comunidade.as_ref()?;
        let (nome, posicao) = (p.nome.clone(), p.posicao);
        let corpo: AnyElement = match &p.carga {
            Carga::Carregando => {
                carregando("comunidade-carregando", px(120.), &t).into_any_element()
            }
            Carga::Falhou(motivo) => div()
                .px(px(16.))
                .py(px(24.))
                .text_color(t.texto_secundario)
                .child(motivo.clone())
                .into_any_element(),
            Carga::Pronta(grupos) => {
                let grupos = grupos.clone();
                let aberta = self
                    .aberta
                    .as_ref()
                    .map(|a| a.jid.clone())
                    .unwrap_or_default();
                let agora = Timestamp::now();
                let mut col = div().flex().flex_col();
                for (i, g) in grupos.into_iter().enumerate() {
                    let foto = self.foto(&g.jid, &g.foto_id, cx);
                    let lider: AnyElement = if g.eh_avisos {
                        div()
                            .size(px(40.))
                            .flex_none()
                            .rounded(px(12.))
                            .bg(t.fundo_chip_ativo)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icone(Icone::Megafone, px(24.), t.tique_lido))
                            .into_any_element()
                    } else {
                        avatar(&g.nome, foto, px(40.), true, &t)
                    };
                    let hora = if g.ultima_em > 0 {
                        crate::datas::rotulo_da_lista(g.ultima_em, agora, &self.fuso)
                    } else {
                        String::new()
                    };
                    let jid = g.jid.clone();
                    col = col.child(
                        div()
                            .id(("grupo-comunidade", i))
                            .px(px(12.))
                            .py(px(10.))
                            .rounded(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .cursor_pointer()
                            .when(g.jid == aberta, |d| d.bg(t.fundo_item_ativo))
                            .hover(|d| d.bg(t.fundo_item_hover))
                            .child(lider)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(16.))
                                                    .child(g.nome.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(t.texto_secundario)
                                                    .child(hora),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(14.))
                                            .text_color(t.texto_secundario)
                                            .child(previa_linha(&g)),
                                    ),
                            )
                            .on_click(cx.listener(move |z, _, _, cx| {
                                z.comunidade = None;
                                z.abrir(jid.clone(), cx);
                            })),
                    );
                }
                col.into_any_element()
            }
        };
        let caixa = div()
            .id("painel-comunidade")
            .w(px(420.))
            .rounded(px(16.))
            .bg(t.fundo_menu)
            .border_1()
            .border_color(t.borda_menu)
            .shadow_lg()
            .overflow_hidden()
            .occlude()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(16.))
                    .pt(px(12.))
                    .pb(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(
                        botao_icone("fechar-comunidade", Icone::Fechar, &t).on_click(cx.listener(
                            |z, _, _, cx| {
                                z.comunidade = None;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(SharedString::from(if nome.is_empty() {
                                "Comunidade".to_owned()
                            } else {
                                nome
                            })),
                    ),
            )
            .child(div().px(px(8.)).pb(px(10.)).child(corpo));
        Some(
            div()
                .id("fundo-comunidade")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|z, _, _, cx| {
                        z.comunidade = None;
                        cx.notify();
                    }),
                )
                .child(deferred(
                    anchored()
                        .position(posicao)
                        .snap_to_window_with_margin(px(8.))
                        .child(caixa),
                ))
                .into_any_element(),
        )
    }
}

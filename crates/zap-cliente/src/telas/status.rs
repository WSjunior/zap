//! Status (últimas 24 h dos contatos, `GET /api/status`) com o visualizador em tela cheia, e
//! Canais (`GET /api/canais`).

use gpui::{
    AnyElement, Context, FontWeight, MouseButton, ObjectFit, Window, div, img, prelude::*, px,
};
use jiff::Timestamp;

use crate::app::Zap;
use crate::datas;
use crate::tema::{fonte, medida};
use crate::ui::comum::{avatar, secao};
use crate::ui::icone::{Icone, icone};
use zap_api::{ListaConversas, ListaStatus};

/// Próxima posição do visualizador: avança dentro do contato e passa ao seguinte; `None` fecha.
pub(crate) fn proximo_status(
    tamanhos: &[usize],
    contato: usize,
    item: usize,
) -> Option<(usize, usize)> {
    if item + 1 < *tamanhos.get(contato)? {
        return Some((contato, item + 1));
    }
    (contato + 1..tamanhos.len())
        .find(|&c| tamanhos[c] > 0)
        .map(|c| (c, 0))
}

/// Posição anterior: volta dentro do contato ou ao último do contato anterior.
pub(crate) fn status_anterior(
    tamanhos: &[usize],
    contato: usize,
    item: usize,
) -> Option<(usize, usize)> {
    if item > 0 {
        return Some((contato, item - 1));
    }
    (0..contato.min(tamanhos.len()))
        .rev()
        .find_map(|c| tamanhos.get(c).filter(|&&n| n > 0).map(|n| (c, n - 1)))
}

impl Zap {
    pub(crate) fn carregar_status(&self, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            |s| s.obter::<ListaStatus>("/api/status"),
            |z, r, cx| match r {
                Ok(l) => z.status = l.contatos,
                Err(e) => z.avisar(format!("Não foi possível ler os status: {e}"), cx),
            },
        );
    }

    pub(crate) fn carregar_canais(&self, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            |s| s.obter::<ListaConversas>("/api/canais"),
            |z, r, cx| match r {
                Ok(l) => z.canais = l.conversas,
                Err(e) => z.avisar(format!("Não foi possível ler os canais: {e}"), cx),
            },
        );
    }

    pub(super) fn mover_status(&mut self, frente: bool, cx: &mut Context<Self>) {
        let Some((c, i)) = self.status_visto else {
            return;
        };
        let tamanhos: Vec<usize> = self.status.iter().map(|s| s.mensagens.len()).collect();
        self.status_visto = if frente {
            proximo_status(&tamanhos, c, i)
        } else {
            status_anterior(&tamanhos, c, i).or(Some((c, i)))
        };
        cx.notify();
    }

    pub(crate) fn render_status(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let agora = Timestamp::now();
        let contatos = self.status.clone();
        let mut col = div()
            .id("status")
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if contatos.is_empty() {
            col = col.child(
                div()
                    .p(px(40.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(16.))
                    .text_color(t.texto_secundario)
                    .child(icone(Icone::Status, px(64.), t.texto_secundario))
                    .child(
                        div()
                            .text_center()
                            .child("Nenhuma atualização de status nas últimas 24 horas."),
                    ),
            );
        } else {
            col = col.child(secao("Recentes", &t));
        }
        for (i, s) in contatos.into_iter().enumerate() {
            let foto = self.foto(&s.jid, &s.foto_id, cx);
            col = col.child(
                div()
                    .id(("status-contato", i))
                    .h(px(72.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .cursor_pointer()
                    .hover(|d| d.bg(t.fundo_item_hover))
                    .child(
                        // O anel verde marca status não visto, como no celular.
                        div()
                            .size(px(52.))
                            .flex_none()
                            .rounded_full()
                            .border_2()
                            .border_color(t.destaque)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(avatar(&s.nome, foto, px(44.), false, &t)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(fonte::TITULO_ITEM)
                                    .truncate()
                                    .child(s.nome.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(t.texto_secundario)
                                    .child(datas::dia_e_hora(s.ultima_em, agora, &self.fuso)),
                            ),
                    )
                    .on_click(cx.listener(move |z, _, _, cx| {
                        z.status_visto = Some((i, 0));
                        cx.notify();
                    })),
            );
        }
        cabecalho_secundario("Status", t.clone()).child(col)
    }

    pub(crate) fn render_canais(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let canais = self.canais.clone();
        let mut col = div()
            .id("canais")
            .flex_1()
            .px(px(8.))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if canais.is_empty() {
            col = col.child(
                div()
                    .p(px(40.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(16.))
                    .text_color(t.texto_secundario)
                    .child(icone(Icone::Canais, px(64.), t.texto_secundario))
                    .child(
                        div()
                            .text_center()
                            .child("Os canais que você segue aparecem aqui."),
                    ),
            );
        }
        for c in &canais {
            col = col.child(self.linha_conversa(c, cx));
        }
        cabecalho_secundario("Canais", t).child(col)
    }

    /// Visualizador de status em tela cheia: clique à direita avança, à esquerda volta.
    pub(crate) fn render_visualizador_status(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (c, i) = self.status_visto?;
        let contato = self.status.get(c)?.clone();
        let m = contato.mensagens.get(i)?.clone();
        let t = self.tema.clone();
        let agora = Timestamp::now();
        let janela = window.viewport_size();
        let largura = janela.width;
        let foto = self.foto(&contato.jid, &contato.foto_id, cx);
        let visual = match m.tipo.as_str() {
            "imagem" => self.midia_imagem(&m, cx),
            _ => None,
        };
        let conteudo = match visual {
            _ if m.tipo == "video" => {
                let area = (
                    (f32::from(janela.width) - 160.).max(200.),
                    (f32::from(janela.height) - 190.).max(120.),
                );
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(self.render_video(&m, area, cx))
                    .into_any_element()
            }
            Some(imagem) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(img(imagem).size_full().object_fit(ObjectFit::Contain))
                .into_any_element(),
            None => div()
                .w(px(560.))
                .h_full()
                .bg(t.cor_autor(&contato.nome))
                .flex()
                .items_center()
                .justify_center()
                .p(px(40.))
                .text_size(px(28.))
                .text_center()
                .text_color(gpui::white())
                .child(if m.texto.is_empty() {
                    "Status".to_owned()
                } else {
                    m.texto.clone()
                })
                .into_any_element(),
        };
        let legenda = (visual_tem_legenda(&m.tipo) && !m.texto.is_empty()).then(|| m.texto.clone());
        let total = contato.mensagens.len();
        Some(
            div()
                .id("visualizador-status")
                .absolute()
                .inset_0()
                .bg(gpui::rgb(0x0b0b0b))
                .occlude()
                .flex()
                .flex_col()
                .text_color(gpui::white())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |z, e: &gpui::MouseDownEvent, _, cx| {
                        z.mover_status(e.position.x > largura / 2., cx);
                    }),
                )
                .child(
                    div()
                        .px(px(20.))
                        .pt(px(12.))
                        .flex()
                        .gap(px(4.))
                        .children((0..total).map(|k| {
                            div().flex_1().h(px(3.)).rounded_full().bg(if k <= i {
                                gpui::white()
                            } else {
                                gpui::white().opacity(0.35)
                            })
                        })),
                )
                .child(
                    div()
                        .h(medida::CABECALHO)
                        .px(px(20.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(avatar(&contato.nome, foto, px(40.), false, &t))
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(contato.nome.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .opacity(0.8)
                                        .child(datas::dia_e_hora(m.em, agora, &self.fuso)),
                                ),
                        )
                        .child(
                            div()
                                .id("fechar-status")
                                .size(px(40.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .child(icone(Icone::Fechar, px(24.), gpui::white()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|z, _, _, cx| {
                                        cx.stop_propagation();
                                        z.status_visto = None;
                                        cx.notify();
                                    }),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .justify_center()
                        .py(px(16.))
                        .child(conteudo),
                )
                .when_some(legenda, |d, l| {
                    d.child(
                        div()
                            .pb(px(28.))
                            .px(px(40.))
                            .text_center()
                            .text_size(px(15.))
                            .child(l),
                    )
                })
                .into_any_element(),
        )
    }
}

fn visual_tem_legenda(tipo: &str) -> bool {
    matches!(tipo, "imagem" | "video")
}

fn cabecalho_secundario(titulo: &'static str, t: crate::tema::Tema) -> gpui::Div {
    div().size_full().flex().flex_col().child(
        div()
            .h(medida::CABECALHO)
            .flex_none()
            .px(px(20.))
            .flex()
            .items_center()
            .text_size(fonte::TITULO_APP)
            .font_weight(FontWeight::BOLD)
            .text_color(t.texto)
            .child(titulo),
    )
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn avanca_dentro_do_contato_e_passa_ao_seguinte() {
        let tamanhos = [2, 0, 1];
        assert_eq!(proximo_status(&tamanhos, 0, 0), Some((0, 1)));
        // Pula o contato sem status e chega ao terceiro.
        assert_eq!(proximo_status(&tamanhos, 0, 1), Some((2, 0)));
        // Depois do último, fecha.
        assert_eq!(proximo_status(&tamanhos, 2, 0), None);
    }

    #[test]
    fn volta_ao_ultimo_do_contato_anterior() {
        let tamanhos = [2, 0, 1];
        assert_eq!(status_anterior(&tamanhos, 2, 0), Some((0, 1)));
        assert_eq!(status_anterior(&tamanhos, 0, 1), Some((0, 0)));
        assert_eq!(status_anterior(&tamanhos, 0, 0), None);
        // Lista recarregada menor que a posição aberta: sem pânico.
        assert_eq!(status_anterior(&tamanhos, 9, 0), Some((2, 0)));
    }
}

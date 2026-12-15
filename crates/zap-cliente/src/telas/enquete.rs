//! Enquete no balão e o painel com os votos de cada opção.

use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};

use crate::api::Mensagem;
use crate::app::{Painel, Zap};
use crate::datas;
use crate::modelo::enquete::{Opcao, opcoes};
use crate::tema::fonte;
use crate::ui::comum::avatar;
use crate::ui::icone::{Icone, icone};

const LARGURA: f32 = 322.;
/// Fotos de quem votou mostradas em cada opção.
const FOTOS: usize = 2;

impl Zap {
    pub(super) fn render_enquete(
        &mut self,
        m: &Mensagem,
        meta: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let Some(e) = m.midia.as_ref().and_then(|d| d.enquete.clone()) else {
            return div().child(m.texto.clone()).child(meta).into_any_element();
        };
        let lista = opcoes(&e, &m.votos, &self.estado.eu);
        let sem_votos = lista.iter().all(|o| o.votos.is_empty());
        let mut col = div()
            .w(px(LARGURA))
            .px(px(5.))
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(px(16.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(e.pergunta.clone()),
            )
            .child(
                div()
                    .pt(px(6.))
                    .pb(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(px(12.5))
                    .text_color(t.texto_secundario)
                    .child(icone(Icone::ConfirmarCirculo, px(13.), t.texto_secundario))
                    .when(e.multipla, |d| {
                        d.child(div().ml(px(-9.)).child(icone(
                            Icone::ConfirmarCirculo,
                            px(13.),
                            t.texto_secundario,
                        )))
                    })
                    .child(if e.multipla {
                        "Selecione uma ou mais opções"
                    } else {
                        "Selecione uma opção"
                    }),
            );
        for (i, o) in lista.iter().enumerate() {
            col = col.child(self.render_opcao(m, i, o, cx));
        }
        let mm = m.clone();
        col.child(div().flex().justify_end().child(meta))
            .child(
                div()
                    .id(SharedString::from(format!("votos-{}", m.id)))
                    .mx(px(-12.))
                    .mt(px(8.))
                    .mb(px(-8.))
                    .h(px(40.))
                    .border_t_1()
                    .border_color(t.divisoria)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(fonte::BALAO)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if sem_votos {
                        t.texto_secundario
                    } else {
                        t.link
                    })
                    .child("Mostrar votos")
                    .when(!sem_votos, |d| {
                        d.cursor_pointer().on_click(cx.listener(move |z, _, _, cx| {
                            z.painel = Some(Painel::Votos(Box::new(mm.clone())));
                            cx.notify();
                        }))
                    }),
            )
            .into_any_element()
    }

    fn render_opcao(
        &mut self,
        m: &Mensagem,
        i: usize,
        o: &Opcao,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let fundo = if m.de_mim {
            t.balao_saida
        } else {
            t.balao_entrada
        };
        let fotos: Vec<AnyElement> = o
            .votos
            .iter()
            .take(FOTOS)
            .map(|v| self.foto_de_quem_votou(v, 19., cx))
            .collect();
        let (mm, texto) = (m.clone(), o.texto.clone());
        div()
            .id(SharedString::from(format!("opcao-{}-{i}", m.id)))
            .py(px(8.))
            .flex()
            .items_start()
            .gap(px(10.))
            .cursor_pointer()
            .child(
                div()
                    .size(px(20.))
                    .mt(px(1.))
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(o.minha, |d| {
                        d.bg(t.destaque)
                            .child(icone(Icone::Confirmar, px(15.), fundo))
                    })
                    .when(!o.minha, |d| d.border_2().border_color(t.texto_secundario)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(fonte::BALAO)
                                    .child(o.texto.clone()),
                            )
                            .children(fotos.into_iter().enumerate().map(|(i, f)| {
                                div()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(fundo)
                                    .when(i > 0, |d| d.ml(px(-12.)))
                                    .child(f)
                            }))
                            .child(div().text_size(px(13.)).child(o.votos.len().to_string())),
                    )
                    .child(
                        div()
                            .h(px(8.))
                            .rounded_full()
                            .bg(t.texto.opacity(0.1))
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(t.destaque)
                                    .w(gpui::relative(o.barra)),
                            ),
                    ),
            )
            .on_click(cx.listener(move |z, _, _, cx| z.votar(&mm, &texto, cx)))
            .into_any_element()
    }

    fn foto_de_quem_votou(
        &mut self,
        v: &zap_api::Voto,
        tamanho: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let foto_id = if v.votante == self.estado.eu {
            "eu".to_owned()
        } else {
            self.conversa(&v.votante)
                .map(|c| c.foto_id.clone())
                .unwrap_or_default()
        };
        let foto = self.foto(&v.votante, &foto_id, cx);
        avatar(&v.nome, foto, px(tamanho), false, &t)
    }

    /// "Dados da enquete": cada opção com quem votou e a hora do voto.
    pub(super) fn render_votos(&mut self, m: &Mensagem, cx: &mut Context<Self>) -> AnyElement {
        let t = self.tema.clone();
        // A mensagem da conversa aberta tem os votos que chegaram com o painel aberto.
        let m = self
            .aberta
            .as_ref()
            .and_then(|a| a.indice_de(&m.id).map(|i| a.mensagens[i].clone()))
            .unwrap_or_else(|| m.clone());
        let Some(e) = m.midia.as_ref().and_then(|d| d.enquete.clone()) else {
            return div().into_any_element();
        };
        let agora = jiff::Timestamp::now();
        let eu = self.estado.eu.clone();
        let mut col = div().flex().flex_col().child(
            div()
                .px(px(24.))
                .py(px(18.))
                .text_size(px(17.))
                .font_weight(FontWeight::MEDIUM)
                .child(e.pergunta.clone()),
        );
        for o in opcoes(&e, &m.votos, &eu) {
            let n = o.votos.len();
            col = col.child(
                div()
                    .px(px(24.))
                    .pt(px(16.))
                    .pb(px(6.))
                    .border_t_1()
                    .border_color(t.divisoria)
                    .flex()
                    .justify_between()
                    .child(div().font_weight(FontWeight::MEDIUM).child(o.texto))
                    .child(div().text_color(t.texto_secundario).child(if n == 1 {
                        "1 voto".to_owned()
                    } else {
                        format!("{n} votos")
                    })),
            );
            for v in &o.votos {
                let foto = self.foto_de_quem_votou(v, 40., cx);
                col = col.child(
                    div()
                        .px(px(24.))
                        .py(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(foto)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(if v.votante == eu {
                                    "Você".to_owned()
                                } else {
                                    v.nome.clone()
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(t.texto_secundario)
                                .child(datas::dia_e_hora(v.em, agora, &self.fuso)),
                        ),
                );
            }
        }
        col.into_any_element()
    }
}

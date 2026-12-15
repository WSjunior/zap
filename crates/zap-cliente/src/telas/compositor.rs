//! Rodapé da conversa: resposta, menções, emojis, anexos, campo e gravação de voz (lev. §4).

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};

use crate::app::Zap;
use crate::midia::audio::minutos;
use crate::modelo::formato::realces_ao_vivo;
use crate::modelo::lista::rotulo_tipo;
use crate::tema::fonte;
use crate::ui::campo::Realce;
use crate::ui::comum::{botao_icone, botao_icone_cor};
use crate::ui::icone::{Icone, icone};

/// Formatação ao vivo do compositor (`*negrito*`, `_itálico_`, `~tachado~`, ```mono```).
pub(crate) fn realces(texto: &str) -> Vec<Realce> {
    realces_ao_vivo(texto)
        .into_iter()
        .map(|(faixa, e)| Realce {
            faixa,
            cor: None,
            negrito: e.negrito,
            italico: e.italico,
            tachado: e.tachado,
            mono: e.mono,
        })
        .collect()
}

impl Zap {
    pub(crate) fn render_compositor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let vazio = self.compositor.read(cx).texto().trim().is_empty();
        let gravando = self.audio.gravacao.is_some();
        let so_admins = self
            .conversa_aberta()
            .is_some_and(|c| c.so_admins && !c.sou_admin);
        let saiu = self.conversa_aberta().is_some_and(|c| c.saiu);
        let mut col = div().flex_none().flex().flex_col().relative();
        if saiu || so_admins {
            return col
                .child(
                    div()
                        .h(px(62.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(t.fundo_compositor)
                        .text_color(t.texto_secundario)
                        .child(if saiu {
                            "Você não pode enviar mensagens para este grupo porque não é mais participante."
                        } else {
                            "Somente administradores podem enviar mensagens."
                        }),
                )
                .into_any_element();
        }
        if !self.sugestoes_mencao.is_empty() {
            col = col.child(self.render_sugestoes(cx));
        }
        if self.emoji {
            col = col.child(self.render_emoji(window, cx));
        }
        if let Some(r) = self.resposta.clone() {
            col = col.child(self.render_faixa_resposta(&r, cx));
        }
        let barra = if gravando {
            self.render_gravacao(cx).into_any_element()
        } else {
            div()
                .min_h(px(62.))
                .px(px(16.))
                .py(px(9.))
                .flex()
                .items_end()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_h(px(44.))
                        .rounded(px(24.))
                        .bg(t.fundo_compositor)
                        .px(px(6.))
                        .flex()
                        .items_end()
                        .gap(px(2.))
                        .child(
                            div().py(px(2.)).child(
                                botao_icone_cor(
                                    "anexar",
                                    if self.anexos {
                                        Icone::Fechar
                                    } else {
                                        Icone::Adicionar
                                    },
                                    t.texto,
                                    &t,
                                )
                                .on_click(cx.listener(
                                    |z, _, _, cx| {
                                        z.anexos = !z.anexos;
                                        z.emoji = false;
                                        cx.notify();
                                    },
                                )),
                            ),
                        )
                        .child(
                            div().py(px(2.)).child(
                                botao_icone_cor(
                                    "emoji",
                                    Icone::Emoji,
                                    if self.emoji {
                                        t.destaque
                                    } else {
                                        t.texto_secundario
                                    },
                                    &t,
                                )
                                .on_click(cx.listener(
                                    |z, _, w, cx| {
                                        z.emoji = !z.emoji;
                                        z.reagindo = None;
                                        z.anexos = false;
                                        if z.emoji {
                                            crate::ui::campo::focar(&z.emoji_busca, w, cx);
                                        } else {
                                            crate::ui::campo::focar(&z.compositor, w, cx);
                                        }
                                        cx.notify();
                                    },
                                )),
                            ),
                        )
                        .child(
                            div()
                                .id("campo-mensagem")
                                .flex_1()
                                .min_w_0()
                                .max_h(px(140.))
                                .overflow_y_scroll()
                                .py(px(11.))
                                .px(px(6.))
                                .text_size(fonte::COMPOSITOR)
                                .line_height(px(21.))
                                .child(self.compositor.clone()),
                        ),
                )
                .child(div().py(px(2.)).child(if vazio {
                    botao_icone_cor("gravar", Icone::Microfone, t.texto, &t)
                        .on_click(cx.listener(|z, _, _, cx| z.iniciar_gravacao(cx)))
                } else {
                    div()
                        .id("enviar")
                        .size(px(44.))
                        .rounded_full()
                        .bg(t.destaque)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(icone(Icone::Enviar, px(24.), t.texto_selo))
                        .on_click(cx.listener(|z, _, w, cx| z.enviar_texto(w, cx)))
                }))
                .into_any_element()
        };
        col = col.child(barra);
        if self.anexos {
            col = col.child(self.render_menu_anexos(cx));
        }
        col.into_any_element()
    }

    fn render_faixa_resposta(
        &mut self,
        r: &crate::api::Mensagem,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let cor = if r.de_mim {
            t.destaque
        } else {
            t.cor_autor(&r.remetente)
        };
        let autor = if r.de_mim {
            "Você".to_owned()
        } else {
            r.autor.clone()
        };
        let texto = if r.texto.is_empty() {
            rotulo_tipo(&r.tipo)
                .map(|(_, s)| s.to_owned())
                .unwrap_or_default()
        } else {
            r.texto.clone()
        };
        let mini = if matches!(r.tipo.as_str(), "imagem" | "video") {
            self.miniatura(r, cx)
        } else {
            None
        };
        div()
            .px(px(16.))
            .pt(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .rounded(px(7.5))
                    .overflow_hidden()
                    .bg(t.fundo_compositor)
                    .flex()
                    .child(div().w(px(4.)).flex_none().bg(cor))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(px(10.))
                            .py(px(8.))
                            .child(
                                div()
                                    .text_size(fonte::AUTOR)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(cor)
                                    .child(autor),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(t.texto_secundario)
                                    .child(texto),
                            ),
                    )
                    .when_some(mini, |d, i| {
                        d.child(
                            gpui::img(i)
                                .size(px(58.))
                                .aspect_square()
                                .flex_none()
                                .object_fit(gpui::ObjectFit::Cover),
                        )
                    }),
            )
            .child(
                botao_icone("cancelar-resposta", Icone::Fechar, &t).on_click(cx.listener(
                    |z, _, _, cx| {
                        z.resposta = None;
                        cx.notify();
                    },
                )),
            )
    }

    fn render_sugestoes(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let sugestoes = self.sugestoes_mencao.clone();
        div()
            .mx(px(16.))
            .mb(px(4.))
            .max_h(px(260.))
            .rounded(px(10.))
            .bg(t.fundo_menu)
            .shadow_lg()
            .py(px(6.))
            .flex()
            .flex_col()
            .children(sugestoes.itens.into_iter().enumerate().map(|(i, s)| {
                let (nome, texto) = (s.nome, s.texto);
                div()
                    .id(("mencao", i))
                    .px(px(16.))
                    .py(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .cursor_pointer()
                    .when(i == sugestoes.escolhida, |d| d.bg(t.fundo_menu_hover))
                    .hover(|d| d.bg(t.fundo_menu_hover))
                    .child(crate::ui::comum::avatar(&nome, None, px(32.), false, &t))
                    .child(div().flex_1().child(nome.clone()))
                    .when_some(s.telefone, |d, telefone| {
                        d.child(
                            div()
                                .text_size(px(13.))
                                .text_color(t.texto_secundario)
                                .child(telefone),
                        )
                    })
                    .on_click(cx.listener(move |z, _, w, cx| {
                        z.completar_mencao(&texto, cx);
                        crate::ui::campo::focar(&z.compositor, w, cx);
                    }))
            }))
    }

    fn render_menu_anexos(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let itens: [(&str, Icone, gpui::Hsla, u8); 5] = [
            (
                "Documento",
                Icone::DocumentoCheio,
                gpui::rgb(0x7f66ff).into(),
                0,
            ),
            (
                "Fotos e vídeos",
                Icone::Imagem,
                gpui::rgb(0x007bfc).into(),
                1,
            ),
            ("Áudio", Icone::Fones, gpui::rgb(0xfa6533).into(), 2),
            ("Contato", Icone::Contato, gpui::rgb(0x009de2).into(), 3),
            ("Enquete", Icone::Enquete, gpui::rgb(0xffbc38).into(), 4),
        ];
        div()
            .absolute()
            .bottom(px(66.))
            .left(px(20.))
            .w(px(220.))
            .rounded(px(16.))
            .bg(t.fundo_menu)
            .shadow_lg()
            .p(px(8.))
            .flex()
            .flex_col()
            .children(itens.into_iter().map(|(rotulo, ic, cor, n)| {
                div()
                    .id(SharedString::from(format!("anexo-{n}")))
                    .h(px(44.))
                    .px(px(12.))
                    .rounded(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .cursor_pointer()
                    .hover(|d| d.bg(t.fundo_menu_hover))
                    .child(icone(ic, px(22.), cor))
                    .child(div().text_size(fonte::MENU).child(rotulo))
                    .on_click(cx.listener(move |z, _, w, cx| match n {
                        0 | 2 => z.escolher_arquivos(false, w, cx),
                        1 => z.escolher_arquivos(true, w, cx),
                        3 => z.abrir_contatos(w, cx),
                        _ => z.abrir_enquete(w, cx),
                    }))
            }))
    }

    fn render_gravacao(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let (duracao, pausada, niveis) = match self.audio.gravacao.as_ref() {
            Some(g) => {
                let niveis: Vec<f32> = g
                    .niveis
                    .lock()
                    .map(|n| n.iter().rev().take(40).rev().copied().collect())
                    .unwrap_or_default();
                (g.duracao(), g.pausada_em.is_some(), niveis)
            }
            None => (Default::default(), false, Vec::new()),
        };
        div()
            .h(px(62.))
            .px(px(16.))
            .flex()
            .items_center()
            .justify_end()
            .gap(px(14.))
            .child(
                botao_icone("descartar-gravacao", Icone::Apagar, &t)
                    .on_click(cx.listener(|z, _, _, cx| z.cancelar_gravacao(cx))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().size(px(10.)).rounded_full().bg(if pausada {
                        t.texto_secundario
                    } else {
                        t.perigo
                    }))
                    .child(div().w(px(48.)).child(minutos(duracao))),
            )
            .child(
                div()
                    .w(px(200.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .children(niveis.into_iter().map(|n| {
                        div()
                            .w(px(3.))
                            .h(px(3. + (n.clamp(0., 1.) * 24.)))
                            .rounded_full()
                            .bg(t.texto_secundario)
                    })),
            )
            .child(
                botao_icone(
                    "pausar-gravacao",
                    if pausada {
                        Icone::Microfone
                    } else {
                        Icone::Pausar
                    },
                    &t,
                )
                .on_click(cx.listener(|z, _, _, cx| {
                    if let Some(g) = z.audio.gravacao.as_mut() {
                        g.alternar_pausa();
                    }
                    cx.notify();
                })),
            )
            .child(
                div()
                    .id("enviar-voz")
                    .size(px(44.))
                    .rounded_full()
                    .bg(t.destaque)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icone(Icone::Enviar, px(24.), t.texto_selo))
                    .on_click(cx.listener(|z, _, _, cx| z.concluir_gravacao(cx))),
            )
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn realce_marca_negrito_com_os_asteriscos() {
        let r = realces("oi *tudo* bem");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].faixa, 3..9);
        assert!(r[0].negrito && !r[0].italico);
    }
}

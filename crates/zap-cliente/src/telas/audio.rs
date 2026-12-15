//! Mensagem de voz e arquivo de áudio no balão (lev. §6 Mensagem de voz).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, Bounds, Context, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, SharedString,
    canvas, div, prelude::*, px,
};

use crate::api::Mensagem;
use crate::app::Zap;
use crate::midia::audio::minutos;
use crate::modelo::onda::{barras, fracao_em};
use crate::ui::comum::avatar;
use crate::ui::icone::{Icone, icone};

const LARGURA: f32 = 322.;
const FOTO: f32 = 55.;
const PONTO: f32 = 13.;
/// O ponto e o microfone da mensagem de voz ainda não ouvida.
const NAO_OUVIDA: u32 = 0x09d261;
/// O círculo do arquivo de áudio.
const ARQUIVO: u32 = 0xffb938;
const BARRAS: usize = 47;

impl Zap {
    /// O áudio inteiro, com a `meta` (hora e tiques) na linha da duração. A foto fica do lado de
    /// fora da conversa: à esquerda na enviada, à direita na recebida.
    pub(super) fn render_audio(
        &mut self,
        m: &Mensagem,
        meta: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let midia = m.midia.clone().unwrap_or_default();
        let tocando = self
            .audio
            .tocando
            .as_ref()
            .filter(|r| r.id == m.id && !r.terminou());
        let (fracao, pausada, tempo) = match tocando {
            Some(r) => (
                r.posicao().as_secs_f32() / r.duracao.as_secs_f32().max(0.1),
                r.pausada(),
                r.posicao(),
            ),
            None => (0., true, Duration::from_secs(u64::from(midia.duracao))),
        };
        let fracao = fracao.clamp(0., 1.);
        let aberto = tocando.is_some();
        let mm = m.clone();
        let lado = self.lado_do_audio(m, midia.voz, aberto, cx);
        let onda = self.render_onda(m, &midia, fracao, cx);
        div()
            .w(px(LARGURA))
            .flex()
            .items_center()
            .gap(px(8.))
            .when(m.de_mim, |d| d.flex_row_reverse())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .child(
                        div()
                            .id(SharedString::from(format!("tocar-{}", m.id)))
                            .size(px(34.))
                            .mt(px(3.))
                            .mx(px(6.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|d| d.bg(t.fundo_item_hover))
                            .child(icone(
                                if pausada { Icone::Tocar } else { Icone::Pausar },
                                px(24.),
                                t.texto,
                            ))
                            .on_click(cx.listener(move |z, _, _, cx| z.tocar_audio(&mm, cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(onda)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_size(px(11.))
                                    .text_color(t.meta_balao)
                                    .child(minutos(tempo))
                                    .child(meta),
                            ),
                    ),
            )
            .child(lado)
            .into_any_element()
    }

    /// A foto de quem falou com o microfone no canto; no arquivo de áudio, o círculo com o fone;
    /// tocando, o botão da velocidade.
    fn lado_do_audio(
        &mut self,
        m: &Mensagem,
        voz: bool,
        aberto: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let quadro = div()
            .size(px(FOTO))
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .justify_center();
        if aberto {
            let velocidade = format!("{:.1}×", self.audio.velocidade).replace('.', ",");
            return quadro
                .child(
                    div()
                        .id("velocidade")
                        .w(px(48.))
                        .h(px(19.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(gpui::black().opacity(0.5))
                        .text_color(gpui::white())
                        .text_size(px(13.))
                        .cursor_pointer()
                        .child(velocidade)
                        .on_click(cx.listener(|z, _, _, cx| {
                            z.audio.trocar_velocidade();
                            cx.notify();
                        })),
                )
                .into_any_element();
        }
        if !voz {
            return quadro
                .rounded_full()
                .bg(gpui::rgb(ARQUIVO))
                .child(icone(Icone::Fones, px(24.), gpui::white()))
                .into_any_element();
        }
        let (jid, foto_id) = self.foto_do_autor(m);
        let foto = self.foto(&jid, &foto_id, cx);
        let cor = self.cor_da_voz(m);
        quadro
            .child(avatar(&m.autor, foto, px(FOTO), false, &t))
            .child(
                div()
                    .absolute()
                    .bottom(px(-2.))
                    .when(m.de_mim, |d| d.right(px(-5.)))
                    .when(!m.de_mim, |d| d.left(px(-5.)))
                    .size(px(20.))
                    .rounded_full()
                    .bg(if m.de_mim {
                        t.balao_saida
                    } else {
                        t.balao_entrada
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icone(Icone::MicrofoneCheio, px(16.), cor)),
            )
            .into_any_element()
    }

    /// De quem é a foto do autor e o ID dela.
    pub(super) fn foto_do_autor(&self, m: &Mensagem) -> (String, String) {
        if m.de_mim {
            return (self.estado.eu.clone(), "eu".to_owned());
        }
        let id = self.conversa(&m.remetente).map(|c| c.foto_id.clone());
        (m.remetente.clone(), id.unwrap_or_default())
    }

    /// Verde até ouvir, azul depois.
    fn cor_da_voz(&self, m: &Mensagem) -> gpui::Hsla {
        if m.estado == "tocada" || self.audio.ouvidas.contains(&m.id) {
            self.tema.tique_lido
        } else {
            gpui::rgb(NAO_OUVIDA).into()
        }
    }

    /// A onda da voz, ou a linha do arquivo, com a bolinha no ponto atual; clicar ou arrastar leva a reprodução ao ponto.
    fn render_onda(
        &mut self,
        m: &Mensagem,
        midia: &zap_api::Midia,
        fracao: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let area: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let (medida, no_clique, no_arraste) = (area.clone(), area.clone(), area);
        let ponto_em = |area: &Cell<Bounds<Pixels>>, x: Pixels| {
            let b = area.get();
            fracao_em(x.into(), b.origin.x.into(), b.size.width.into())
        };
        let (mm, id) = (m.clone(), m.id.clone());
        let cor = if midia.voz {
            self.cor_da_voz(m)
        } else {
            t.tique_lido
        };
        let trilho = if midia.voz {
            barras(&midia.forma_onda, BARRAS)
                .into_iter()
                .enumerate()
                .map(|(i, v)| {
                    let passou = (i as f32 + 0.5) / BARRAS as f32 <= fracao;
                    div()
                        .w(px(2.5))
                        .h(px(2.5 + v * 21.5))
                        .rounded_full()
                        .bg(t.texto.opacity(if passou { 0.65 } else { 0.35 }))
                })
                .collect()
        } else {
            vec![
                div()
                    .w_full()
                    .h(px(3.))
                    .rounded_full()
                    .bg(t.texto.opacity(0.18))
                    .child(
                        div()
                            .w(gpui::relative(fracao))
                            .h_full()
                            .rounded_full()
                            .bg(cor),
                    ),
            ]
        };
        div()
            .id(SharedString::from(format!("onda-{}", m.id)))
            .relative()
            .h(px(42.))
            .px(px(PONTO / 2.))
            .cursor_pointer()
            .child(
                div()
                    .size_full()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        canvas(move |b, _, _| medida.set(b), |_, (), _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .children(trilho)
                    .child(
                        div()
                            .absolute()
                            .left(gpui::relative(fracao))
                            .ml(px(-PONTO / 2.))
                            .size(px(PONTO))
                            .rounded_full()
                            .bg(cor),
                    ),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |z, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    z.ir_para_no_audio(&mm, ponto_em(&no_clique, e.position.x), cx);
                }),
            )
            .on_mouse_move(cx.listener(move |z, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left)
                    && z.audio.tocando.as_ref().is_some_and(|r| r.id == id)
                {
                    z.audio.ir_para(ponto_em(&no_arraste, e.position.x));
                    cx.notify();
                }
            }))
            .into_any_element()
    }
}

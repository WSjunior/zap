//! Visualizador de mídia: foto ou vídeo na janela inteira, com as ações no topo e a faixa de
//! miniaturas da conversa embaixo.

use gpui::{
    AnyElement, ClickEvent, Context, MouseButton, MouseDownEvent, ObjectFit, Window, div, img,
    prelude::*, px,
};

use crate::api::Mensagem;
use crate::app::{Visualizador, Zap};
use crate::midia::audio::minutos;
use crate::modelo::visor::faixa;
use crate::tema::fonte;
use crate::ui::comum::{avatar, botao_icone};
use crate::ui::icone::{Icone, icone};

const TOPO: f32 = 60.;
const LEGENDA: f32 = 56.;
const FAIXA: f32 = 98.;
/// Lado da miniatura e o espaço que ela ocupa na faixa.
const MINIATURA: f32 = 78.;
const PASSO: f32 = 84.;
/// Espaço de cada lado para as setas.
const LADO: f32 = 80.;

impl Zap {
    pub(super) fn render_visualizador(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let Some(v) = self.visualizador.as_ref() else {
            return div().into_any_element();
        };
        let (n, atual, zoom, cheia) = (v.itens.len(), v.atual, v.zoom, v.tela_cheia);
        let Some(m) = v.itens.get(atual).cloned() else {
            return div().into_any_element();
        };
        let janela = window.viewport_size();
        let (largura, altura) = (f32::from(janela.width), f32::from(janela.height));
        let video = m.tipo == "video";
        if video && cheia {
            return div()
                .id("visualizador")
                .absolute()
                .inset_0()
                .bg(gpui::black())
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .child(self.render_video(&m, (largura, altura), cx))
                .into_any_element();
        }
        let baixo = if n > 1 { FAIXA } else { 0. };
        let area = (
            (largura - 2. * LADO).max(200.),
            (altura - TOPO - LEGENDA - baixo).max(120.),
        );
        let conteudo = if video {
            self.render_video(&m, area, cx)
        } else {
            let imagem = self.midia_imagem(&m, cx).or_else(|| self.miniatura(&m, cx));
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .when_some(imagem, |d, i| {
                    d.child(
                        img(i)
                            .max_w(px(area.0 * zoom))
                            .max_h(px(area.1 * zoom))
                            .when(zoom > 1., |d| d.w(px(area.0 * zoom)).h(px(area.1 * zoom)))
                            .object_fit(ObjectFit::Contain),
                    )
                })
                .into_any_element()
        };
        let seta = |id: &'static str, i: Icone, passo: isize| {
            div()
                .id(id)
                .absolute()
                .size(px(40.))
                .rounded_full()
                .bg(gpui::rgba(0x0a0a_0a99))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icone(i, px(24.), gpui::white()))
                .on_click(cx.listener(move |z, _, _, cx| z.andar_no_visualizador(passo, cx)))
        };
        let anterior = (atual > 0).then(|| seta("anterior", Icone::ChevronEsquerda, -1));
        let proxima = (atual + 1 < n).then(|| seta("proxima", Icone::ChevronDireita, 1));
        let miniaturas = (n > 1).then(|| self.render_faixa(largura, cx));
        div()
            .id("visualizador")
            .absolute()
            .inset_0()
            .bg(t.fundo_visualizador)
            .flex()
            .flex_col()
            .occlude()
            .child(self.render_topo_do_visualizador(&m, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .child(conteudo)
                    .children(anterior.map(|s| s.left(px(20.))))
                    .children(proxima.map(|s| s.right(px(20.)))),
            )
            .child(
                div()
                    .h(px(LEGENDA))
                    .flex_none()
                    .px(px(LADO))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_center()
                    .text_size(fonte::BALAO)
                    .text_color(t.texto_secundario)
                    .child(div().line_clamp(2).child(m.texto.clone())),
            )
            .children(miniaturas)
            .into_any_element()
    }

    /// De quem é e de quando, à esquerda; as ações, à direita.
    fn render_topo_do_visualizador(&mut self, m: &Mensagem, cx: &mut Context<Self>) -> AnyElement {
        let t = self.tema.clone();
        let autor = if m.de_mim {
            "Você".to_owned()
        } else {
            m.autor.clone()
        };
        let (jid, foto_id) = self.foto_do_autor(m);
        let foto = self.foto(&jid, &foto_id, cx);
        let quando = crate::datas::dia_e_hora(m.em, jiff::Timestamp::now(), &self.fuso);
        let acao =
            |id: &'static str,
             i: Icone,
             fazer: fn(&mut Zap, &Mensagem, &mut Window, &mut Context<Zap>)| {
                let m = m.clone();
                botao_icone(id, i, &t)
                    .on_click(cx.listener(move |z, _: &ClickEvent, w, cx| fazer(z, &m, w, cx)))
            };
        let mr = m.clone();
        let foto_aberta = m.tipo != "video";
        div()
            .h(px(TOPO))
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(avatar(&autor, foto, px(40.), false, &t))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ml(px(5.))
                    .flex()
                    .flex_col()
                    .child(div().truncate().text_color(t.texto).child(autor))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(t.texto_secundario)
                            .child(quando),
                    ),
            )
            .when(foto_aberta, |d| {
                d.child(acao("zoom-menos", Icone::ZoomMenos, |z, _, _, cx| {
                    z.ampliar(1. / 1.25, cx);
                }))
                .child(acao("zoom-mais", Icone::ZoomMais, |z, _, _, cx| {
                    z.ampliar(1.25, cx);
                }))
            })
            .child(acao("ir-para", Icone::Conversas, |z, m, _, cx| {
                z.visualizador = None;
                z.ir_para_mensagem(m.conversa.clone(), m.id.clone(), cx);
            }))
            .child(acao("responder-visual", Icone::Responder, |z, m, w, cx| {
                z.visualizador = None;
                z.responder(m.clone(), w, cx);
            }))
            .child(acao(
                "favoritar-visual",
                if m.favorita {
                    Icone::Estrela
                } else {
                    Icone::EstrelaContorno
                },
                |z, m, _, cx| z.estrelar(m, cx),
            ))
            .child(
                botao_icone("reagir-visual", Icone::Humor, &t).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |z, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        z.abrir_reacoes(&mr, e.position, cx);
                    }),
                ),
            )
            .child(acao(
                "encaminhar-visual",
                Icone::EncaminharMenu,
                |z, m, w, cx| {
                    z.pedir_encaminhar(m.conversa.clone(), vec![m.id.clone()], w, cx);
                },
            ))
            .child(acao("baixar-visual", Icone::Baixar, |z, m, _, cx| {
                z.abrir_midia(m.clone(), true, cx);
            }))
            .child(acao("fechar-visual", Icone::Fechar, |z, _, _, cx| {
                z.visualizador = None;
                cx.notify();
            }))
            .into_any_element()
    }

    /// As miniaturas em volta da que está aberta; o vídeo leva a câmera e a duração.
    fn render_faixa(&mut self, largura: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = self.tema.clone();
        let Some(v) = self.visualizador.as_ref() else {
            return div().into_any_element();
        };
        let atual = v.atual;
        let cabem = ((largura - 2. * LADO) / PASSO) as usize;
        let itens: Vec<(usize, Mensagem)> = faixa(v.itens.len(), atual, cabem)
            .filter_map(|i| v.itens.get(i).cloned().map(|m| (i, m)))
            .collect();
        let itens: Vec<AnyElement> = itens
            .into_iter()
            .map(|(i, m)| {
                // A da foto já baixada é mais nítida que a que vem na mensagem.
                let imagem = self
                    .imagens
                    .get(&format!("midia:{}", crate::app::chave_midia(&m)))
                    .cloned()
                    .flatten()
                    .or_else(|| self.miniatura(&m, cx));
                let duracao = m.midia.as_ref().map_or(0, |d| d.duracao);
                div()
                    .id(("miniatura", i))
                    .relative()
                    .size(px(MINIATURA))
                    .flex_none()
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(t.fundo_citacao)
                    .cursor_pointer()
                    .when(i == atual, |d| {
                        d.border(px(3.)).border_color(t.destaque).p(px(2.))
                    })
                    .when_some(imagem, |d, i| {
                        d.child(
                            img(i)
                                .size_full()
                                .aspect_square()
                                .rounded(px(2.))
                                .object_fit(ObjectFit::Cover),
                        )
                    })
                    .when(m.tipo == "video", |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(px(5.))
                                .left(px(6.))
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .text_size(px(11.))
                                .text_color(gpui::white())
                                .child(icone(Icone::VideoCheio, px(14.), gpui::white()))
                                .child(minutos(std::time::Duration::from_secs(duracao.into()))),
                        )
                    })
                    .on_click(cx.listener(move |z, _, _, cx| {
                        if let Some(v) = z.visualizador.as_mut() {
                            v.mostrar(i);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        div()
            .h(px(FAIXA))
            .flex_none()
            .border_t_1()
            .border_color(t.divisoria)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(PASSO - MINIATURA))
            .overflow_hidden()
            .children(itens)
            .into_any_element()
    }

    fn ampliar(&mut self, vezes: f32, cx: &mut Context<Self>) {
        if let Some(v) = self.visualizador.as_mut() {
            v.zoom = (v.zoom * vezes).clamp(1., 4.);
            cx.notify();
        }
    }

    fn andar_no_visualizador(&mut self, passo: isize, cx: &mut Context<Self>) {
        if let Some(v) = self.visualizador.as_mut()
            && let Some(i) = v.atual.checked_add_signed(passo)
        {
            v.mostrar(i);
            cx.notify();
        }
    }
}

impl Visualizador {
    fn mostrar(&mut self, i: usize) {
        if i < self.itens.len() {
            self.atual = i;
            self.zoom = 1.;
        }
    }
}

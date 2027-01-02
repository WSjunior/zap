//! Visualizador de mídia: foto ou vídeo na janela inteira, com as ações no topo e a faixa de
//! miniaturas da conversa embaixo.

use std::sync::Arc;

use gpui::{
    AnyElement, ClickEvent, Context, Image, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit,
    Pixels, Point, ScrollEvent, Window, div, img, prelude::*, px,
};

use crate::api::Mensagem;
use crate::app::{ItemMenu, Menu, Visualizador, Zap, nome_arquivo};
use crate::midia::audio::minutos;
use crate::modelo::visor::{PASSO_DO_ZOOM, faixa, zoom_da_roda};
use crate::tema::fonte;
use crate::ui::comum::{avatar, botao_icone, botao_icone_cor, dica};
use crate::ui::icone::{Icone, icone};

const TOPO: f32 = 60.;
const LEGENDA: f32 = 56.;
const FAIXA: f32 = 98.;
/// Lado da miniatura e o espaço que ela ocupa na faixa.
const MINIATURA: f32 = 78.;
const PASSO: f32 = 84.;
/// Espaço de cada lado para as setas.
const LADO: f32 = 80.;
/// Foto de perfil ampliada: faixa de cima, folga embaixo e o maior lado (medidos no WhatsApp
/// Web).
const FOTO_TOPO: f32 = 70.;
const FOTO_BAIXO: f32 = 10.;
const FOTO_MAX: f32 = 640.;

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
        let (n, atual, cheia) = (v.itens.len(), v.atual, v.tela_cheia);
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
        let documento = m.tipo == "documento";
        let area = if documento {
            (largura, (altura - TOPO).max(120.))
        } else {
            area
        };
        let conteudo = if video {
            self.render_video(&m, area, cx)
        } else if documento {
            self.render_pdf(&m, area, window, cx)
        } else {
            let imagem = self.midia_imagem(&m, cx).or_else(|| self.miniatura(&m, cx));
            let foto = imagem
                .clone()
                .and_then(|i| i.use_render_image(window, cx))
                .map(|r| r.size(0))
                .map(|s| (i32::from(s.width) as f32, i32::from(s.height) as f32));
            let quadro = self.enquadrar_foto(foto.map(|f| (f, area)));
            let (enquadramento, movendo) = self
                .visualizador
                .as_ref()
                .map_or_else(Default::default, |v| (v.enquadramento, v.arrasto.is_some()));
            let (desvio, movel) = (enquadramento.desvio, enquadramento.zoom > 1.);
            div()
                .id("area-da-foto")
                .when(movel, |d| d.cursor_grab())
                .when(movel && movendo, |d| d.cursor_grabbing())
                .on_scroll(cx.listener(move |z, e: &ScrollEvent, _, cx| {
                    cx.stop_propagation();
                    let linha = px(20.);
                    let linhas = e.delta.pixel_delta(linha).y / linha;
                    let centro = (largura / 2., TOPO + area.1 / 2.);
                    let ponto = (
                        f32::from(e.position.x) - centro.0,
                        f32::from(e.position.y) - centro.1,
                    );
                    z.ampliar(zoom_da_roda(linhas), ponto, cx);
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|z, e: &MouseDownEvent, _, cx| {
                        if let Some(v) = z.visualizador.as_mut() {
                            v.arrasto = Some(e.position);
                            cx.notify();
                        }
                    }),
                )
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .when_some(imagem, |d, i| {
                    d.child(
                        div()
                            .id("imagem-visualizador")
                            .relative()
                            .left(px(desvio.0))
                            .top(px(desvio.1))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(i)
                                    .map(|d| match quadro {
                                        Some((l, a)) => d.w(px(l)).h(px(a)),
                                        None => d.max_w(px(area.0)).max_h(px(area.1)),
                                    })
                                    .object_fit(ObjectFit::Contain),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(|z, e: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let imagem = z.imagem_do_visualizador(cx);
                                    z.menu_da_imagem(imagem, e.position, cx);
                                }),
                            ),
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
                // Apertar a seta não segura a foto que está embaixo.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
            // Na janela inteira: o arrasto continua quando o ponteiro sai de cima da foto.
            .on_mouse_move(cx.listener(|z, e: &MouseMoveEvent, _, cx| z.arrastar_foto(e, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|z, _, _, cx| z.soltar_foto(cx)),
            )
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
            .when(!documento, |d| {
                d.child(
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
            })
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
        let (foto_aberta, documento) = (m.tipo != "video", m.tipo == "documento");
        let quando = if documento {
            format!("{} • {quando}", nome_arquivo(m))
        } else {
            quando
        };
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
                            .truncate()
                            .text_size(px(13.))
                            .text_color(t.texto_secundario)
                            .child(quando),
                    ),
            )
            .when(foto_aberta, |d| {
                d.child(acao("zoom-menos", Icone::ZoomMenos, |z, _, _, cx| {
                    z.ampliar(1. / PASSO_DO_ZOOM, (0., 0.), cx);
                }))
                .child(acao("zoom-mais", Icone::ZoomMais, |z, _, _, cx| {
                    z.ampliar(PASSO_DO_ZOOM, (0., 0.), cx);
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
            .when(foto_aberta && !documento, |d| {
                d.child(acao("copiar-visual", Icone::Copiar, |z, _, _, cx| {
                    let imagem = z.imagem_do_visualizador(cx);
                    z.copiar_imagem(imagem, cx);
                }))
            })
            .when(documento, |d| {
                d.child(
                    acao("abrir-fora", Icone::AbrirFora, |z, m, _, cx| {
                        z.abrir_midia(m.clone(), false, cx);
                    })
                    .tooltip(dica("Abrir em outro programa", &t)),
                )
            })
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

    /// A foto de perfil ampliada, como o "Mostrar foto" do WhatsApp: véu escuro, quem é no alto
    /// e a foto quadrada no meio. Clicar fora da foto fecha.
    pub(super) fn render_foto_ampliada(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let Some(f) = self.foto_ampliada.clone() else {
            return div().into_any_element();
        };
        let foto = self.foto(&f.jid, &f.foto_id, cx);
        let janela = window.viewport_size();
        let lado = (f32::from(janela.height) - FOTO_TOPO - FOTO_BAIXO)
            .min(f32::from(janela.width) - 2. * LADO)
            .clamp(120., FOTO_MAX);
        let fechar = |z: &mut Zap, cx: &mut Context<Zap>| {
            z.foto_ampliada = None;
            cx.notify();
        };
        div()
            .id("foto-ampliada")
            .absolute()
            .inset_0()
            .bg(t.fundo_lista.opacity(0.96))
            .flex()
            .flex_col()
            .occlude()
            .on_click(cx.listener(move |z, _, _, cx| fechar(z, cx)))
            .child(
                div()
                    .h(px(FOTO_TOPO))
                    .flex_none()
                    .pl(px(40.))
                    .pr(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(15.))
                    .child(avatar(&f.nome, foto.clone(), px(40.), f.grupo, &t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(16.))
                            .child(f.nome.clone()),
                    )
                    .child(
                        botao_icone_cor("fechar-foto", Icone::Fechar, t.texto, &t)
                            .on_click(cx.listener(move |z, _, _, cx| fechar(z, cx))),
                    ),
            )
            .child(
                div().flex_1().min_h_0().flex().justify_center().child(
                    div()
                        .id("foto-ampliada-imagem")
                        .size(px(lado))
                        .flex_none()
                        .child(match foto.clone() {
                            Some(i) => img(i)
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .into_any_element(),
                            None => avatar(&f.nome, None, px(lado), f.grupo, &t),
                        })
                        // O clique na foto não fecha; o botão direito oferece copiar.
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |z, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                z.menu_da_imagem(foto.clone(), e.position, cx);
                            }),
                        ),
                ),
            )
            .into_any_element()
    }

    /// A imagem que o Ctrl+C copia: a foto ampliada ou a do visualizador. `None` quando nenhuma
    /// das duas está aberta.
    pub(crate) fn imagem_aberta(&mut self, cx: &mut Context<Self>) -> Option<Option<Arc<Image>>> {
        if let Some(f) = self.foto_ampliada.clone() {
            return Some(self.foto(&f.jid, &f.foto_id, cx));
        }
        let foto = self
            .visualizador
            .as_ref()
            .and_then(|v| v.itens.get(v.atual))
            .is_some_and(|m| !matches!(m.tipo.as_str(), "video" | "documento"));
        foto.then(|| self.imagem_do_visualizador(cx))
    }

    /// A foto aberta no visualizador, já baixada inteira (a miniatura não serve para copiar).
    pub(crate) fn imagem_do_visualizador(&mut self, cx: &mut Context<Self>) -> Option<Arc<Image>> {
        let m = self
            .visualizador
            .as_ref()
            .and_then(|v| v.itens.get(v.atual))
            .cloned()?;
        (m.tipo != "video")
            .then(|| self.midia_imagem(&m, cx))
            .flatten()
    }

    /// O menu do botão direito sobre a foto aberta.
    pub(crate) fn menu_da_imagem(
        &mut self,
        imagem: Option<Arc<Image>>,
        posicao: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.menu = Some(Menu {
            posicao,
            itens: vec![
                ItemMenu::new("Copiar imagem", move |z, _, cx| {
                    z.copiar_imagem(imagem.clone(), cx)
                })
                .icone(Icone::Copiar),
            ],
            reacoes: None,
        });
        cx.notify();
    }

    /// Põe a foto na área de transferência; sem ela baixada, avisa.
    pub(crate) fn copiar_imagem(&mut self, imagem: Option<Arc<Image>>, cx: &mut Context<Self>) {
        let Some(imagem) = imagem else {
            self.avisar("A imagem ainda está carregando", cx);
            return;
        };
        // No Windows o gpui põe a imagem na área de transferência; no Linux ele só põe texto.
        #[cfg(windows)]
        {
            cx.write_to_clipboard(gpui::ClipboardItem::new_image(&imagem));
            self.avisar("Imagem copiada", cx);
        }
        #[cfg(not(windows))]
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move {
                    crate::midia::area::copiar(imagem.format, &imagem.bytes)
                })
                .await;
            this.update(cx, |z, cx| match r {
                Ok(()) => z.avisar("Imagem copiada", cx),
                Err(e) => z.avisar(format!("Não foi possível copiar a imagem: {e}"), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Guarda as medidas deste desenho e devolve o tamanho da foto na tela.
    fn enquadrar_foto(&mut self, medidas: Option<((f32, f32), (f32, f32))>) -> Option<(f32, f32)> {
        let v = self.visualizador.as_mut()?;
        v.medidas = medidas;
        let (foto, area) = medidas?;
        v.enquadramento = v.enquadramento.prender(foto, area);
        Some(v.enquadramento.tamanho(foto, area))
    }

    /// `ponto` é o que fica parado, medido a partir do centro da área da foto.
    fn ampliar(&mut self, vezes: f32, ponto: (f32, f32), cx: &mut Context<Self>) {
        if self.pdf.is_some() {
            self.ampliar_pdf(vezes, ponto, cx);
            return;
        }
        if let Some(v) = self.visualizador.as_mut()
            && let Some((foto, area)) = v.medidas
        {
            v.enquadramento = v.enquadramento.aproximar(vezes, ponto, foto, area);
            cx.notify();
        }
    }

    fn arrastar_foto(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        // O botão solto fora da janela não avisa: o arrasto acaba no primeiro movimento sem ele.
        if !e.dragging() {
            self.soltar_foto(cx);
            return;
        }
        if let Some(v) = self.visualizador.as_mut()
            && let Some(antes) = v.arrasto
        {
            let passo = e.position - antes;
            v.arrasto = Some(e.position);
            if let Some((foto, area)) = v.medidas {
                v.enquadramento =
                    v.enquadramento
                        .mover((f32::from(passo.x), f32::from(passo.y)), foto, area);
            }
            self.arrastar_pdf(passo);
            cx.notify();
        }
    }

    fn soltar_foto(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = self.visualizador.as_mut()
            && v.arrasto.take().is_some()
        {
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
    pub(crate) fn novo(itens: Vec<Mensagem>, atual: usize) -> Self {
        Self {
            itens,
            atual,
            enquadramento: Default::default(),
            medidas: None,
            arrasto: None,
            tela_cheia: false,
        }
    }

    fn mostrar(&mut self, i: usize) {
        if i < self.itens.len() {
            self.atual = i;
            self.enquadramento = Default::default();
            self.medidas = None;
            self.arrasto = None;
        }
    }
}

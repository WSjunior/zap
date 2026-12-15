//! Vídeo tocando na janela: o do visualizador e do status, com controles, e o GIF no balão.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, Bounds, Context, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, Pixels,
    RenderImage, Task, canvas, div, img, prelude::*, px,
};

use crate::api::Mensagem;
use crate::app::{Destino, Zap, chave_midia};
use crate::midia::audio::{proxima_velocidade, rotulo_velocidade};
use crate::midia::video::{Aviso, Modo, Video};
use crate::modelo::baixa::{Baixa, Controle};
use crate::modelo::onda::fracao_em;
use crate::modelo::quadro::voltas_do_gif;
use crate::modelo::visor::caber;
use crate::telas::visual::controle_da_baixa;
use crate::ui::icone::{Icone, icone};

/// Quadros seguidos sem ninguém desenhar o GIF até parar de tocá-lo (rolou para fora da tela ou a
/// janela está escondida). Voltando a aparecer, ele recomeça.
const QUADROS_SEM_DESENHO: u32 = 40;

/// Quanto os controles ficam depois que o mouse para sobre o vídeo.
const CONTROLES: Duration = Duration::from_secs(3);

/// Um vídeo aberto na janela, do pedido do arquivo até o último quadro.
pub(crate) struct Tocador {
    chave: String,
    /// `None` enquanto o arquivo baixa e abre.
    video: Option<Video>,
    imagem: Option<Arc<RenderImage>>,
    tocando: bool,
    terminou: bool,
    sem_desenho: u32,
    /// Quantas vezes o GIF ainda toca antes de parar no botão.
    voltas: u32,
    velocidade: f32,
    /// Os controles só aparecem com o mouse se mexendo sobre o vídeo.
    controles: bool,
    /// Esconde os controles; trocar ou soltar a tarefa cancela a espera anterior.
    esconder: Option<Task<()>>,
}

impl Tocador {
    fn novo(chave: String) -> Self {
        Self {
            chave,
            video: None,
            imagem: None,
            tocando: true,
            terminou: false,
            sem_desenho: 0,
            voltas: 1,
            velocidade: 1.,
            controles: false,
            esconder: None,
        }
    }
}

impl Zap {
    /// Começa a tocar o vídeo (um por vez) ou o GIF da mensagem, baixando antes se preciso.
    pub(crate) fn tocar_video(&mut self, m: &Mensagem, modo: Modo, cx: &mut Context<Self>) {
        let chave = chave_midia(m);
        let mut tocador = Tocador::novo(chave.clone());
        tocador.voltas = voltas_do_gif(m.midia.as_ref().map_or(0, |d| d.duracao));
        match modo {
            Modo::Video => {
                self.audio.parar();
                self.video = Some(tocador);
            }
            Modo::Gif => {
                self.gifs.insert(chave, tocador);
            }
        }
        self.baixar_midia(m.clone(), Destino::Tocar, cx);
    }

    fn tocador(&mut self, chave: &str, modo: Modo) -> Option<&mut Tocador> {
        match modo {
            Modo::Video => self.video.as_mut().filter(|t| t.chave == chave),
            Modo::Gif => self.gifs.get_mut(chave),
        }
    }

    fn largar_tocador(&mut self, chave: &str, modo: Modo) {
        match modo {
            Modo::Video => {
                self.video.take_if(|t| t.chave == chave);
            }
            Modo::Gif => {
                self.gifs.remove(chave);
            }
        }
    }

    /// O download falhou: quem esperava o arquivo some, e a miniatura volta com o estado da baixa.
    pub(crate) fn video_nao_chegou(&mut self, chave: &str) {
        for modo in [Modo::Video, Modo::Gif] {
            if self.tocador(chave, modo).is_some_and(|t| t.video.is_none()) {
                self.largar_tocador(chave, modo);
            }
        }
    }

    /// O arquivo chegou: abre para quem está esperando por ele.
    pub(crate) fn video_chegou(&mut self, chave: &str, dados: Vec<u8>, cx: &mut Context<Self>) {
        let dados: Arc<[u8]> = dados.into();
        for modo in [Modo::Video, Modo::Gif] {
            if self.tocador(chave, modo).is_none_or(|t| t.video.is_some()) {
                continue;
            }
            let (chave, dados) = (chave.to_owned(), dados.clone());
            cx.spawn(async move |this, cx| {
                let aberto = cx
                    .background_spawn(async move { Video::abrir(&dados, modo) })
                    .await;
                this.update(cx, |z, cx| match aberto {
                    Ok(video) => {
                        let mudo = z.mudo;
                        let Some(t) = z.tocador(&chave, modo) else {
                            return;
                        };
                        let avisos = video.avisos();
                        if modo == Modo::Video {
                            video.volume(if mudo { 0. } else { 1. });
                        }
                        video.tocar(t.tocando);
                        t.video = Some(video);
                        acompanhar(chave, modo, avisos, cx);
                    }
                    Err(e) => z.video_falhou(&chave, modo, &e.to_string(), cx),
                })
                .ok();
            })
            .detach();
        }
    }

    /// Clique no vídeo que falhou: pede ao celular o que venceu no servidor e volta a abrir.
    pub(super) fn repetir_video(&mut self, m: &Mensagem, cx: &mut Context<Self>) {
        let gif = m.midia.as_ref().is_some_and(|d| d.gif);
        self.tocar_video(m, if gif { Modo::Gif } else { Modo::Video }, cx);
    }

    fn video_falhou(&mut self, chave: &str, modo: Modo, motivo: &str, cx: &mut Context<Self>) {
        self.largar_tocador(chave, modo);
        // Sem a marca, o GIF tentaria de novo a cada desenho.
        self.baixas
            .insert(chave.to_owned(), Baixa::Falhou(motivo.to_owned()));
        self.avisar(format!("Não foi possível tocar o vídeo: {motivo}"), cx);
    }

    /// Trata um aviso do tocador e devolve o quadro novo, quando houve.
    fn aviso_do_video(
        &mut self,
        chave: &str,
        modo: Modo,
        aviso: Aviso,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let no_status = self.status_visto.is_some();
        let t = self.tocador(chave, modo)?;
        let mut nova = None;
        match aviso {
            Aviso::Quadro => {
                nova = t
                    .video
                    .as_ref()
                    .and_then(Video::quadro)
                    .and_then(|q| q.imagem());
                if nova.is_some() {
                    t.imagem.clone_from(&nova);
                }
                // Parado de volta no primeiro quadro, o GIF só precisa da imagem.
                if modo == Modo::Gif && !t.tocando {
                    t.video = None;
                }
                t.sem_desenho += 1;
                if modo == Modo::Gif && t.sem_desenho > QUADROS_SEM_DESENHO {
                    self.gifs.remove(chave);
                }
            }
            Aviso::Fim if modo == Modo::Gif => {
                t.voltas = t.voltas.saturating_sub(1);
                if t.voltas == 0 {
                    t.tocando = false;
                }
                if let Some(v) = &t.video {
                    v.ir_para(Duration::ZERO);
                    v.tocar(t.tocando);
                }
            }
            // No status, o fim do vídeo leva ao próximo.
            Aviso::Fim if no_status => self.mover_status(true, cx),
            Aviso::Fim => {
                t.tocando = false;
                t.terminou = true;
                if let Some(v) = &t.video {
                    v.tocar(false);
                }
            }
            Aviso::Erro(motivo) => self.video_falhou(chave, modo, &motivo, cx),
        }
        cx.notify();
        nova
    }

    /// O quadro atual do GIF no balão; começa a tocar ao aparecer, menos depois de uma falha.
    pub(super) fn quadro_do_gif(
        &mut self,
        m: &Mensagem,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let chave = chave_midia(m);
        if let Some(t) = self.gifs.get_mut(&chave) {
            t.sem_desenho = 0;
            return t.imagem.clone();
        }
        if !self.baixas.contains_key(&chave) {
            self.tocar_video(m, Modo::Gif, cx);
        }
        None
    }

    /// O GIF já deu as voltas dele e espera o clique.
    pub(super) fn gif_parou(&self, chave: &str) -> bool {
        self.gifs.get(chave).is_some_and(|t| !t.tocando)
    }

    /// Clique no GIF: parado, toca de novo.
    pub(super) fn repetir_gif(&mut self, m: &Mensagem, cx: &mut Context<Self>) {
        let chave = chave_midia(m);
        if !self.gif_parou(&chave) {
            return;
        }
        let parado = self.gifs.remove(&chave).and_then(|t| t.imagem);
        self.repetir_video(m, cx);
        if let Some(t) = self.gifs.get_mut(&chave) {
            t.imagem = parado;
        }
    }

    /// Fecha o vídeo quando nem o visualizador nem o status mostram mais a mensagem dele.
    pub(super) fn recolher_video(&mut self) {
        let Some(chave) = self.video.as_ref().map(|t| t.chave.clone()) else {
            return;
        };
        let no_visualizador = self
            .visualizador
            .as_ref()
            .and_then(|v| v.itens.get(v.atual))
            .is_some_and(|m| chave_midia(m) == chave);
        let no_status = self.status_visto.is_some_and(|(c, i)| {
            self.status
                .get(c)
                .and_then(|c| c.mensagens.get(i))
                .is_some_and(|m| chave_midia(m) == chave)
        });
        if !no_visualizador && !no_status {
            self.video = None;
        }
    }

    pub(crate) fn alternar_video(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.video.as_mut() else {
            return;
        };
        t.tocando = !t.tocando;
        if let Some(v) = &t.video {
            if t.terminou {
                v.ir_para(Duration::ZERO);
            }
            v.tocar(t.tocando);
        }
        t.terminou = false;
        cx.notify();
    }

    fn ir_para_no_video(&mut self, fracao: f32, cx: &mut Context<Self>) {
        if let Some(t) = self.video.as_mut()
            && let Some(v) = &t.video
            && let Some(d) = v.duracao()
        {
            v.ir_para(d.mul_f32(fracao));
            t.terminou = false;
            cx.notify();
        }
    }

    fn alternar_mudo(&mut self, cx: &mut Context<Self>) {
        self.mudo = !self.mudo;
        if let Some(v) = self.video.as_ref().and_then(|t| t.video.as_ref()) {
            v.volume(if self.mudo { 0. } else { 1. });
        }
        cx.notify();
    }

    fn trocar_velocidade_do_video(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.video.as_mut() {
            t.velocidade = proxima_velocidade(t.velocidade);
            if let Some(v) = t.video.as_mut() {
                v.velocidade(t.velocidade.into());
            }
            cx.notify();
        }
    }

    fn mexer_no_video(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.video.as_mut() else {
            return;
        };
        t.esconder = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CONTROLES).await;
            this.update(cx, |z, cx| z.esconder_controles(cx)).ok();
        }));
        if !t.controles {
            t.controles = true;
            cx.notify();
        }
    }

    fn esconder_controles(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.video.as_mut() {
            t.controles = false;
            t.esconder = None;
            cx.notify();
        }
    }

    /// O vídeo da mensagem dentro da `area`, no tamanho dele quando cabe. Ao aparecer começa a
    /// tocar; até o primeiro quadro, a miniatura com o estado do download.
    pub(super) fn render_video(
        &mut self,
        m: &Mensagem,
        area: (f32, f32),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chave = chave_midia(m);
        let aberto = self.video.as_ref().is_some_and(|t| t.chave == chave);
        if !aberto && !self.baixas.contains_key(&chave) {
            self.tocar_video(m, Modo::Video, cx);
        }
        let quadro = self
            .video
            .as_ref()
            .filter(|t| t.chave == chave)
            .and_then(|t| t.imagem.clone());
        let Some(quadro) = quadro else {
            return self.render_espera_do_video(m, area, cx);
        };
        let tamanho = quadro.size(0);
        let cheia = self.visualizador.as_ref().is_some_and(|v| v.tela_cheia);
        let (l, a) = caber(
            (
                i32::from(tamanho.width) as f32,
                i32::from(tamanho.height) as f32,
            ),
            area,
            cheia,
        );
        let controles = self
            .video
            .as_ref()
            .is_some_and(|t| t.controles || t.terminou)
            .then(|| self.render_controles(cx));
        div()
            .id("video")
            .relative()
            .w(px(l))
            .h(px(a))
            .flex_none()
            .child(img(quadro).size_full().object_fit(ObjectFit::Contain))
            .on_mouse_move(cx.listener(|z, _, _, cx| z.mexer_no_video(cx)))
            .on_hover(cx.listener(|z, dentro, _, cx| {
                if !dentro {
                    z.esconder_controles(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|z, _, _, cx| {
                    cx.stop_propagation();
                    z.alternar_video(cx);
                }),
            )
            .children(controles)
            .into_any_element()
    }

    fn render_espera_do_video(
        &mut self,
        m: &Mensagem,
        area: (f32, f32),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let midia = m.midia.clone().unwrap_or_default();
        let (l, a) = caber((midia.largura as f32, midia.altura as f32), area, false);
        let miniatura = self
            .previa_do_video(m, cx)
            .or_else(|| self.miniatura(m, cx));
        let baixa = self.baixas.get(&chave_midia(m)).cloned();
        // Antes do pedido sair e enquanto o arquivo abre, o anel também gira.
        let controle = match &baixa {
            Some(b) => b.controle(),
            None => Some(Controle::Cancelar),
        };
        let mm = m.clone();
        div()
            .id("video-esperando")
            .relative()
            .w(px(l))
            .h(px(a))
            .flex_none()
            .when_some(miniatura, |d, i| {
                d.child(img(i).size_full().object_fit(ObjectFit::Contain))
            })
            .when_some(controle, |d, c| {
                d.child(controle_da_baixa(&m.id, c, midia.tamanho))
            })
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |z, _, _, cx| {
                    cx.stop_propagation();
                    match (&baixa, controle) {
                        (_, Some(Controle::Baixar)) => z.repetir_video(&mm, cx),
                        (_, Some(Controle::Cancelar)) => z.cancelar_baixa(&mm, cx),
                        (Some(Baixa::Perdida), None) => z.avisar_perdida(&mm, cx),
                        _ => {}
                    }
                }),
            )
            .into_any_element()
    }

    /// Tela cheia no canto de cima; embaixo, tocar, o ponto do vídeo, velocidade e som.
    fn render_controles(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(t) = self.video.as_ref() else {
            return div().into_any_element();
        };
        let branco = gpui::white();
        let posicao = t.video.as_ref().map_or(Duration::ZERO, Video::posicao);
        let total = t.video.as_ref().and_then(Video::duracao);
        let fracao = match total {
            Some(total) if !t.terminou => {
                (posicao.as_secs_f32() / total.as_secs_f32().max(0.1)).clamp(0., 1.)
            }
            Some(_) => 1.,
            None => 0.,
        };
        let area: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let (medida, no_clique, no_arraste) = (area.clone(), area.clone(), area);
        let ponto_em = |area: &Cell<Bounds<Pixels>>, x: Pixels| {
            let b = area.get();
            fracao_em(x.into(), b.origin.x.into(), b.size.width.into())
        };
        let botao = |id: &'static str| {
            div()
                .id(id)
                .size(px(40.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .hover(move |d| d.bg(branco.opacity(0.1)))
                // O clique no vídeo, embaixo, pausa.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let progresso = div()
            .id("progresso-video")
            .relative()
            .flex_1()
            .h(px(24.))
            .flex()
            .items_center()
            .cursor_pointer()
            .child(
                canvas(move |b, _, _| medida.set(b), |_, (), _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .w_full()
                    .h(px(3.))
                    .rounded_full()
                    .bg(branco.opacity(0.35))
                    .child(
                        div()
                            .h_full()
                            .w(gpui::relative(fracao))
                            .rounded_full()
                            .bg(branco),
                    ),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |z, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    z.ir_para_no_video(ponto_em(&no_clique, e.position.x), cx);
                }),
            )
            .on_mouse_move(cx.listener(move |z, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    z.ir_para_no_video(ponto_em(&no_arraste, e.position.x), cx);
                }
            }));
        div()
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.3))
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .h(px(48.))
                    .px(px(12.))
                    .pt(px(8.))
                    .when(self.visualizador.is_some(), |d| {
                        d.child(
                            botao("tela-cheia")
                                .child(icone(Icone::TelaCheia, px(24.), branco))
                                .on_click(cx.listener(|z, _, _, cx| {
                                    if let Some(v) = z.visualizador.as_mut() {
                                        v.tela_cheia = !v.tela_cheia;
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .h(px(58.))
                    .px(px(9.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        botao("tocar-video")
                            .child(icone(
                                if t.tocando {
                                    Icone::Pausar
                                } else {
                                    Icone::Tocar
                                },
                                px(24.),
                                branco,
                            ))
                            .on_click(cx.listener(|z, _, _, cx| z.alternar_video(cx))),
                    )
                    .child(progresso)
                    .child(
                        botao("velocidade-video")
                            .w(px(48.))
                            .text_size(px(14.))
                            .text_color(branco)
                            .child(rotulo_velocidade(t.velocidade))
                            .on_click(cx.listener(|z, _, _, cx| z.trocar_velocidade_do_video(cx))),
                    )
                    .child(
                        botao("mudo")
                            .child(icone(
                                if self.mudo { Icone::SemSom } else { Icone::Som },
                                px(24.),
                                branco,
                            ))
                            .on_click(cx.listener(|z, _, _, cx| z.alternar_mudo(cx))),
                    ),
            )
            .into_any_element()
    }
}

/// Leva os avisos do tocador à janela até ele fechar, e tira da memória de vídeo cada quadro que
/// já foi trocado.
fn acompanhar(
    chave: String,
    modo: Modo,
    avisos: async_channel::Receiver<Aviso>,
    cx: &mut Context<Zap>,
) {
    cx.spawn(async move |this, cx| {
        let mut atual: Option<Arc<RenderImage>> = None;
        while let Ok(aviso) = avisos.recv().await {
            let seguiu = this.update(cx, |z, cx| {
                if let Some(nova) = z.aviso_do_video(&chave, modo, aviso, cx)
                    && let Some(velha) = atual.replace(nova)
                {
                    cx.drop_image(velha, None);
                }
            });
            if seguiu.is_err() {
                return;
            }
        }
        if let Some(ultima) = atual {
            this.update(cx, |_, cx| cx.drop_image(ultima, None)).ok();
        }
    })
    .detach();
}

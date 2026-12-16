//! Ligações de voz e de vídeo na janela, como o WhatsApp Web: o painel flutuante da chamada no
//! canto de baixo da lista, os botões de ligar no cabeçalho da conversa, a linha da ligação na
//! conversa e a transcrição por cima dela. A conta de agente não tem painel: mostra só as linhas
//! e a transcrição.
//!
//! As medidas do painel vêm do WhatsApp Web (em px): 120 de altura na voz e 400 no vídeo, o
//! cabeçalho de 72 com a foto de 48 e a barra de 48 com os controles de 32.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, FontWeight, Hsla, ObjectFit, RenderImage, SharedString, Stateful, div,
    img, prelude::*, px, rgb,
};
use jiff::Timestamp;
use serde_json::json;

use zap_api::{EstadoChamada, StatusConexao};

use crate::api::Mensagem;
use crate::app::Zap;
use crate::assets::FONTE_MONO;
use crate::datas;
use crate::midia::chamada::VideoDaChamada;
use crate::midia::video::Aviso;
use crate::modelo::chamada::{self, ChamadaAtual, CorLigacao, Fala, Fase};
use crate::modelo::numero::{SEM_NOME, numero_exibido};
use crate::tema::{Tema, fonte};
use crate::ui::comum::{avatar, botao_icone_cor};
use crate::ui::icone::{Icone, icone};

/// Distância do painel às bordas da lista e ao fundo da janela.
const MARGEM: f32 = 8.;
const ALTURA_VOZ: f32 = 120.;
const ALTURA_VIDEO: f32 = 400.;
/// A barra dos controles, embaixo.
const BARRA: f32 = 48.;
/// O vermelho de desligar e recusar e o verde de aceitar.
const VERMELHO: u32 = 0xea0038;
const VERDE: u32 = 0x1daa61;
/// Fundo do vídeo do outro lado.
const FUNDO_VIDEO: u32 = 0x0a0a0a;

/// A transcrição de uma ligação, aberta por cima da conversa.
pub(crate) struct TelaTranscricao {
    pub id: String,
    /// Com quem foi a ligação.
    pub nome: String,
    /// `None` enquanto carrega.
    pub falas: Option<Vec<Fala>>,
}

/// O vídeo da chamada na janela: a conexão com o serviço (com a câmera) e os quadros que o
/// painel mostra.
pub(crate) struct VideoNaJanela {
    /// A chamada deste vídeo.
    pub id: String,
    /// `None` enquanto conecta.
    pub video: Option<Arc<VideoDaChamada>>,
    /// A câmera está abrindo ou fechando: não pede de novo.
    pub mudando_camera: bool,
    pub previa: Option<Arc<RenderImage>>,
    pub outro: Option<Arc<RenderImage>>,
}

impl Zap {
    /// A chamada que a janela mostra: nenhuma na conta de agente, onde a voz do agente atende.
    pub(crate) fn chamada_na_tela(&self) -> Option<&ChamadaAtual> {
        self.chamada.as_ref().filter(|_| !self.conta_de_agente())
    }

    /// O evento `chamada`.
    pub(crate) fn receber_chamada(&mut self, estado: &EstadoChamada, cx: &mut Context<Self>) {
        self.versao_chamada += 1;
        let antes = self.chamada.as_ref().map(|c| c.id.clone());
        self.chamada = ChamadaAtual::do_estado(estado);
        if self.chamada.as_ref().map(|c| c.id.clone()) != antes {
            // Chamada nova: a câmera volta a abrir ao atender, e o menu fecha.
            self.camera_ao_atender = true;
            self.menu_chamada = false;
        }
        self.acompanhar_relogio(cx);
        self.acertar_video(cx);
    }

    /// A chamada em andamento quando a janela abre ou relê a conta (`GET /status`). Um evento
    /// que chegue antes da resposta vale mais que ela.
    pub(crate) fn carregar_chamada(&self, cx: &mut Context<Self>) {
        let versao = self.versao_chamada;
        self.chamar(
            cx,
            |s| s.obter::<StatusConexao>("/status"),
            move |zap, r, cx| {
                if let Ok(status) = r
                    && zap.versao_chamada == versao
                {
                    zap.chamada = status.chamada.as_ref().and_then(ChamadaAtual::do_estado);
                    zap.acompanhar_relogio(cx);
                    zap.acertar_video(cx);
                }
            },
        );
    }

    /// Redesenha a cada segundo enquanto o relógio da chamada corre.
    fn acompanhar_relogio(&mut self, cx: &mut Context<Self>) {
        let correndo = self.chamada.as_ref().is_some_and(ChamadaAtual::correndo);
        if !correndo {
            self.relogio_chamada = None;
            return;
        }
        if self.relogio_chamada.is_some() {
            return;
        }
        self.relogio_chamada = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
    }

    /// Conecta o vídeo quando a chamada é de vídeo e o solta quando ela deixa de ser (ou acaba);
    /// depois, abre ou fecha a câmera conforme a chamada.
    fn acertar_video(&mut self, cx: &mut Context<Self>) {
        let quer = self
            .chamada_na_tela()
            .filter(|c| c.video)
            .map(|c| c.id.clone());
        let tem = self.video_chamada.as_ref().map(|v| v.id.clone());
        if quer != tem {
            self.soltar_video(cx);
            if let Some(id) = quer {
                self.conectar_video(id, cx);
            }
        }
        self.acertar_camera(cx);
    }

    fn soltar_video(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = self.video_chamada.take() {
            for imagem in [v.previa, v.outro].into_iter().flatten() {
                cx.drop_image(imagem, None);
            }
        }
    }

    fn conectar_video(&mut self, id: String, cx: &mut Context<Self>) {
        self.video_chamada = Some(VideoNaJanela {
            id: id.clone(),
            video: None,
            mudando_camera: false,
            previa: None,
            outro: None,
        });
        let socket = self.sessao.socket().to_path_buf();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move { VideoDaChamada::conectar(socket) })
                .await;
            this.update(cx, |z, cx| {
                let Some(v) = z.video_chamada.as_mut().filter(|v| v.id == id) else {
                    return;
                };
                match r {
                    Ok(video) => {
                        let video = Arc::new(video);
                        acompanhar_video(id.clone(), video.avisos(), cx);
                        v.video = Some(video);
                        z.acertar_camera(cx);
                    }
                    Err(e) => {
                        log::warn!("vídeo da chamada {id} não conectou: {e}");
                        z.video_chamada = None;
                        z.avisar(format!("Não foi possível abrir o vídeo: {e}"), cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Abre a câmera quando a chamada a quer (ligada, ou a prévia da ligação de vídeo que toca)
    /// e fecha quando não.
    fn acertar_camera(&mut self, cx: &mut Context<Self>) {
        let quer = self.chamada_na_tela().is_some_and(|c| {
            c.camera || (c.video && c.fase == Fase::Tocando && self.camera_ao_atender)
        });
        let Some(v) = self.video_chamada.as_mut() else {
            return;
        };
        let Some(video) = v.video.clone() else {
            return;
        };
        if v.mudando_camera || video.camera_ligada() == quer {
            return;
        }
        if !quer {
            video.desligar_camera();
            if let Some(previa) = v.previa.take() {
                cx.drop_image(previa, None);
            }
            cx.notify();
            return;
        }
        v.mudando_camera = true;
        let id = v.id.clone();
        cx.spawn(async move |this, cx| {
            let abrir = Arc::clone(&video);
            let r = cx
                .background_spawn(async move { abrir.ligar_camera() })
                .await;
            this.update(cx, |z, cx| {
                if let Some(v) = z.video_chamada.as_mut().filter(|v| v.id == id) {
                    v.mudando_camera = false;
                }
                if let Err(e) = r {
                    z.avisar(format!("Não foi possível abrir a câmera: {e}"), cx);
                }
                // A chamada pode ter mudado enquanto a câmera abria.
                z.acertar_camera(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Um aviso do vídeo da chamada `id`: troca o quadro mostrado ou solta o vídeo que acabou.
    fn aviso_de_video(&mut self, id: &str, aviso: Aviso, cx: &mut Context<Self>) {
        let Some(v) = self.video_chamada.as_mut().filter(|v| v.id == id) else {
            return;
        };
        match aviso {
            Aviso::Quadro => {
                let Some(video) = v.video.clone() else {
                    return;
                };
                if let Some(nova) = video.previa().and_then(|q| q.imagem())
                    && let Some(velha) = v.previa.replace(nova)
                {
                    cx.drop_image(velha, None);
                }
                if let Some(nova) = video.quadro_do_outro().and_then(|q| q.imagem())
                    && let Some(velha) = v.outro.replace(nova)
                {
                    cx.drop_image(velha, None);
                }
                cx.notify();
            }
            Aviso::Erro(e) => log::warn!("vídeo da chamada {id}: {e}"),
            // A conexão caiu: o vídeo volta no próximo estado da chamada.
            Aviso::Fim => {
                self.soltar_video(cx);
                cx.notify();
            }
        }
    }

    /// O nome da conversa, ou o telefone dela.
    pub(crate) fn nome_da_conversa(&self, jid: &str) -> String {
        let conversa = self.conversa(jid);
        conversa
            .map(|c| c.nome.clone())
            .filter(|n| !n.is_empty())
            .or_else(|| numero_exibido(jid))
            .or_else(|| conversa.and_then(|c| numero_exibido(&c.numero)))
            .unwrap_or_else(|| SEM_NOME.to_owned())
    }

    /// Liga para a conversa direta `jid`, com `video` já com a câmera; o painel aparece com o
    /// evento `chamada`.
    pub(crate) fn ligar_para(&self, jid: String, video: bool, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            move |s| crate::rotas::ligar(s, &jid, video),
            |zap, r, cx| {
                if let Err(e) = r {
                    zap.avisar(format!("Não foi possível ligar: {e}"), cx);
                }
            },
        );
    }

    fn atender_chamada(&self, id: String, cx: &mut Context<Self>) {
        let camera = self
            .chamada_na_tela()
            .is_some_and(|c| c.video && self.camera_ao_atender);
        self.acao(
            "/chamadas/atender".into(),
            json!({ "id": id, "camera": camera }),
            cx,
        );
    }

    fn recusar_chamada(&self, id: String, cx: &mut Context<Self>) {
        self.acao("/chamadas/recusar".into(), json!({ "id": id }), cx);
    }

    fn desligar_chamada(&self, cx: &mut Context<Self>) {
        self.acao("/chamadas/desligar".into(), json!({}), cx);
    }

    fn alternar_mudo_chamada(&self, cx: &mut Context<Self>) {
        let mudo = self.chamada.as_ref().is_some_and(|c| c.mudo);
        self.acao("/chamadas/mudo".into(), json!({ "mudo": !mudo }), cx);
    }

    /// O botão da câmera: na ligação que toca, só decide se atende com ela; depois, liga ou
    /// desliga a câmera na chamada (na de voz, ligar pede ao outro lado para passar a vídeo).
    fn alternar_camera_chamada(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.chamada_na_tela().cloned() else {
            return;
        };
        if c.fase == Fase::Tocando {
            self.camera_ao_atender = !self.camera_ao_atender;
            self.acertar_camera(cx);
            cx.notify();
        } else {
            self.acao(
                "/chamadas/camera".into(),
                json!({ "ligada": !c.camera }),
                cx,
            );
        }
    }

    /// Abre a transcrição da ligação `m` por cima da conversa.
    pub(crate) fn abrir_transcricao(&mut self, m: &Mensagem, cx: &mut Context<Self>) {
        let nome = self.nome_da_conversa(&m.conversa);
        self.transcricao = Some(TelaTranscricao {
            id: m.id.clone(),
            nome: nome.clone(),
            falas: None,
        });
        let (id, inicio) = (m.id.clone(), m.em);
        self.chamar(
            cx,
            {
                let id = id.clone();
                move |s| crate::rotas::transcricao(s, &id)
            },
            move |zap, r, cx| match r {
                Ok(itens) => {
                    let falas = chamada::falas(&itens, inicio, &nome, &zap.fuso);
                    if let Some(tela) = zap.transcricao.as_mut().filter(|t| t.id == id) {
                        tela.falas = Some(falas);
                    }
                }
                Err(e) => {
                    zap.transcricao = None;
                    zap.avisar(format!("Não foi possível abrir a transcrição: {e}"), cx);
                }
            },
        );
    }

    /// Os botões de ligação de vídeo e de voz do cabeçalho, nessa ordem, na conversa direta da
    /// conta de pessoa. Com uma chamada em andamento, ficam apagados.
    pub(crate) fn botoes_ligar(&self, jid: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let direta = jid.ends_with("@s.whatsapp.net") || jid.ends_with("@lid");
        if !direta || self.conta_de_agente() {
            return Vec::new();
        }
        let livre = self.chamada.is_none();
        let t = &self.tema;
        let cor = if livre {
            t.texto
        } else {
            t.texto_secundario.opacity(0.5)
        };
        [
            ("ligar-video", Icone::Video, true),
            ("ligar", Icone::LigacaoContorno, false),
        ]
        .into_iter()
        .map(|(id, i, video)| {
            let jid = jid.to_owned();
            let botao = botao_icone_cor(id, i, cor, t);
            if livre {
                botao
                    .on_click(cx.listener(move |z, _, _, cx| z.ligar_para(jid.clone(), video, cx)))
                    .into_any_element()
            } else {
                botao.cursor_default().into_any_element()
            }
        })
        .collect()
    }

    /// O painel da chamada, flutuando no canto de baixo da lista.
    pub(crate) fn render_painel_chamada(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.chamada_na_tela()?.clone();
        let t = self.tema.clone();
        let nome = self.nome_da_conversa(&c.com);
        let foto_id = self
            .conversa(&c.com)
            .map(|x| x.foto_id.clone())
            .unwrap_or_default();
        let foto = self.foto(&c.com, &foto_id, cx);
        let situacao = c.situacao(Timestamp::now().as_second());
        let largura = self.config.largura_lista - 2. * MARGEM;
        let altura = if c.video { ALTURA_VIDEO } else { ALTURA_VOZ };
        let corpo: AnyElement = if !c.video {
            self.cabecalho_chamada(&c, &nome, foto, &situacao, cx)
        } else {
            let (previa, outro) = self
                .video_chamada
                .as_ref()
                .map(|v| (v.previa.clone(), v.outro.clone()))
                .unwrap_or_default();
            let eu = self.estado.eu.clone();
            let quadros = Quadros {
                previa,
                outro,
                minha_foto: self.foto(&eu, "eu", cx),
            };
            let rosto = Rosto {
                nome: nome.clone(),
                foto: foto.clone(),
                situacao: situacao.clone(),
            };
            match c.fase {
                Fase::Tocando => div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(self.cabecalho_chamada(&c, &nome, foto, &situacao, cx))
                    // A prévia da própria câmera, antes de atender.
                    .child(
                        div()
                            .mx(px(MARGEM))
                            .mt(px(7.))
                            .w(px(largura - 2. * MARGEM))
                            .h(px((largura - 2. * MARGEM) * 9. / 16.))
                            .child(quadro_proprio(
                                &quadros,
                                c.camera_na_janela() && self.camera_ao_atender,
                                &t,
                            )),
                    )
                    .into_any_element(),
                Fase::Chamando => render_ligando_video(&rosto, &quadros, c.camera, &t),
                Fase::EmChamada => self.render_video_conectado(&c, &rosto, &quadros),
            }
        };
        Some(
            div()
                .id("painel-chamada")
                .absolute()
                .left(crate::tema::medida::NAVEGACAO + px(MARGEM))
                .bottom(px(MARGEM))
                .w(px(largura))
                .h(px(altura))
                .flex()
                .flex_col()
                .bg(t.fundo_dialogo)
                .rounded_t(px(16.))
                .rounded_b(px(8.))
                .shadow_lg()
                .occlude()
                .on_hover(cx.listener(|z, dentro: &bool, _, cx| {
                    z.hover_chamada = *dentro;
                    cx.notify();
                }))
                .child(div().flex_1().min_h_0().child(corpo))
                .child(self.barra_chamada(&c, cx))
                .into_any_element(),
        )
    }

    /// Cabeçalho de 72: a foto de 48, o nome, a situação e, à direita, o X da ligação que toca
    /// ou o cadeado da conectada.
    fn cabecalho_chamada(
        &self,
        c: &ChamadaAtual,
        nome: &str,
        foto: Option<Arc<gpui::Image>>,
        situacao: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.tema;
        let direita: Option<AnyElement> = match c.fase {
            Fase::Tocando => {
                let id = c.id.clone();
                Some(
                    botao_32("ignorar-chamada", Icone::Fechar, t.texto, t)
                        .on_click(cx.listener(move |z, _, _, cx| z.recusar_chamada(id.clone(), cx)))
                        .into_any_element(),
                )
            }
            Fase::EmChamada => Some(cadeado(t)),
            Fase::Chamando => None,
        };
        div()
            .h(px(72.))
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .pl(px(16.))
            .pr(px(48.))
            .child(avatar(nome, foto, px(48.), false, t))
            .child(textos_chamada(nome, situacao, c.pedido_de_video, c.correndo(), t).pl(px(16.)))
            .when_some(direita, |d, b| {
                let topo = if c.fase == Fase::Tocando { 8. } else { 16. };
                d.child(div().absolute().top(px(topo)).right(px(topo)).child(b))
            })
            .into_any_element()
    }

    /// A ligação de vídeo conectada: o vídeo do outro lado em toda a área, a prévia própria de
    /// 160x90 no canto e, com o mouse em cima, o nome, o tempo e o cadeado.
    fn render_video_conectado(&self, c: &ChamadaAtual, r: &Rosto, q: &Quadros) -> AnyElement {
        let t = &self.tema;
        let fundo: AnyElement = match q.outro.clone().filter(|_| c.camera_do_outro) {
            Some(quadro) => img(quadro)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            // Sem a câmera do outro lado: a foto dele no meio.
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(avatar(&r.nome, r.foto.clone(), px(88.), false, t))
                .into_any_element(),
        };
        let (prev_w, prev_h) = if c.camera { (160., 90.) } else { (90., 90.) };
        div()
            .size_full()
            .p(px(MARGEM))
            .pb_0()
            .child(
                div()
                    .size_full()
                    .relative()
                    .overflow_hidden()
                    .bg(rgb(FUNDO_VIDEO))
                    .rounded_t(px(16.))
                    .rounded_b(px(8.))
                    .child(fundo)
                    .child(
                        div()
                            .absolute()
                            .right(px(MARGEM))
                            .bottom(px(MARGEM))
                            .w(px(prev_w))
                            .h(px(prev_h))
                            .child(quadro_proprio(q, c.camera, t)),
                    )
                    .when(self.hover_chamada, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(16.))
                                .left_0()
                                .right_0()
                                .flex()
                                .flex_col()
                                .items_center()
                                .child(
                                    div()
                                        .text_size(px(16.))
                                        .line_height(px(24.))
                                        .text_color(gpui::white())
                                        .child(r.nome.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .line_height(px(20.))
                                        .text_color(gpui::white().opacity(0.6))
                                        .when(c.correndo(), |d| d.font_family(FONTE_MONO))
                                        .child(r.situacao.clone()),
                                ),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(16.))
                                .right(px(16.))
                                .child(cadeado(t)),
                        )
                    }),
            )
            .into_any_element()
    }

    /// A barra de 48 embaixo: à esquerda, a câmera e o microfone; à direita, recusar e aceitar
    /// na ligação que toca, ou o menu e desligar.
    fn barra_chamada(&mut self, c: &ChamadaAtual, cx: &mut Context<Self>) -> AnyElement {
        let t = self.tema.clone();
        let tocando = c.fase == Fase::Tocando;
        let camera_ligada = if tocando {
            self.camera_ao_atender
        } else {
            c.camera
        };
        let mut esquerda: Vec<AnyElement> = Vec::new();
        // Na ligação de voz que toca, o WhatsApp mostra só o microfone.
        if !(tocando && !c.video) {
            let (i, rotulo) = if camera_ligada {
                (Icone::VideoCheio, "Desligar câmera")
            } else {
                (Icone::CameraDesligada, "Ligar câmera")
            };
            esquerda.push(
                pilula(
                    "camera-chamada",
                    i,
                    !camera_ligada || c.pedido_de_video,
                    rotulo,
                    &t,
                )
                .on_click(cx.listener(|z, _, _, cx| z.alternar_camera_chamada(cx)))
                .into_any_element(),
            );
        }
        let (i, rotulo) = if c.mudo {
            (Icone::MicrofoneMudo, "Ativar microfone")
        } else {
            (Icone::MicrofoneCheio, "Silenciar microfone")
        };
        esquerda.push(
            pilula("mudo-chamada", i, c.mudo, rotulo, &t)
                .on_click(cx.listener(|z, _, _, cx| z.alternar_mudo_chamada(cx)))
                .into_any_element(),
        );
        let direita: Vec<AnyElement> = if tocando {
            let (recusar, atender) = (c.id.clone(), c.id.clone());
            vec![
                botao_texto("recusar-chamada", Icone::Desligar, "Recusar", VERMELHO)
                    .on_click(
                        cx.listener(move |z, _, _, cx| z.recusar_chamada(recusar.clone(), cx)),
                    )
                    .into_any_element(),
                botao_texto("aceitar-chamada", Icone::Ligacao, "Aceitar", VERDE)
                    .on_click(
                        cx.listener(move |z, _, _, cx| z.atender_chamada(atender.clone(), cx)),
                    )
                    .into_any_element(),
            ]
        } else {
            let com = c.com.clone();
            let menu = self.menu_chamada.then(|| {
                div()
                    .id("menu-chamada")
                    .absolute()
                    .bottom(px(40.))
                    .right_0()
                    .w(px(200.))
                    .py(px(8.))
                    .rounded(px(16.))
                    .bg(t.fundo_menu)
                    .border_1()
                    .border_color(t.borda_menu)
                    .shadow_lg()
                    .occlude()
                    .child(
                        div()
                            .id("chamada-enviar-mensagem")
                            .px(px(16.))
                            .h(px(40.))
                            .flex()
                            .items_center()
                            .text_size(fonte::MENU)
                            .cursor_pointer()
                            .hover(|d| d.bg(t.fundo_menu_hover))
                            .child("Enviar mensagem")
                            .on_click(cx.listener(move |z, _, _, cx| {
                                z.menu_chamada = false;
                                z.abrir(com.clone(), cx);
                            })),
                    )
            });
            vec![
                div()
                    .relative()
                    .child(
                        botao_32("mais-chamada", Icone::MaisOpcoes, t.texto, &t).on_click(
                            cx.listener(|z, _, _, cx| {
                                z.menu_chamada = !z.menu_chamada;
                                cx.notify();
                            }),
                        ),
                    )
                    .children(menu)
                    .into_any_element(),
                div()
                    .id("desligar-chamada")
                    .w(px(64.))
                    .h(px(32.))
                    .rounded_full()
                    .bg(rgb(VERMELHO))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icone(Icone::Desligar, px(20.), gpui::white()))
                    .on_click(cx.listener(|z, _, _, cx| z.desligar_chamada(cx)))
                    .into_any_element(),
            ]
        };
        div()
            .h(px(BARRA))
            .flex_none()
            .px(px(MARGEM))
            .flex()
            .items_center()
            .justify_between()
            .child(div().flex().gap(px(8.)).children(esquerda))
            .child(div().flex().items_center().gap(px(8.)).children(direita))
            .into_any_element()
    }

    /// A linha de uma ligação na conversa, como o balão do WhatsApp Web: o cartão escuro com o
    /// ícone redondo, o tipo e o desfecho, e "Ver transcrição" quando há. A hora fica no canto
    /// de baixo do balão.
    pub(crate) fn render_linha_chamada(
        &mut self,
        m: &Mensagem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let Some(c) = m.chamada.as_ref() else {
            return div().child(m.texto.clone()).into_any_element();
        };
        let linha = chamada::linha(c, m.de_mim, self.conta_de_agente());
        let cor_icone = match linha.cor {
            CorLigacao::Vermelho => t.perigo,
            CorLigacao::Verde | CorLigacao::Cinza => t.texto,
        };
        let simbolo = match (linha.video, m.de_mim) {
            (true, true) => Icone::LigacaoVideoFeita,
            (true, false) => Icone::LigacaoVideoRecebida,
            (false, true) => Icone::LigacaoFeita,
            (false, false) => Icone::LigacaoRecebida,
        };
        let hora = datas::hora(m.em, &self.fuso);
        let mm = m.clone();
        let jid = m.conversa.clone();
        let retornar = linha.cor == CorLigacao::Vermelho && !self.conta_de_agente();
        let video = linha.video;
        div()
            .id(SharedString::from(format!("ligacao-{}", m.id)))
            .w(px(326.))
            .pb(px(20.))
            .relative()
            .child(
                div()
                    .h(px(75.))
                    .px(px(12.))
                    .rounded(px(7.5))
                    .bg(gpui::black().opacity(0.2))
                    .flex()
                    .items_center()
                    .when(retornar, |d| d.cursor_pointer())
                    .child(
                        div()
                            .size(px(40.))
                            .flex_none()
                            .rounded_full()
                            .bg(t.fundo_compositor)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icone(simbolo, px(22.), cor_icone)),
                    )
                    .child(
                        div()
                            .pl(px(12.))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(16.))
                                    .line_height(px(19.))
                                    .when(linha.cor == CorLigacao::Vermelho, |d| {
                                        d.text_color(t.perigo)
                                    })
                                    .child(linha.titulo),
                            )
                            .child(
                                div()
                                    .mt(px(4.))
                                    .truncate()
                                    .text_size(px(14.))
                                    .line_height(px(20.))
                                    .text_color(t.texto_secundario)
                                    .child(linha.detalhe),
                            )
                            .when(linha.transcricao, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("transcricao-{}", m.id)))
                                        .text_size(px(12.))
                                        .text_color(t.destaque)
                                        .cursor_pointer()
                                        .child("Ver transcrição")
                                        .on_click(cx.listener(move |z, _, _, cx| {
                                            z.abrir_transcricao(&mm, cx)
                                        })),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .right(px(2.))
                    .bottom(px(-5.))
                    .text_size(fonte::HORA_BALAO)
                    .line_height(px(16.))
                    .text_color(t.meta_balao)
                    .child(hora),
            )
            .when(retornar, |d| {
                d.on_click(cx.listener(move |z, _, _, cx| {
                    if z.chamada.is_none() {
                        z.ligar_para(jid.clone(), video, cx);
                    }
                }))
            })
            .into_any_element()
    }

    /// A transcrição por cima da conversa, como o visualizador.
    pub(crate) fn render_transcricao(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.tema.clone();
        let Some(tela) = self.transcricao.as_ref() else {
            return div().into_any_element();
        };
        let corpo: AnyElement = match &tela.falas {
            None => aviso("Carregando a transcrição…", &t),
            Some(falas) if falas.is_empty() => aviso("Esta ligação não tem transcrição.", &t),
            Some(falas) => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .children(falas.iter().map(|f| {
                    div()
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(px(8.))
                        .bg(t.fundo_dialogo)
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .text_size(px(13.))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if f.agente {
                                            t.destaque
                                        } else {
                                            t.tique_lido
                                        })
                                        .child(f.quem.clone()),
                                )
                                .child(div().text_color(t.texto_secundario).child("\u{a0}·\u{a0}"))
                                .child(
                                    div()
                                        .text_color(t.texto_secundario)
                                        .font_family(FONTE_MONO)
                                        .child(f.hora.clone()),
                                ),
                        )
                        .child(div().text_size(fonte::BALAO).child(f.texto.clone()))
                }))
                .into_any_element(),
        };
        div()
            .id("transcricao")
            .absolute()
            .inset_0()
            .bg(t.fundo_visualizador)
            .flex()
            .flex_col()
            .occlude()
            .child(
                div()
                    .h(px(60.))
                    .flex_none()
                    .px(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(icone(Icone::Ligacao, px(20.), t.texto_secundario))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("Transcrição da ligação"),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(t.texto_secundario)
                                    .child(tela.nome.clone()),
                            ),
                    )
                    .child(
                        botao_icone_cor("fechar-transcricao", Icone::Fechar, t.texto, &t).on_click(
                            cx.listener(|z, _, _, cx| {
                                z.transcricao = None;
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .id("falas")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(640.))
                            .px(px(20.))
                            .pb(px(24.))
                            .child(corpo),
                    ),
            )
            .into_any_element()
    }
}

/// A ligação de vídeo que sai: a foto e o nome no meio, em cima, e a prévia de 320x180.
fn render_ligando_video(r: &Rosto, q: &Quadros, camera: bool, t: &Tema) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(30.))
        .child(avatar(&r.nome, r.foto.clone(), px(48.), false, t))
        .child(
            div()
                .mt(px(12.))
                .px(px(8.))
                .text_size(px(16.))
                .line_height(px(24.))
                .text_color(t.texto)
                .child(r.nome.clone()),
        )
        .child(
            div()
                .px(px(8.))
                .text_size(px(14.))
                .line_height(px(20.))
                .text_color(t.texto_secundario)
                .child(r.situacao.clone()),
        )
        .child(
            div()
                .mt(px(16.))
                .w(px(320.))
                .h(px(180.))
                .child(quadro_proprio(q, camera, t)),
        )
        .into_any_element()
}

/// Quem está do outro lado, como o painel mostra.
struct Rosto {
    nome: String,
    foto: Option<Arc<gpui::Image>>,
    situacao: String,
}

/// Os quadros do vídeo e a foto desta conta, que fica no lugar da câmera desligada.
struct Quadros {
    previa: Option<Arc<RenderImage>>,
    outro: Option<Arc<RenderImage>>,
    minha_foto: Option<Arc<gpui::Image>>,
}

/// Leva os avisos do vídeo da chamada `id` à janela até a conexão acabar.
fn acompanhar_video(id: String, avisos: async_channel::Receiver<Aviso>, cx: &mut Context<Zap>) {
    cx.spawn(async move |this, cx| {
        while let Ok(aviso) = avisos.recv().await {
            let fim = aviso == Aviso::Fim;
            if this
                .update(cx, |z, cx| z.aviso_de_video(&id, aviso, cx))
                .is_err()
                || fim
            {
                return;
            }
        }
    })
    .detach();
}

/// O nome e, embaixo, a situação (ou o pedido de passar a vídeo).
fn textos_chamada(
    nome: &str,
    situacao: &str,
    pedido_de_video: bool,
    relogio: bool,
    t: &Tema,
) -> gpui::Div {
    let embaixo = if pedido_de_video {
        "Quer ligar a câmera".to_owned()
    } else {
        situacao.to_owned()
    };
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .truncate()
                .text_size(px(16.))
                .line_height(px(24.))
                .text_color(t.texto)
                .child(nome.to_owned()),
        )
        .child(
            div()
                .truncate()
                .text_size(px(14.))
                .line_height(px(20.))
                .text_color(t.texto_secundario)
                .when(relogio && !pedido_de_video, |d| d.font_family(FONTE_MONO))
                .child(embaixo),
        )
}

/// A própria câmera: a prévia ligada, ou o quadrado com a foto desta conta.
fn quadro_proprio(q: &Quadros, camera: bool, t: &Tema) -> AnyElement {
    let dentro: AnyElement = match q.previa.clone().filter(|_| camera) {
        Some(quadro) => img(quadro)
            .size_full()
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None => avatar("Você", q.minha_foto.clone(), px(48.), false, t),
    };
    div()
        .size_full()
        .overflow_hidden()
        .rounded(px(8.))
        .bg(t.fundo_compositor)
        .border_1()
        .border_color(gpui::white().opacity(0.1))
        .flex()
        .items_center()
        .justify_center()
        .child(dentro)
        .into_any_element()
}

/// O cadeado de 32 da chamada conectada: a ligação tem criptografia de ponta a ponta.
fn cadeado(t: &Tema) -> AnyElement {
    div()
        .size(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .child(icone(Icone::Cadeado, px(20.), t.texto_secundario))
        .into_any_element()
}

/// Botão redondo de 32 com ícone de 20.
fn botao_32(id: &'static str, i: Icone, cor: Hsla, t: &Tema) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(32.))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|d| d.bg(t.fundo_item_hover))
        .child(icone(i, px(20.), cor))
}

/// A pílula de 58x32 da câmera e do microfone: o botão de 34 com o ícone e a seta de 24.
/// `branca` na câmera desligada e no microfone mudo, como o WhatsApp mostra.
fn pilula(
    id: &'static str,
    i: Icone,
    branca: bool,
    rotulo: &'static str,
    t: &Tema,
) -> Stateful<gpui::Div> {
    let (fundo, cor): (Hsla, Hsla) = if branca {
        (gpui::white(), gpui::black())
    } else {
        (t.fundo_compositor, t.texto)
    };
    div()
        .id(id)
        .w(px(58.))
        .h(px(32.))
        .flex_none()
        .rounded_full()
        .bg(fundo)
        .flex()
        .items_center()
        .cursor_pointer()
        .tooltip(crate::ui::comum::dica(rotulo, t))
        .child(div().pl(px(12.)).pr(px(2.)).child(icone(i, px(20.), cor)))
        .child(icone(Icone::SetaBaixo, px(20.), cor.opacity(0.6)))
}

/// Botão de texto de 32 com o ícone de 20: "Recusar" e "Aceitar".
fn botao_texto(id: &'static str, i: Icone, texto: &'static str, cor: u32) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(32.))
        .pl(px(12.))
        .pr(px(16.))
        .flex_none()
        .rounded_full()
        .bg(rgb(cor))
        .flex()
        .items_center()
        .gap(px(8.))
        .cursor_pointer()
        .child(icone(i, px(20.), gpui::white()))
        .child(
            div()
                .text_size(px(14.))
                .line_height(px(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui::white())
                .child(texto),
        )
}

fn aviso(texto: &'static str, t: &crate::tema::Tema) -> AnyElement {
    div()
        .pt(px(40.))
        .flex()
        .justify_center()
        .text_color(t.texto_secundario)
        .child(texto)
        .into_any_element()
}

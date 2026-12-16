//! Apresentação: layout de três colunas (lev. §1) e camadas sobrepostas.

pub(crate) mod agendamento;
pub(crate) mod agente;
mod album;
mod audio;
pub(crate) mod automacao;
pub(crate) mod balao;
pub(crate) mod chamada;
pub(crate) mod compositor;
pub(crate) mod comunidade;
pub(crate) mod conexao;
pub(crate) mod config;
pub(crate) mod contas;
pub(crate) mod conversa;
pub(crate) mod emoji;
mod enquete;
pub(crate) mod interacao;
pub(crate) mod lateral;
pub(crate) mod painel;
pub(crate) mod perfil;
pub(crate) mod sobreposicao;
pub(crate) mod status;
pub(crate) mod video;
mod visual;
mod visualizador;

use std::sync::Arc;

use gpui::{
    Context, ExternalPaths, FontWeight, IntoElement, Render, SharedString, Window, div, img,
    prelude::*, px,
};

use crate::api::ConversaExt;
use crate::app::{
    AbrirAnexos, AbrirConfiguracoes, AbrirPerfil, ArquivarConversa, Arquivo, ConversaAnterior,
    EditarUltima, FecharTudo, FixarConversa, GravarVoz, InfoConversa, Lateral, MarcarNaoLida,
    NovaConversa, NovoGrupo, Painel, PainelEmoji, Pesquisar, PesquisarNaConversa, ProximaConversa,
    Silenciar, SubConfig, Zap,
};
use crate::assets::fonte_da_tela;
use crate::tema::medida;
use crate::ui::icone::{Icone, icone};

impl Render for Zap {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        self.recolher_video();
        self.acertar_tela_cheia(window);
        // O campo focado some junto com o diálogo que o dono fechou: o foco volta à raiz.
        if window.focused(cx).is_none() {
            window.focus(&self.foco, cx);
        }
        if let Some(pareamento) = self.estado.pareamento.clone() {
            return div()
                .id("raiz")
                .track_focus(&self.foco)
                .size_full()
                .font(fonte_da_tela())
                .text_size(px(14.))
                .text_color(t.texto)
                .bg(t.fundo_lista)
                .child(self.render_conexao(&pareamento, cx));
        }
        let mut raiz =
            div()
                .id("raiz")
                .key_context("Zap")
                .track_focus(&self.foco)
                .relative()
                .size_full()
                .flex()
                .font(fonte_da_tela())
                .text_size(px(14.))
                .text_color(t.texto)
                .bg(t.fundo_lista)
                .on_action(cx.listener(Self::fechar_tudo))
                .on_action(cx.listener(|z, _: &crate::ui::campo::Copiar, _, cx| {
                    match z.selecao_texto.as_ref().and_then(|s| s.selecionado()) {
                        Some(texto) => {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(texto.to_owned()))
                        }
                        // Com a foto aberta (visualizador ou foto do contato), copia a imagem.
                        None => match z.imagem_aberta(cx) {
                            Some(imagem) => z.copiar_imagem(imagem, cx),
                            None => cx.propagate(),
                        },
                    }
                }))
                .on_action(cx.listener(|z, _: &NovaConversa, w, cx| {
                    z.ir_lateral(Lateral::NovaConversa, w, cx)
                }))
                .on_action(
                    cx.listener(|z, _: &NovoGrupo, w, cx| z.ir_lateral(Lateral::NovoGrupo, w, cx)),
                )
                .on_action(cx.listener(|z, _: &AbrirConfiguracoes, w, cx| {
                    z.ir_lateral(Lateral::Configuracoes(SubConfig::Raiz), w, cx)
                }))
                .on_action(cx.listener(|z, _: &AbrirPerfil, w, cx| {
                    z.ir_lateral(Lateral::Configuracoes(SubConfig::Raiz), w, cx)
                }))
                .on_action(cx.listener(|z, _: &Pesquisar, w, cx| {
                    z.lateral = Lateral::Conversas;
                    crate::ui::campo::focar(&z.busca, w, cx);
                    cx.notify();
                }))
                .on_action(cx.listener(|z, _: &PesquisarNaConversa, w, cx| {
                    if z.aberta.is_some() {
                        z.painel = Some(Painel::Pesquisa);
                        crate::ui::campo::focar(&z.painel_busca, w, cx);
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|z, _: &ProximaConversa, w, cx| z.vizinha(1, w, cx)))
                .on_action(cx.listener(|z, _: &ConversaAnterior, w, cx| z.vizinha(-1, w, cx)))
                .on_action(cx.listener(|z, _: &MarcarNaoLida, _, cx| {
                    if let Some(c) = z.conversa_aberta().cloned() {
                        z.alternar_lida(&c, cx);
                    }
                }))
                .on_action(cx.listener(|z, _: &Silenciar, _, cx| {
                    if let Some(c) = z.conversa_aberta().cloned() {
                        z.pedir_silenciar(&c, cx);
                    }
                }))
                .on_action(cx.listener(|z, _: &ArquivarConversa, _, cx| {
                    if let Some(c) = z.conversa_aberta().cloned() {
                        z.arquivar(&c, cx);
                    }
                }))
                .on_action(cx.listener(|z, _: &FixarConversa, _, cx| {
                    if let Some(c) = z.conversa_aberta().cloned() {
                        z.fixar(&c, cx);
                    }
                }))
                .on_action(cx.listener(|z, _: &PainelEmoji, w, cx| {
                    z.emoji = !z.emoji;
                    z.reagindo = None;
                    z.anexos = false;
                    if z.emoji {
                        crate::ui::campo::focar(&z.emoji_busca, w, cx);
                    }
                    cx.notify();
                }))
                .on_action(cx.listener(|z, _: &InfoConversa, _, cx| {
                    if z.aberta.is_some() {
                        z.painel = Some(Painel::Dados);
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|z, _: &AbrirAnexos, _, cx| {
                    z.anexos = !z.anexos;
                    z.emoji = false;
                    cx.notify();
                }))
                .on_action(cx.listener(|z, _: &GravarVoz, _, cx| z.iniciar_gravacao(cx)))
                .on_action(cx.listener(|z, _: &EditarUltima, w, cx| {
                    if z.compositor.read(cx).texto().is_empty() {
                        z.editar_ultima(w, cx);
                    }
                }))
                .on_drop(cx.listener(|zap, caminhos: &ExternalPaths, window, cx| {
                    zap.anexar_caminhos(caminhos.paths().to_vec(), window, cx);
                }))
                .child(self.render_navegacao(cx))
                .child(self.render_lateral(window, cx));
        let tela_chamada = self
            .chamada_na_tela()
            .filter(|c| self.aberta.as_ref().is_some_and(|a| a.jid == c.com))
            .cloned();
        raiz = if let Some(c) = tela_chamada {
            raiz.child(self.render_tela_chamada(&c, cx))
        } else if self.aberta.is_some() {
            raiz.child(self.render_conversa(window, cx))
        } else {
            raiz.child(self.render_vazio())
        };
        if self.aberta.is_some() && self.painel.is_some() {
            raiz = raiz.child(self.render_painel(window, cx));
        }
        raiz.children(self.render_sobreposicoes(window, cx))
    }
}

impl Zap {
    fn fechar_tudo(&mut self, _: &FecharTudo, _: &mut Window, cx: &mut Context<Self>) {
        self.fechar_camada(cx);
    }

    /// Cascata do Esc: fecha a camada mais alta que estiver aberta. Os campos sem uso próprio do Esc
    /// (pesquisa do painel, do emoji, nome do grupo) também chegam aqui.
    pub(crate) fn fechar_camada(&mut self, cx: &mut Context<Self>) {
        if self.fechar_sobreposicao() {
        } else if self.emoji || self.anexos {
            self.emoji = false;
            self.reagindo = None;
            self.anexos = false;
        } else if self.selecao.is_some() {
            self.selecao = None;
        } else if self.painel.is_some() {
            self.painel = None;
        } else if !matches!(self.lateral, Lateral::Conversas) {
            self.lateral = self.lateral.mae();
        } else if self.aberta.is_some() {
            self.fechar_conversa(cx);
        }
        cx.notify();
    }

    /// Põe a janela em tela cheia junto com o vídeo, e a devolve quando ele sai (pelo botão, pelo
    /// Esc ou por fechar).
    fn acertar_tela_cheia(&mut self, window: &Window) {
        let quer = self.visualizador.as_ref().is_some_and(|v| v.tela_cheia);
        if quer != self.tela_cheia {
            self.tela_cheia = quer;
            if window.is_fullscreen() != quer {
                window.toggle_fullscreen();
            }
        }
    }

    /// Fecha a camada de cima (visualizador, menu ou diálogo), se houver. O Esc de qualquer campo passa
    /// por aqui antes do próprio tratamento.
    pub(crate) fn fechar_sobreposicao(&mut self) -> bool {
        if self.menu.is_some() {
            self.menu = None;
        } else if self.comunidade.is_some() {
            self.comunidade = None;
        } else if self.dialogo.is_some() {
            self.dialogo = None;
        } else if self.status_visto.is_some() {
            self.status_visto = None;
        } else if self.transcricao.is_some() {
            self.transcricao = None;
        } else if self.foto_ampliada.is_some() {
            self.foto_ampliada = None;
        } else if let Some(v) = self.visualizador.as_mut() {
            if v.tela_cheia {
                v.tela_cheia = false;
            } else {
                self.visualizador = None;
            }
        } else {
            // Por último, o texto selecionado num balão.
            return self
                .selecao_texto
                .take()
                .is_some_and(|s| s.selecionado().is_some());
        }
        true
    }

    pub(crate) fn ir_lateral(&mut self, l: Lateral, window: &mut Window, cx: &mut Context<Self>) {
        self.lateral = l;
        self.menu = None;
        // O estado das telas de configuração com formulário só vive enquanto elas estão abertas.
        if l != Lateral::Configuracoes(SubConfig::Agente) {
            self.tela_agente = None;
        }
        if l != Lateral::Configuracoes(SubConfig::Automacao) {
            self.tela_automacao = None;
        }
        if l != Lateral::Configuracoes(SubConfig::Agendamento) {
            self.form_agendamento = None;
        }
        match l {
            Lateral::NovaConversa | Lateral::NovoGrupo => {
                self.busca.update(cx, |c, cx| c.limpar(cx));
                self.carregar_contatos(String::new(), cx);
                crate::ui::campo::focar(&self.busca, window, cx);
            }
            Lateral::NovoGrupoNome => crate::ui::campo::focar(&self.nome_grupo, window, cx),
            Lateral::Arquivadas => self.carregar_arquivadas(cx),
            Lateral::Favoritas => self.carregar_favoritas(cx),
            Lateral::Configuracoes(SubConfig::Armazenamento) => self.carregar_armazenamento(cx),
            Lateral::Configuracoes(SubConfig::Agendadas) => self.carregar_agendamentos(cx),
            Lateral::Configuracoes(SubConfig::Perfil) => self.carregar_perfil(cx),
            Lateral::Configuracoes(SubConfig::Privacidade) => self.carregar_privacidade(cx),
            Lateral::Configuracoes(SubConfig::Agente) => self.abrir_agente(window, cx),
            Lateral::Configuracoes(SubConfig::Automacao) => self.abrir_automacao(window, cx),
            Lateral::Status => self.carregar_status(cx),
            Lateral::Canais => self.carregar_canais(cx),
            Lateral::Conversas => self.busca.update(cx, |c, cx| c.limpar(cx)),
            _ => {}
        }
        cx.notify();
    }

    fn vizinha(&mut self, passo: isize, window: &mut Window, cx: &mut Context<Self>) {
        let lista = self.visiveis(cx);
        if lista.is_empty() {
            return;
        }
        let atual = self
            .aberta
            .as_ref()
            .and_then(|a| lista.iter().position(|c| c.jid == a.jid));
        let n = lista.len() as isize;
        let i = match atual {
            Some(i) => (i as isize + passo).rem_euclid(n),
            None => 0,
        };
        self.abrir(lista[i as usize].jid.clone(), cx);
        crate::ui::campo::focar(&self.compositor, window, cx);
    }

    /// Arquivos soltos na janela ou escolhidos no seletor.
    pub(crate) fn anexar_caminhos(
        &mut self,
        caminhos: Vec<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut arquivos = Vec::new();
        for c in caminhos {
            match std::fs::read(&c) {
                Ok(dados) => {
                    let nome = c
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "arquivo".into());
                    let mime = mime_do_nome(&nome);
                    let imagem = crate::app::formato_imagem(&dados)
                        .map(|f| Arc::new(gpui::Image::from_bytes(f, dados.clone())));
                    arquivos.push(Arquivo {
                        nome,
                        mime,
                        dados: Arc::new(dados),
                        imagem,
                    });
                }
                Err(e) => self.avisar(format!("Não foi possível ler {}: {e}", c.display()), cx),
            }
        }
        self.preparar_envio(arquivos, window, cx);
    }

    fn render_navegacao(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let nao_lidas = self.conversas.iter().filter(|c| c.nao_lida()).count();
        let lateral = self.lateral;
        let botao = |id: &'static str, i: Icone, ativo: bool, selo: Option<String>| {
            div()
                .id(id)
                .relative()
                .size(medida::BOTAO)
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(ativo, |d| d.bg(t.fundo_botao_ativo))
                .when(!ativo, |d| d.hover(|d| d.bg(t.fundo_item_hover)))
                .child(icone(
                    i,
                    medida::ICONE,
                    if ativo {
                        t.icone_navegacao_ativo
                    } else {
                        t.icone_navegacao
                    },
                ))
                .when_some(selo, |d, s| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .right(px(0.))
                            .min_w(px(18.))
                            .h(px(18.))
                            .px(px(4.))
                            .rounded_full()
                            .bg(t.fundo_selo)
                            .text_color(t.texto_selo)
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(s),
                    )
                })
        };
        let em_conversas = matches!(
            lateral,
            Lateral::Conversas
                | Lateral::Arquivadas
                | Lateral::NovaConversa
                | Lateral::NovoGrupo
                | Lateral::NovoGrupoNome
                | Lateral::Favoritas
        );
        let eu = self.estado.eu.clone();
        let foto_eu = self.foto(&eu, "eu", cx);
        let outras_contas = self.render_outras_contas(cx);
        div()
            .w(medida::NAVEGACAO)
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .justify_between()
            .py(px(10.))
            .bg(t.fundo_navegacao)
            .border_r_1()
            .border_color(t.divisoria)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        botao(
                            "nav-conversas",
                            if em_conversas {
                                Icone::Conversas
                            } else {
                                Icone::ConversasContorno
                            },
                            em_conversas,
                            (nao_lidas > 0).then(|| nao_lidas.to_string()),
                        )
                        .on_click(
                            cx.listener(|z, _, w, cx| z.ir_lateral(Lateral::Conversas, w, cx)),
                        ),
                    )
                    .child(
                        botao(
                            "nav-ligacoes",
                            Icone::Ligacoes,
                            lateral == Lateral::Ligacoes,
                            None,
                        )
                        .on_click(
                            cx.listener(|z, _, w, cx| z.ir_lateral(Lateral::Ligacoes, w, cx)),
                        ),
                    )
                    .child(
                        botao(
                            "nav-status",
                            if lateral == Lateral::Status {
                                Icone::StatusCheio
                            } else {
                                Icone::Status
                            },
                            lateral == Lateral::Status,
                            None,
                        )
                        .on_click(cx.listener(|z, _, w, cx| z.ir_lateral(Lateral::Status, w, cx))),
                    )
                    .child(
                        botao(
                            "nav-canais",
                            if lateral == Lateral::Canais {
                                Icone::CanaisCheio
                            } else {
                                Icone::Canais
                            },
                            lateral == Lateral::Canais,
                            None,
                        )
                        .on_click(cx.listener(|z, _, w, cx| z.ir_lateral(Lateral::Canais, w, cx))),
                    )
                    .child(
                        botao(
                            "nav-comunidades",
                            if lateral == Lateral::Comunidades {
                                Icone::ComunidadesCheio
                            } else {
                                Icone::Comunidades
                            },
                            lateral == Lateral::Comunidades,
                            None,
                        )
                        .on_click(
                            cx.listener(|z, _, w, cx| z.ir_lateral(Lateral::Comunidades, w, cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        botao(
                            "nav-favoritas",
                            Icone::EstrelaContorno,
                            lateral == Lateral::Favoritas,
                            None,
                        )
                        .on_click(
                            cx.listener(|z, _, w, cx| z.ir_lateral(Lateral::Favoritas, w, cx)),
                        ),
                    )
                    .child(div().w(px(24.)).h(px(1.)).bg(t.divisoria))
                    .child(
                        botao(
                            "nav-config",
                            Icone::Configuracoes,
                            matches!(lateral, Lateral::Configuracoes(_)),
                            None,
                        )
                        .on_click(cx.listener(|z, _, w, cx| {
                            z.ir_lateral(Lateral::Configuracoes(SubConfig::Raiz), w, cx)
                        })),
                    )
                    .children(outras_contas)
                    .child(
                        div()
                            .id("nav-voce")
                            .cursor_pointer()
                            .child(crate::ui::comum::avatar(
                                "Você",
                                foto_eu,
                                px(28.),
                                false,
                                &t,
                            ))
                            .on_click(cx.listener(|z, _, w, cx| {
                                z.ir_lateral(Lateral::Configuracoes(SubConfig::Raiz), w, cx)
                            })),
                    ),
            )
    }

    fn render_vazio(&self) -> impl IntoElement {
        let t = &self.tema;
        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(16.))
            .bg(t.fundo_conversa)
            .border_l_1()
            .border_color(t.divisoria)
            // O nome escrito na fonte da tela, na altura que o desenho do logotipo ocupava.
            .child(
                div()
                    .h(px(120.))
                    .flex()
                    .items_center()
                    .text_size(px(23.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.texto_secundario)
                    .child("WhatsApp"),
            )
            .child(
                div()
                    .text_size(px(32.))
                    .font_weight(FontWeight::LIGHT)
                    .text_color(t.texto)
                    .child("WhatsApp para Linux"),
            )
            .child(
                div()
                    .max_w(px(460.))
                    .text_center()
                    .text_color(t.texto_secundario)
                    .child(SharedString::from(
                        "Envie e receba mensagens pelo zapPessoal, sem precisar manter o navegador aberto.",
                    )),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(40.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(13.))
                    .text_color(t.texto_secundario)
                    .child(icone(Icone::Cadeado, px(14.), t.texto_secundario))
                    .child("Suas mensagens pessoais são protegidas com a criptografia de ponta a ponta"),
            )
    }

    /// O padrão próprio do fundo da conversa (`scripts/fundo-conversa.py`), repetido.
    pub(crate) fn fundo_desenhos(&self, largura: f32, altura: f32) -> impl IntoElement {
        let (lw, lh) = (412.5_f32, 749.25_f32);
        let colunas = (largura / lw).ceil().max(1.) as usize;
        let linhas = (altura / lh).ceil().max(1.) as usize;
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .opacity(if self.tema.aparencia == crate::tema::Aparencia::Escuro {
                1.
            } else {
                0.6
            })
            .children((0..linhas).flat_map(move |l| {
                (0..colunas).map(move |c| {
                    img("imagens/fundo-conversa.webp")
                        .absolute()
                        .left(px(c as f32 * lw))
                        .top(px(l as f32 * lh))
                        .w(px(lw))
                        .h(px(lh))
                })
            }))
    }
}

/// Tipo do arquivo pela extensão (o seletor e o arrasto não dizem o tipo).
pub(crate) fn mime_do_nome(nome: &str) -> String {
    let ext = nome.rsplit('.').next().unwrap_or_default().to_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "ogg" | "opus" => "audio/ogg; codecs=opus",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "txt" => "text/plain",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "csv" => "text/csv",
        _ => "application/octet-stream",
    }
    .into()
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn mime_pela_extensao() {
        assert_eq!(mime_do_nome("foto.JPG"), "image/jpeg");
        assert_eq!(mime_do_nome("voz.opus"), "audio/ogg; codecs=opus");
        assert_eq!(mime_do_nome("sem-extensao"), "application/octet-stream");
    }
}

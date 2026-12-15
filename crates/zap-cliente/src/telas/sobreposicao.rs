//! Camadas por cima de tudo: menu de contexto, diálogos, visualizador de mídia e aviso (lev. §6).

use gpui::{
    AnyElement, Context, FontWeight, MouseButton, SharedString, Window, anchored, deferred, div,
    img, prelude::*, px,
};

use crate::acoes::{REACOES, SILENCIAR};
use crate::api::ConversaExt;
use crate::app::{Dialogo, Zap};
use crate::modelo::lista::casa_busca;
use crate::tema::{fonte, medida};
use crate::ui::comum::{avatar, botao_icone, botao_texto, interruptor};
use crate::ui::icone::{Icone, icone};

/// Opções do diálogo de mensagens temporárias, em segundos.
pub(crate) const TEMPORARIAS: [(&str, i64); 4] = [
    ("Desativadas", 0),
    ("24 horas", 86_400),
    ("7 dias", 604_800),
    ("90 dias", 7_776_000),
];

/// Posição do temporizador atual em `TEMPORARIAS` (valor desconhecido conta como desativadas).
pub(crate) fn opcao_temporarias(segundos: i64) -> usize {
    TEMPORARIAS
        .iter()
        .position(|(_, s)| *s == segundos)
        .unwrap_or(0)
}

/// Atalhos listados no diálogo "Atalhos do teclado" (lev. §7).
pub(crate) const ATALHOS: [(&str, &str); 14] = [
    ("Nova conversa", "Ctrl Alt N"),
    ("Pesquisar", "Ctrl Alt /"),
    ("Pesquisar na conversa", "Ctrl Shift F"),
    ("Próxima conversa", "Ctrl Tab"),
    ("Conversa anterior", "Ctrl Shift Tab"),
    ("Marcar como não lida", "Ctrl Alt Shift U"),
    ("Silenciar", "Ctrl Alt Shift M"),
    ("Arquivar conversa", "Ctrl Alt Shift E"),
    ("Fixar conversa", "Ctrl Alt Shift P"),
    ("Novo grupo", "Ctrl Alt Shift N"),
    ("Configurações", "Ctrl Alt ,"),
    ("Painel de emojis", "Ctrl Alt E"),
    ("Editar última mensagem", "Ctrl Seta para cima"),
    ("Fechar", "Esc"),
];

impl Zap {
    pub(crate) fn render_sobreposicoes(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut camadas = Vec::new();
        if self.visualizador.is_some() {
            camadas.push(self.render_visualizador(window, cx));
        }
        if let Some(v) = self.render_visualizador_status(window, cx) {
            camadas.push(v);
        }
        if self.transcricao.is_some() {
            camadas.push(self.render_transcricao(cx));
        }
        // Encaminhar e reagir abrem por cima do visualizador.
        if self.dialogo.is_some() {
            camadas.push(self.render_dialogo(window, cx));
        }
        if let Some(c) = self.render_comunidade(cx) {
            camadas.push(c);
        }
        if self.menu.is_some() {
            camadas.push(self.render_menu(cx));
        }
        if let Some((texto, _)) = self.aviso.clone() {
            let t = &self.tema;
            camadas.push(
                div()
                    .absolute()
                    .bottom(px(28.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px(560.))
                            .px(px(24.))
                            .py(px(14.))
                            .rounded(px(8.))
                            .bg(t.fundo_menu)
                            .border_1()
                            .border_color(t.borda_menu)
                            .shadow_lg()
                            .child(texto),
                    )
                    .into_any_element(),
            );
        }
        camadas
    }

    fn render_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.tema.clone();
        let Some(menu) = self.menu.as_ref() else {
            return div().into_any_element();
        };
        let posicao = menu.posicao;
        let reacoes = menu.reacoes.clone();
        let itens: Vec<(SharedString, Option<Icone>, bool, bool, crate::app::Acao)> = menu
            .itens
            .iter()
            .map(|i| {
                (
                    i.rotulo.clone(),
                    i.icone,
                    i.perigo,
                    i.separador,
                    i.acao.clone(),
                )
            })
            .collect();
        let caixa =
            div()
                .id("menu")
                .min_w(px(220.))
                .py(px(8.))
                .px(px(8.))
                .rounded(px(16.))
                .bg(t.fundo_menu)
                .border_1()
                .border_color(t.borda_menu)
                .shadow_lg()
                .flex()
                .flex_col()
                .occlude()
                .children(itens.into_iter().enumerate().map(
                    |(i, (rotulo, ic, perigo, sep, acao))| {
                        let cor = if perigo { t.perigo } else { t.texto };
                        div()
                            .when(sep, |d| d.child(div().my(px(6.)).h(px(1.)).bg(t.divisoria)))
                            .child(
                                div()
                                    .id(("item-menu", i))
                                    .h(px(40.))
                                    .px(px(12.))
                                    .rounded(px(10.))
                                    .flex()
                                    .items_center()
                                    .gap(px(14.))
                                    .cursor_pointer()
                                    .text_size(fonte::MENU)
                                    .text_color(cor)
                                    .hover(|d| d.bg(t.fundo_menu_hover))
                                    .when_some(ic, |d, ic| {
                                        d.child(icone(
                                            ic,
                                            px(20.),
                                            if perigo { t.perigo } else { t.texto_secundario },
                                        ))
                                    })
                                    .child(rotulo)
                                    .on_click(cx.listener(move |z, _, w, cx| {
                                        z.menu = None;
                                        acao(z, w, cx);
                                        cx.notify();
                                    })),
                            )
                    },
                ));
        let so_reacoes = menu.itens.is_empty();
        let barra = reacoes.map(|m| {
            div()
                .id("barra-reacoes")
                .mb(px(8.))
                .px(px(8.))
                .h(px(48.))
                .rounded_full()
                .bg(t.fundo_menu)
                .border_1()
                .border_color(t.borda_menu)
                .shadow_lg()
                .flex()
                .items_center()
                .gap(px(2.))
                .occlude()
                .children(REACOES.iter().map(|&e| {
                    let mm = m.clone();
                    div()
                        .id(SharedString::from(format!("reacao-{e}")))
                        .size(px(40.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(26.))
                        .cursor_pointer()
                        .hover(|d| d.bg(t.fundo_menu_hover))
                        .child(e)
                        .on_click(cx.listener(move |z, _, _, cx| z.reagir(&mm, e, cx)))
                }))
                .child(
                    div()
                        .id("outra-reacao")
                        .size(px(36.))
                        .ml(px(4.))
                        .rounded_full()
                        .bg(t.fundo_chip)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(icone(Icone::Adicionar, px(22.), t.texto_secundario))
                        .on_click(cx.listener(move |z, _, w, cx| {
                            z.menu = None;
                            z.visualizador = None;
                            z.reagindo = Some(m.clone());
                            z.emoji = true;
                            z.anexos = false;
                            crate::ui::campo::focar(&z.emoji_busca, w, cx);
                            cx.notify();
                        })),
                )
        });
        div()
            .id("fundo-menu")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|z, _, _, cx| {
                    z.menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|z, _, _, cx| {
                    z.menu = None;
                    cx.notify();
                }),
            )
            .child(deferred(
                anchored()
                    .position(posicao)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .when_some(barra, |d, b| d.child(b))
                            .when(!so_reacoes, |d| d.child(caixa)),
                    ),
            ))
            .into_any_element()
    }

    /// Caixa de diálogo centralizada sobre o véu escuro.
    fn moldura(
        &self,
        largura: gpui::Pixels,
        conteudo: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.tema;
        div()
            .id("veu")
            .absolute()
            .inset_0()
            .bg(t.sobreposicao)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(
                div()
                    .id("dialogo")
                    .w(largura)
                    .max_h(gpui::relative(0.9))
                    .rounded(px(24.))
                    .bg(t.fundo_dialogo)
                    .shadow_lg()
                    .p(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .occlude()
                    .child(conteudo),
            )
            .into_any_element()
    }

    fn botoes(
        &self,
        cx: &mut Context<Self>,
        principal: &'static str,
        perigo: bool,
        acao: impl Fn(&mut Zap, &mut Window, &mut Context<Zap>) + 'static,
    ) -> impl IntoElement {
        let t = &self.tema;
        div()
            .pt(px(8.))
            .flex()
            .justify_end()
            .gap(px(12.))
            .child(
                botao_texto("cancelar", "Cancelar", false, false, t).on_click(cx.listener(
                    |z, _, _, cx| {
                        z.dialogo = None;
                        cx.notify();
                    },
                )),
            )
            .child(
                botao_texto("ok", principal, true, perigo, t).on_click(cx.listener(
                    move |z, _, w, cx| {
                        acao(z, w, cx);
                        cx.notify();
                    },
                )),
            )
    }

    fn titulo(&self, texto: impl Into<SharedString>) -> impl IntoElement {
        div()
            .text_size(px(20.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(self.tema.texto)
            .child(texto.into())
    }

    fn render_dialogo(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.tema.clone();
        let Some(d) = self.dialogo.as_ref() else {
            return div().into_any_element();
        };
        match d {
            Dialogo::Aviso { titulo, texto } => {
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .gap(px(16.))
                    .child(self.titulo(*titulo))
                    .child(div().text_color(t.texto_secundario).child(*texto))
                    .child(
                        botao_texto("ok", "OK", true, false, &t)
                            .w_full()
                            .mt(px(8.))
                            .on_click(cx.listener(|z, _, _, cx| {
                                z.dialogo = None;
                                cx.notify();
                            })),
                    );
                self.moldura(medida::DIALOGO_AVISO, conteudo, cx)
            }
            Dialogo::Confirmar {
                titulo,
                texto,
                botao,
                perigo,
                acao,
            } => {
                let (titulo, texto, botao, perigo, acao) = (
                    titulo.clone(),
                    texto.clone(),
                    botao.clone(),
                    *perigo,
                    acao.clone(),
                );
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(self.titulo(titulo))
                    .child(div().text_color(t.texto_secundario).child(texto))
                    .child(
                        div()
                            .pt(px(8.))
                            .flex()
                            .justify_end()
                            .gap(px(12.))
                            .child(
                                botao_texto("cancelar", "Cancelar", false, false, &t).on_click(
                                    cx.listener(|z, _, _, cx| {
                                        z.dialogo = None;
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(botao_texto("confirmar", botao, true, perigo, &t).on_click(
                                cx.listener(move |z, _, w, cx| {
                                    z.dialogo = None;
                                    acao(z, w, cx);
                                    cx.notify();
                                }),
                            )),
                    );
                self.moldura(medida::DIALOGO, conteudo, cx)
            }
            Dialogo::Editar { campo, .. } => {
                let campo = campo.clone();
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(self.titulo("Editar mensagem"))
                    .child(
                        div()
                            .p(px(12.))
                            .rounded(px(12.))
                            .bg(t.fundo_compositor)
                            .text_size(fonte::COMPOSITOR)
                            .child(campo.clone()),
                    )
                    .child(self.botoes(cx, "Salvar", false, move |z, w, cx| {
                        let texto = campo.read(cx).texto().to_owned();
                        z.salvar_edicao(texto, w, cx);
                    }));
                self.moldura(medida::DIALOGO, conteudo, cx)
            }
            Dialogo::Apagar { msgs, .. } => {
                let msgs = msgs.clone();
                let agora = jiff::Timestamp::now().as_second();
                let para_todos = msgs.iter().all(|m| {
                    // A linha de ligação não existe no WhatsApp: só sai deste aparelho.
                    m.de_mim && agora - m.em < 60 * 60 * 48 && !m.apagada && m.tipo != "chamada"
                });
                let n = msgs.len();
                let (m1, m2) = (msgs.clone(), msgs);
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(self.titulo(if n == 1 {
                        "Apagar mensagem?".to_owned()
                    } else {
                        format!("Apagar {n} mensagens?")
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap(px(10.))
                            .when(para_todos, |d| {
                                d.child(
                                    botao_texto(
                                        "apagar-todos",
                                        "Apagar para todos",
                                        false,
                                        false,
                                        &t,
                                    )
                                    .on_click(cx.listener(
                                        move |z, _, _, cx| z.apagar(m1.clone(), true, cx),
                                    )),
                                )
                            })
                            .child(
                                botao_texto("apagar-mim", "Apagar para mim", false, false, &t)
                                    .on_click(cx.listener(move |z, _, _, cx| {
                                        z.apagar(m2.clone(), false, cx)
                                    })),
                            )
                            .child(
                                botao_texto("cancelar", "Cancelar", true, false, &t).on_click(
                                    cx.listener(|z, _, _, cx| {
                                        z.dialogo = None;
                                        cx.notify();
                                    }),
                                ),
                            ),
                    );
                self.moldura(px(420.), conteudo, cx)
            }
            Dialogo::Silenciar { jid, opcao } => {
                let (jid, opcao) = (jid.clone(), *opcao);
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(self.titulo("Silenciar notificações"))
                    .child(
                        div().text_color(t.texto_secundario).child(
                            "Ninguém na conversa saberá que você silenciou as notificações.",
                        ),
                    )
                    .children(SILENCIAR.iter().enumerate().map(|(i, (rotulo, _))| {
                        radio(("silenciar", i), rotulo, i == opcao, &t).on_click(cx.listener(
                            move |z, _, _, cx| {
                                if let Some(Dialogo::Silenciar { opcao, .. }) = z.dialogo.as_mut() {
                                    *opcao = i;
                                }
                                cx.notify();
                            },
                        ))
                    }))
                    .child(self.botoes(cx, "Silenciar", false, move |z, _, cx| {
                        z.dialogo = None;
                        z.silenciar(jid.clone(), SILENCIAR[opcao].1, cx);
                    }));
                self.moldura(px(420.), conteudo, cx)
            }
            Dialogo::Temporarias { jid, opcao } => {
                let (jid, opcao) = (jid.clone(), *opcao);
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(self.titulo("Mensagens temporárias"))
                    .child(div().text_color(t.texto_secundario).child(
                        "As novas mensagens desta conversa vão desaparecer depois do tempo escolhido.",
                    ))
                    .children(TEMPORARIAS.iter().enumerate().map(|(i, (rotulo, _))| {
                        radio(("temporarias", i), rotulo, i == opcao, &t).on_click(cx.listener(move |z, _, _, cx| {
                            if let Some(Dialogo::Temporarias { opcao, .. }) = z.dialogo.as_mut() {
                                *opcao = i;
                            }
                            cx.notify();
                        }))
                    }))
                    .child(self.botoes(cx, "Salvar", false, move |z, _, cx| {
                        z.dialogo = None;
                        let segundos = TEMPORARIAS[opcao].1;
                        for c in z.conversas.iter_mut().chain(z.arquivadas.iter_mut()) {
                            if c.jid == jid {
                                c.temporarias = segundos;
                            }
                        }
                        z.acao(
                            format!("/api/conversas/{}/temporarias", crate::api::codificar(&jid)),
                            serde_json::json!({ "segundos": TEMPORARIAS[opcao].1 }),
                            cx,
                        );
                    }));
                self.moldura(px(420.), conteudo, cx)
            }
            Dialogo::Encaminhar {
                busca, escolhidos, ..
            } => {
                let busca = busca.clone();
                let escolhidos = escolhidos.clone();
                let termo = busca.read(cx).texto().to_owned();
                let candidatas: Vec<crate::api::Conversa> = self
                    .conversas
                    .iter()
                    .filter(|c| casa_busca(c, &termo) && !c.saiu)
                    .take(60)
                    .cloned()
                    .collect();
                let mut lista = div()
                    .id("lista-encaminhar")
                    .max_h(px(380.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col();
                for c in candidatas {
                    let marcado = escolhidos.contains(&c.jid);
                    let foto = self.foto(&c.jid, &c.foto_id, cx);
                    let jid = c.jid.clone();
                    lista = lista.child(
                        div()
                            .id(SharedString::from(format!("enc-{}", c.jid)))
                            .h(px(56.))
                            .px(px(8.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .cursor_pointer()
                            .hover(|d| d.bg(t.fundo_item_hover))
                            .child(icone(
                                if marcado {
                                    Icone::CaixaMarcada
                                } else {
                                    Icone::Cancelar
                                },
                                px(20.),
                                if marcado {
                                    t.destaque
                                } else {
                                    t.texto_secundario
                                },
                            ))
                            .child(avatar(&c.nome, foto, px(40.), c.eh_grupo(), &t))
                            .child(div().flex_1().truncate().child(c.nome.clone()))
                            .on_click(cx.listener(move |z, _, _, cx| {
                                if let Some(Dialogo::Encaminhar { escolhidos, .. }) =
                                    z.dialogo.as_mut()
                                {
                                    if let Some(i) = escolhidos.iter().position(|j| *j == jid) {
                                        escolhidos.remove(i);
                                    } else if escolhidos.len() < 5 {
                                        escolhidos.push(jid.clone());
                                    } else {
                                        z.avisar("Você pode encaminhar para até 5 conversas", cx);
                                    }
                                }
                                cx.notify();
                            })),
                    );
                }
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(self.titulo("Encaminhar mensagem para"))
                    .child(crate::telas::lateral::caixa_busca(
                        &busca,
                        &t,
                        termo.is_empty(),
                    ))
                    .child(lista)
                    .child(self.botoes(cx, "Encaminhar", false, |z, _, cx| z.encaminhar(cx)));
                self.moldura(medida::DIALOGO, conteudo, cx)
            }
            Dialogo::Enquete {
                pergunta,
                opcoes,
                multipla,
            } => {
                let (pergunta, opcoes, multipla) = (pergunta.clone(), opcoes.clone(), *multipla);
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(self.titulo("Criar enquete"))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(t.texto_secundario)
                            .child("Pergunta"),
                    )
                    .child(
                        div()
                            .py(px(6.))
                            .border_b_2()
                            .border_color(t.destaque)
                            .child(pergunta),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(t.texto_secundario)
                            .child("Opções"),
                    )
                    .children(opcoes.into_iter().map(|o| {
                        div()
                            .py(px(6.))
                            .border_b_1()
                            .border_color(t.divisoria)
                            .child(o)
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child("Permitir várias respostas")
                            .child(interruptor("multipla", multipla, &t).on_click(cx.listener(
                                |z, _, _, cx| {
                                    if let Some(Dialogo::Enquete { multipla, .. }) =
                                        z.dialogo.as_mut()
                                    {
                                        *multipla = !*multipla;
                                    }
                                    cx.notify();
                                },
                            ))),
                    )
                    .child(self.botoes(cx, "Enviar", false, |z, _, cx| z.enviar_enquete(cx)));
                self.moldura(medida::DIALOGO, conteudo, cx)
            }
            Dialogo::Privacidade { item, opcao } => {
                let (item, opcao) = (*item, *opcao);
                let def = &crate::telas::perfil::PRIVACIDADE[item];
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(self.titulo(def.titulo))
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(t.texto_secundario)
                            .child("Quem pode ver"),
                    )
                    .children(def.opcoes.iter().enumerate().map(|(i, valor)| {
                        radio(
                            ("privacidade-opcao", i),
                            crate::telas::perfil::rotulo_privacidade(valor),
                            opcao == Some(i),
                            &t,
                        )
                        .on_click(cx.listener(move |z, _, _, cx| {
                            if let Some(Dialogo::Privacidade { opcao, .. }) = z.dialogo.as_mut() {
                                *opcao = Some(i);
                            }
                            cx.notify();
                        }))
                    }))
                    .child(self.botoes(cx, "Salvar", false, move |z, _, cx| {
                        z.dialogo = None;
                        // Sem escolha (valor do celular fora das opções), salvar não muda nada.
                        if let Some(o) = opcao {
                            let def = &crate::telas::perfil::PRIVACIDADE[item];
                            z.salvar_privacidade(def.nome, def.opcoes[o], cx);
                        }
                    }));
                self.moldura(px(420.), conteudo, cx)
            }
            Dialogo::Atalhos => {
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(self.titulo("Atalhos do teclado"))
                    .children(ATALHOS.iter().map(|(acao, tecla)| {
                        div()
                            .py(px(6.))
                            .flex()
                            .justify_between()
                            .child(acao.to_string())
                            .child(
                                div()
                                    .px(px(8.))
                                    .rounded(px(4.))
                                    .bg(t.fundo_chip)
                                    .text_size(px(13.))
                                    .child(tecla.to_string()),
                            )
                    }))
                    .child(div().flex().justify_end().child(
                        botao_texto("ok", "OK", true, false, &t).on_click(cx.listener(
                            |z, _, _, cx| {
                                z.dialogo = None;
                                cx.notify();
                            },
                        )),
                    ));
                self.moldura(px(560.), conteudo, cx)
            }
            Dialogo::EnviarArquivos {
                arquivos,
                legenda,
                atual,
            } => {
                let (arquivos, legenda, atual) = (arquivos.clone(), legenda.clone(), *atual);
                let a = arquivos.get(atual).cloned();
                let n = arquivos.len();
                let previa: AnyElement = match a.as_ref().and_then(|a| a.imagem.clone()) {
                    Some(i) => img(i)
                        .max_w(px(560.))
                        .max_h(px(420.))
                        .object_fit(gpui::ObjectFit::Contain)
                        .into_any_element(),
                    None => div()
                        .size(px(240.))
                        .rounded(px(12.))
                        .bg(t.fundo_chip)
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(12.))
                        .child(icone(Icone::DocumentoCheio, px(72.), t.texto_secundario))
                        .child(
                            div()
                                .px(px(12.))
                                .text_center()
                                .child(a.as_ref().map(|a| a.nome.clone()).unwrap_or_default()),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(t.texto_secundario)
                                .child(
                                    a.as_ref()
                                        .map(|a| crate::telas::balao::tamanho(a.dados.len() as u64))
                                        .unwrap_or_default(),
                                ),
                        )
                        .into_any_element(),
                };
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(self.titulo(if n == 1 {
                                "Enviar arquivo".to_owned()
                            } else {
                                format!("Enviar {n} arquivos")
                            }))
                            .child(botao_icone("fechar-envio", Icone::Fechar, &t).on_click(
                                cx.listener(|z, _, _, cx| {
                                    z.dialogo = None;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(div().flex().justify_center().child(previa))
                    .when(n > 1, |d| {
                        d.child(
                            div()
                                .flex()
                                .justify_center()
                                .gap(px(8.))
                                .children((0..n).map(|i| {
                                    let nome = arquivos[i].nome.clone();
                                    div()
                                        .id(("miniatura-envio", i))
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .bg(if i == atual {
                                            t.fundo_chip_ativo
                                        } else {
                                            t.fundo_chip
                                        })
                                        .text_size(px(12.))
                                        .cursor_pointer()
                                        .child(nome)
                                        .on_click(cx.listener(move |z, _, _, cx| {
                                            if let Some(Dialogo::EnviarArquivos { atual, .. }) =
                                                z.dialogo.as_mut()
                                            {
                                                *atual = i;
                                            }
                                            cx.notify();
                                        }))
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .p(px(12.))
                                    .rounded(px(12.))
                                    .bg(t.fundo_compositor)
                                    .child(legenda),
                            )
                            .child(
                                div()
                                    .id("enviar-arquivos")
                                    .size(px(52.))
                                    .rounded_full()
                                    .bg(t.destaque)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .child(icone(Icone::Enviar, px(26.), t.texto_selo))
                                    .on_click(cx.listener(|z, _, w, cx| z.enviar_arquivos(w, cx))),
                            ),
                    );
                self.moldura(px(640.), conteudo, cx)
            }
            Dialogo::EnviarContatos { busca, escolhidos } => {
                let busca = busca.clone();
                let escolhidos = escolhidos.clone();
                let termo = busca.read(cx).texto().to_owned();
                let contatos = self.contatos.clone();
                let mut lista = div()
                    .id("lista-contatos")
                    .max_h(px(380.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col();
                for c in contatos {
                    let marcado = escolhidos.iter().any(|x| x.jid == c.jid);
                    let cc = c.clone();
                    lista = lista.child(self.linha_contato(&c, marcado, cx).on_click(cx.listener(
                        move |z, _, _, cx| {
                            if let Some(Dialogo::EnviarContatos { escolhidos, .. }) =
                                z.dialogo.as_mut()
                            {
                                if let Some(i) = escolhidos.iter().position(|x| x.jid == cc.jid) {
                                    escolhidos.remove(i);
                                } else {
                                    escolhidos.push(cc.clone());
                                }
                            }
                            cx.notify();
                        },
                    )));
                }
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(self.titulo("Enviar contatos"))
                    .child(crate::telas::lateral::caixa_busca(
                        &busca,
                        &t,
                        termo.is_empty(),
                    ))
                    .child(lista)
                    .child(self.botoes(cx, "Enviar", false, |z, _, cx| z.enviar_contatos(cx)));
                self.moldura(medida::DIALOGO, conteudo, cx)
            }
            Dialogo::Texto {
                titulo,
                campo,
                acao,
            } => {
                let (titulo, campo, acao) = (titulo.clone(), campo.clone(), acao.clone());
                let c2 = campo.clone();
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(self.titulo(titulo))
                    .child(
                        div()
                            .py(px(6.))
                            .border_b_2()
                            .border_color(t.destaque)
                            .text_size(px(16.))
                            .child(campo),
                    )
                    .child(self.botoes(cx, "OK", false, move |z, w, cx| {
                        let texto = c2.read(cx).texto().trim().to_owned();
                        z.dialogo = None;
                        acao(z, texto, w, cx);
                    }));
                self.moldura(medida::DIALOGO, conteudo, cx)
            }
            Dialogo::Opcoes {
                conversa,
                id,
                subtitulo,
                opcoes,
                marcada,
            } => {
                let (conversa, id, subtitulo, opcoes, marcada) = (
                    conversa.clone(),
                    id.clone(),
                    subtitulo.clone(),
                    opcoes.clone(),
                    *marcada,
                );
                let escolhida = marcada.and_then(|i| opcoes.get(i)).map(|o| o.id.clone());
                let enviar = botao_texto("ok", "Enviar", true, false, &t);
                let enviar = match escolhida {
                    Some(opcao) => enviar
                        .on_click(cx.listener(move |z, _, _, cx| {
                            z.dialogo = None;
                            z.escolher_opcao(conversa.clone(), id.clone(), opcao.clone(), cx);
                        }))
                        .into_any_element(),
                    None => enviar.opacity(0.45).into_any_element(),
                };
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(self.titulo("Escolha uma opção"))
                    .child(
                        div()
                            .mt(px(-8.))
                            .text_size(px(13.))
                            .text_color(t.texto_secundario)
                            .child(subtitulo),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .children(opcoes.iter().enumerate().map(|(i, o)| {
                                radio(("opcao", i), &o.titulo, marcada == Some(i), &t).on_click(
                                    cx.listener(move |z, _, _, cx| {
                                        if let Some(Dialogo::Opcoes { marcada, .. }) =
                                            z.dialogo.as_mut()
                                        {
                                            *marcada = Some(i);
                                        }
                                        cx.notify();
                                    }),
                                )
                            })),
                    )
                    .child(
                        div()
                            .pt(px(8.))
                            .flex()
                            .justify_end()
                            .gap(px(12.))
                            .child(
                                botao_texto("cancelar", "Cancelar", false, false, &t).on_click(
                                    cx.listener(|z, _, _, cx| {
                                        z.dialogo = None;
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(enviar),
                    );
                self.moldura(px(500.), conteudo, cx)
            }
            Dialogo::Convite { link, previa, erro } => {
                let (link, previa, erro) = (link.clone(), previa.clone(), erro.clone());
                let corpo: AnyElement = match (&previa, &erro) {
                    (_, Some(e)) => div()
                        .text_color(t.perigo)
                        .child(e.clone())
                        .into_any_element(),
                    (Some(p), _) => div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.))
                        .child(avatar(&p.nome, None, px(96.), true, &t))
                        .child(div().text_size(px(18.)).child(p.nome.clone()))
                        .child(
                            div()
                                .text_color(t.texto_secundario)
                                .child(format!("Grupo · {} membros", p.membros)),
                        )
                        .when(!p.descricao.is_empty(), |d| {
                            d.child(div().text_center().line_clamp(4).child(p.descricao.clone()))
                        })
                        .into_any_element(),
                    _ => div()
                        .text_color(t.texto_secundario)
                        .child("Consultando o convite…")
                        .into_any_element(),
                };
                let pode = previa.is_some();
                let aprovacao = previa.as_ref().is_some_and(|p| p.precisa_aprovacao);
                let conteudo = div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(self.titulo("Entrar no grupo"))
                    .child(corpo)
                    .when(pode, |d| {
                        d.child(self.botoes(
                            cx,
                            if aprovacao {
                                "Pedir para entrar"
                            } else {
                                "Entrar no grupo"
                            },
                            false,
                            move |z, _, cx| {
                                z.dialogo = None;
                                let l = link.clone();
                                z.chamar(
                                    cx,
                                    move |s| {
                                        s.enviar::<zap_api::Entrada>(
                                            "/api/convites/entrar",
                                            &serde_json::json!({ "link": l }),
                                        )
                                    },
                                    |z, r, cx| match r {
                                        Ok(e) if e.pendente => z.avisar(
                                            "Pedido enviado aos administradores do grupo",
                                            cx,
                                        ),
                                        Ok(e) => {
                                            z.carregar_conversas(cx);
                                            z.abrir(e.jid, cx);
                                        }
                                        Err(e) => z.avisar(e.to_string(), cx),
                                    },
                                );
                            },
                        ))
                    });
                self.moldura(px(440.), conteudo, cx)
            }
        }
    }
}

/// Linha com botão de rádio (diálogos de silenciar e temporárias).
fn radio(
    id: impl Into<gpui::ElementId>,
    rotulo: &str,
    marcado: bool,
    t: &crate::tema::Tema,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .h(px(40.))
        .flex()
        .items_center()
        .gap(px(16.))
        .cursor_pointer()
        .child(
            div()
                .size(px(20.))
                .rounded_full()
                .border_2()
                .border_color(if marcado {
                    t.destaque
                } else {
                    t.texto_secundario
                })
                .flex()
                .items_center()
                .justify_center()
                .when(marcado, |d| {
                    d.child(div().size(px(10.)).rounded_full().bg(t.destaque))
                }),
        )
        .child(rotulo.to_owned())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn temporizador_atual_vira_a_opcao_marcada() {
        assert_eq!(TEMPORARIAS[opcao_temporarias(604_800)].0, "7 dias");
        assert_eq!(TEMPORARIAS[opcao_temporarias(0)].0, "Desativadas");
        // Valor que o celular não oferece aqui cai em desativadas, sem pânico.
        assert_eq!(opcao_temporarias(3_600), 0);
    }
}

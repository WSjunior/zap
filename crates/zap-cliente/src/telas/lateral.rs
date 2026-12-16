//! Painel lateral: lista de conversas, busca, filtros, arquivadas, nova conversa e novo grupo (lev. §2).

use gpui::{
    AnyElement, Context, Entity, FontWeight, MouseButton, MouseDownEvent, SharedString, Window,
    div, prelude::*, px, uniform_list,
};
use jiff::Timestamp;

use zap_api::Contato;

use crate::api::{Conversa, ConversaExt};
use crate::app::{Lateral, Zap};
use crate::datas;
use crate::modelo::lista::{Filtro, TipoPrevia, previa};
use crate::tema::{Tema, fonte, medida};
use crate::ui::campo::CampoTexto;
use crate::ui::comum::{avatar, botao_icone, botao_icone_cor, chip, item_painel, secao};
use crate::ui::icone::{Icone, icone};

/// Cabeçalho de painel com seta de voltar e título (Arquivadas, Nova conversa...).
pub(crate) fn cabecalho_voltar(
    titulo: impl Into<SharedString>,
    t: &Tema,
    voltar: impl Fn(&mut Zap, &mut Window, &mut Context<Zap>) + 'static,
    cx: &mut Context<Zap>,
) -> impl IntoElement {
    div()
        .h(medida::CABECALHO)
        .flex_none()
        .px(px(16.))
        .flex()
        .items_center()
        .gap(px(20.))
        .child(
            botao_icone("voltar", Icone::Voltar, t)
                .on_click(cx.listener(move |z, _, w, cx| voltar(z, w, cx))),
        )
        .child(
            div()
                .text_size(fonte::TITULO_PAINEL)
                .font_weight(FontWeight::MEDIUM)
                .child(titulo.into()),
        )
}

/// Caixa de pesquisa arredondada com a lupa (lev. §2.2).
pub(crate) fn caixa_busca(campo: &Entity<CampoTexto>, t: &Tema, vazio: bool) -> impl IntoElement {
    div()
        .mx(px(12.))
        .my(px(6.))
        .h(px(40.))
        .px(px(14.))
        .rounded_full()
        .bg(t.fundo_busca)
        .flex()
        .items_center()
        .gap(px(12.))
        .child(icone(Icone::Pesquisar, px(20.), t.texto_secundario))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(15.))
                .child(campo.clone()),
        )
        .when(!vazio, |d| d.child(limpar_busca(campo, t)))
}

/// O X da busca: apaga o que foi digitado e deixa o cursor no campo, como no WhatsApp.
pub(crate) fn limpar_busca(campo: &Entity<CampoTexto>, t: &Tema) -> impl IntoElement {
    let campo = campo.clone();
    div()
        .id("limpar-busca")
        .flex_none()
        .cursor_pointer()
        .child(icone(Icone::Fechar, px(18.), t.texto_secundario))
        .on_click(move |_, window, cx| {
            campo.update(cx, |c, cx| c.limpar(cx));
            crate::ui::campo::focar(&campo, window, cx);
        })
}

impl Zap {
    pub(crate) fn render_lateral(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let corpo: AnyElement = match self.lateral {
            Lateral::Conversas | Lateral::Arquivadas => {
                self.render_conversas(window, cx).into_any_element()
            }
            Lateral::NovaConversa => self.render_nova_conversa(cx).into_any_element(),
            Lateral::NovoGrupo => self.render_novo_grupo(cx).into_any_element(),
            Lateral::NovoGrupoNome => self.render_nome_grupo(cx).into_any_element(),
            Lateral::Favoritas => self.render_favoritas(cx).into_any_element(),
            Lateral::Configuracoes(sub) => self
                .render_configuracoes(sub, window, cx)
                .into_any_element(),
            Lateral::Status => self.render_status(cx).into_any_element(),
            Lateral::Canais => self.render_canais(cx).into_any_element(),
            Lateral::Comunidades | Lateral::Ligacoes => {
                self.render_secundaria(cx).into_any_element()
            }
        };
        div()
            .id("lateral")
            .w(px(self.config.largura_lista))
            .min_w(px(300.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(t.fundo_lista)
            .child(corpo)
    }

    fn render_conversas(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let arquivadas = self.lateral == Lateral::Arquivadas;
        let termo = self.busca.read(cx).texto().to_owned();
        let buscando = termo.trim().chars().count() >= 2 && !arquivadas;
        let visiveis = self.visiveis(cx);
        let n = visiveis.len();
        let cabecalho: AnyElement = if arquivadas {
            cabecalho_voltar(
                "Arquivadas",
                &t,
                |z, w, cx| z.ir_lateral(Lateral::Conversas, w, cx),
                cx,
            )
            .into_any_element()
        } else {
            div()
                .h(medida::CABECALHO)
                .flex_none()
                .px(px(20.))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(fonte::TITULO_APP)
                        .font_weight(FontWeight::BOLD)
                        .text_color(if t.aparencia == crate::tema::Aparencia::Escuro {
                            t.texto
                        } else {
                            t.destaque
                        })
                        .child("WhatsApp"),
                )
                // Como no WhatsApp: os três pontos e, por último, o botão verde de nova conversa.
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            botao_icone_cor("menu-lista", Icone::MaisOpcoes, t.texto, &t).on_click(
                                cx.listener(|z, e: &gpui::ClickEvent, _, cx| {
                                    let pos = e.position();
                                    z.menu_principal(pos, cx);
                                }),
                            ),
                        )
                        .child(
                            div()
                                .id("nova-conversa")
                                .size(px(40.))
                                .flex_none()
                                .rounded_full()
                                .bg(t.destaque)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|d| d.opacity(0.9))
                                .child(icone(Icone::NovaConversa, px(24.), t.texto_selo))
                                .on_click(cx.listener(|z, _, w, cx| {
                                    z.ir_lateral(Lateral::NovaConversa, w, cx)
                                })),
                        ),
                )
                .into_any_element()
        };
        let filtros =
            div()
                .px(px(12.))
                .pb(px(8.))
                .flex()
                .gap(px(8.))
                .children(Filtro::TODOS.iter().map(|&f| {
                    chip(
                        SharedString::from(format!("filtro-{}", f.rotulo())),
                        f.rotulo(),
                        self.filtro == f,
                        &t,
                    )
                    .on_click(cx.listener(move |z, _, _, cx| {
                        z.filtro = f;
                        cx.notify();
                    }))
                }));
        let linha_arquivadas = (!arquivadas
            && !buscando
            && self.n_arquivadas > 0
            && self.filtro == Filtro::Tudo)
            .then(|| {
                div()
                    .id("abrir-arquivadas")
                    .h(px(52.))
                    .px(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(26.))
                    .cursor_pointer()
                    .hover(|d| d.bg(t.fundo_item_hover))
                    .child(icone(Icone::Arquivar, px(20.), t.destaque))
                    .child(
                        div()
                            .flex_1()
                            .text_size(fonte::TITULO_ITEM)
                            .child("Arquivadas"),
                    )
                    .child(
                        div()
                            .text_size(fonte::META_ITEM)
                            .text_color(t.destaque)
                            .child(self.n_arquivadas.to_string()),
                    )
                    .on_click(cx.listener(|z, _, w, cx| z.ir_lateral(Lateral::Arquivadas, w, cx)))
            });
        let lista: AnyElement = if n == 0 && !buscando {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.texto_secundario)
                .child(match self.filtro {
                    Filtro::NaoLidas => "Nenhuma conversa não lida",
                    Filtro::Favoritas => "Nenhuma conversa favorita",
                    Filtro::Grupos => "Nenhum grupo",
                    Filtro::Tudo if arquivadas => "Nenhuma conversa arquivada",
                    Filtro::Tudo => "Nenhuma conversa",
                })
                .into_any_element()
        } else if buscando {
            self.render_resultados_busca(visiveis, cx)
                .into_any_element()
        } else {
            uniform_list(
                "conversas",
                n,
                cx.processor(move |z, faixa: std::ops::Range<usize>, _w, cx| {
                    let lista = z.visiveis(cx);
                    faixa
                        .filter_map(|i| lista.get(i).cloned())
                        .map(|c| z.linha_conversa(&c, cx).into_any_element())
                        .collect::<Vec<_>>()
                }),
            )
            .flex_1()
            .px(px(8.))
            .into_any_element()
        };
        let faixa_chamada = self.render_faixa_chamada(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(cabecalho)
            .when_some(faixa_chamada, |d, f| d.child(f))
            .when(!arquivadas, |d| {
                d.child(caixa_busca(&self.busca, &t, termo.is_empty())).child(filtros)
            })
            .when(self.estado.recebendo && !arquivadas, |d| {
                d.child(crate::telas::conexao::faixa_recebendo(&t))
            })
            .when_some(linha_arquivadas, |d, l| d.child(l))
            .when(arquivadas, |d| {
                d.child(
                    div()
                        .px(px(32.))
                        .py(px(14.))
                        .text_size(px(13.))
                        .text_color(t.texto_secundario)
                        .child("Essas conversas continuam arquivadas quando você recebe novas mensagens."),
                )
            })
            .child(lista)
    }

    fn render_resultados_busca(
        &mut self,
        conversas: Vec<Conversa>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let contatos: Vec<Contato> = self
            .busca_contatos
            .iter()
            .filter(|c| !conversas.iter().any(|x| x.jid == c.jid))
            .cloned()
            .collect();
        let achados = self.busca_mensagens.clone();
        let fuso = self.fuso.clone();
        let agora = Timestamp::now();
        let mut col = div()
            .id("resultados")
            .flex_1()
            .px(px(8.))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if !conversas.is_empty() {
            col = col.child(secao("Conversas", &t));
            for c in &conversas {
                col = col.child(self.linha_conversa(c, cx));
            }
        }
        if !contatos.is_empty() {
            col = col.child(secao("Contatos", &t));
            for c in contatos {
                col = col.child(self.linha_contato(&c, false, cx).on_click(cx.listener(
                    move |z, _, w, cx| {
                        z.busca.update(cx, |b, cx| b.limpar(cx));
                        z.abrir(c.jid.clone(), cx);
                        crate::ui::campo::focar(&z.compositor, w, cx);
                    },
                )));
            }
        }
        if !achados.is_empty() {
            col = col.child(secao("Mensagens", &t));
            for (i, a) in achados.into_iter().enumerate() {
                let quando = datas::rotulo_da_lista(a.em, agora, &fuso);
                let autor = if a.de_mim {
                    "Você".to_owned()
                } else {
                    a.autor.clone()
                };
                col = col.child(
                    div()
                        .id(("achado", i))
                        .px(px(20.))
                        .py(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .cursor_pointer()
                        .hover(|d| d.bg(t.fundo_item_hover))
                        .border_b_1()
                        .border_color(t.divisoria)
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(fonte::TITULO_ITEM)
                                        .truncate()
                                        .child(a.conversa_nome.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(fonte::META_ITEM)
                                        .text_color(t.texto_secundario)
                                        .child(quando),
                                ),
                        )
                        .child(
                            div()
                                .text_size(fonte::PREVIA)
                                .text_color(t.texto_secundario)
                                .truncate()
                                .child(format!("{autor}: {}", a.texto)),
                        )
                        .on_click(cx.listener(move |z, _, _, cx| {
                            z.ir_para_mensagem(a.conversa.clone(), a.id.clone(), cx);
                        })),
                );
            }
        }
        if conversas.is_empty() && self.busca_contatos.is_empty() && self.busca_mensagens.is_empty()
        {
            col = col.child(
                div()
                    .p(px(40.))
                    .text_center()
                    .text_color(t.texto_secundario)
                    .child("Nenhuma conversa, contato ou mensagem encontrada"),
            );
        }
        col
    }

    /// Linha de conversa da lista (lev. §2.4): 72 px, avatar de 48 px.
    pub(crate) fn linha_conversa(
        &mut self,
        c: &Conversa,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = self.tema.clone();
        let agora = Timestamp::now();
        let ativa = self.aberta.as_ref().is_some_and(|a| a.jid == c.jid);
        let foto = self.foto(&c.jid, &c.foto_id, cx);
        let p = previa(c);
        let nao_lida = c.nao_lida();
        let quando = if c.ultima_em > 0 {
            datas::rotulo_da_lista(c.ultima_em, agora, &self.fuso)
        } else {
            String::new()
        };
        let digitando = self
            .aberta
            .as_ref()
            .filter(|a| a.jid == c.jid)
            .and_then(|a| {
                a.digitando.values().next().map(|(e, _)| {
                    if e == "gravando" {
                        "gravando áudio…"
                    } else {
                        "digitando…"
                    }
                })
            });
        let silenciada = c.silenciada(agora.as_second());
        let jid = c.jid.clone();
        let cc = c.clone();
        let tique = (c.ultima_de_mim
            && !c.ultima_apagada
            && !matches!(p.tipo, Some(TipoPrevia::Apagada | TipoPrevia::Chamada)))
        .then(|| tique(&c.ultima_estado, &t, px(18.)));
        let icone_tipo = p.tipo.map(|tp| {
            icone(
                match tp {
                    TipoPrevia::Foto => Icone::CameraCheio,
                    TipoPrevia::Video => Icone::VideoCheio,
                    TipoPrevia::Audio => Icone::MicrofoneCheio,
                    TipoPrevia::Documento => Icone::DocumentoCheio,
                    TipoPrevia::Figurinha => Icone::Figurinha,
                    TipoPrevia::Contato => Icone::Contato,
                    TipoPrevia::Enquete => Icone::Enquete,
                    TipoPrevia::Chamada => Icone::Ligacao,
                    TipoPrevia::Apagada => Icone::Bloquear,
                },
                px(16.),
                t.texto_secundario,
            )
        });
        div()
            .id(SharedString::from(format!("conversa-{}", c.jid)))
            .group("linha")
            .w_full()
            .h(medida::CELULA_LISTA)
            .px(px(12.))
            .rounded(px(10.))
            .flex()
            .items_center()
            .gap(px(14.))
            .cursor_pointer()
            .when(ativa, |d| d.bg(t.fundo_item_ativo))
            .when(!ativa, |d| d.hover(|d| d.bg(t.fundo_item_hover)))
            .child(avatar(
                &c.nome,
                foto,
                medida::AVATAR_LISTA,
                c.eh_grupo(),
                &t,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(2.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(fonte::TITULO_ITEM)
                                    .text_color(t.texto)
                                    .child(if c.nome.is_empty() {
                                        c.numero.clone()
                                    } else {
                                        c.nome.clone()
                                    }),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(fonte::META_ITEM)
                                    .when(nao_lida && !silenciada, |d| {
                                        d.text_color(t.destaque).font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .when(!(nao_lida && !silenciada), |d| {
                                        d.text_color(t.texto_secundario)
                                    })
                                    .child(quando),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(fonte::PREVIA)
                            .text_color(t.texto_secundario)
                            .when_some(digitando, |d, txt| {
                                d.child(div().flex_1().truncate().text_color(t.destaque).child(txt))
                            })
                            .when(digitando.is_none(), |d| {
                                d.when_some(tique, |d, tq| d.child(tq))
                                    .when_some(p.autor.clone(), |d, a| {
                                        d.child(div().flex_none().child(format!("{a}: ")))
                                    })
                                    .when_some(icone_tipo, |d, i| d.child(i))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .when(p.tipo == Some(TipoPrevia::Apagada), |d| {
                                                d.italic()
                                            })
                                            .child(p.texto.clone()),
                                    )
                            })
                            .when(silenciada, |d| {
                                d.child(icone(Icone::Silenciada, px(18.), t.texto_secundario))
                            })
                            .when(c.fixada_em != 0 && !c.arquivada, |d| {
                                d.child(icone(Icone::Fixada, px(18.), t.texto_secundario))
                            })
                            .when(nao_lida, |d| {
                                d.child(
                                    div()
                                        .min_w(px(20.))
                                        .h(px(20.))
                                        .px(px(6.))
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(if silenciada {
                                            t.texto_secundario
                                        } else {
                                            t.fundo_selo
                                        })
                                        .text_color(t.texto_selo)
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(if c.nao_lidas > 0 {
                                            c.nao_lidas.to_string()
                                        } else {
                                            String::new()
                                        }),
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("chevron-{}", c.jid)))
                                    .invisible()
                                    .group_hover("linha", |d| d.visible())
                                    .child(icone(Icone::Expandir, px(20.), t.texto_secundario))
                                    .on_mouse_down(MouseButton::Left, {
                                        let cc = cc.clone();
                                        cx.listener(move |z, e: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            z.menu_conversa(&cc, e.position, cx);
                                        })
                                    }),
                            ),
                    ),
            )
            .on_click(cx.listener(move |z, _, w, cx| {
                z.abrir(jid.clone(), cx);
                crate::ui::campo::focar(&z.compositor, w, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |z, e: &MouseDownEvent, _, cx| {
                    z.menu_conversa(&cc, e.position, cx)
                }),
            )
    }

    pub(crate) fn linha_contato(
        &mut self,
        c: &Contato,
        marcado: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = self.tema.clone();
        let foto_id = self
            .conversa(&c.jid)
            .map(|x| x.foto_id.clone())
            .unwrap_or_default();
        let foto = self.foto(&c.jid, &foto_id, cx);
        let nome = if c.nome.is_empty() {
            c.numero.clone()
        } else {
            c.nome.clone()
        };
        div()
            .id(SharedString::from(format!("contato-{}", c.jid)))
            .w_full()
            .h(medida::CELULA_LISTA)
            .px(px(12.))
            .rounded(px(10.))
            .flex()
            .items_center()
            .gap(px(14.))
            .cursor_pointer()
            .hover(|d| d.bg(t.fundo_item_hover))
            .child(avatar(&nome, foto, medida::AVATAR_LISTA, false, &t))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().text_size(fonte::TITULO_ITEM).child(nome))
                    .when(!c.numero.is_empty() && !c.nome.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(fonte::PREVIA)
                                .text_color(t.texto_secundario)
                                .child(format!("+{}", c.numero)),
                        )
                    }),
            )
            .when(marcado, |d| {
                d.child(icone(Icone::ConfirmarCirculo, px(22.), t.destaque))
            })
    }

    fn render_nova_conversa(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let vazio = self.busca.read(cx).texto().is_empty();
        let contatos = self.contatos.clone();
        let termo = self.busca.read(cx).texto().to_owned();
        let numero: String = termo.chars().filter(char::is_ascii_digit).collect();
        let mut col = div()
            .id("contatos")
            .flex_1()
            .px(px(8.))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if vazio {
            col = col
                .child(
                    item_painel(
                        "ir-novo-grupo",
                        Some(Icone::NovoGrupo),
                        "Novo grupo",
                        None,
                        &t,
                    )
                    .on_click(cx.listener(|z, _, w, cx| z.ir_lateral(Lateral::NovoGrupo, w, cx))),
                )
                .child(
                    item_painel(
                        "ir-convite",
                        Some(Icone::Link),
                        "Entrar por link de convite",
                        None,
                        &t,
                    )
                    .on_click(cx.listener(|z, _, w, cx| z.pedir_convite(w, cx))),
                )
                .child(secao("Contatos no WhatsApp", &t));
        }
        if numero.len() >= 8 && contatos.is_empty() {
            col = col.child(
                item_painel(
                    "conversar-numero",
                    Some(Icone::Contato),
                    format!("Conversar com +{numero}"),
                    Some("Número fora da agenda".into()),
                    &t,
                )
                .on_click(cx.listener(move |z, _, w, cx| {
                    z.conversar_com_numero(numero.clone(), false, w, cx)
                })),
            );
        }
        for c in contatos {
            col = col.child(self.linha_contato(&c, false, cx).on_click(cx.listener(
                move |z, _, w, cx| {
                    z.lateral = Lateral::Conversas;
                    z.busca.update(cx, |b, cx| b.limpar(cx));
                    z.abrir(c.jid.clone(), cx);
                    crate::ui::campo::focar(&z.compositor, w, cx);
                },
            )));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(cabecalho_voltar(
                "Nova conversa",
                &t,
                |z, w, cx| z.ir_lateral(Lateral::Conversas, w, cx),
                cx,
            ))
            .child(caixa_busca(&self.busca, &t, vazio))
            .child(col)
    }

    fn render_novo_grupo(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let vazio = self.busca.read(cx).texto().is_empty();
        let escolhidos = self.novo_grupo.clone();
        let contatos = self.contatos.clone();
        let mut col = div()
            .id("membros")
            .flex_1()
            .px(px(8.))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        for c in contatos {
            let marcado = escolhidos.iter().any(|x| x.jid == c.jid);
            col = col.child(self.linha_contato(&c, marcado, cx).on_click(cx.listener(
                move |z, _, _, cx| {
                    if let Some(i) = z.novo_grupo.iter().position(|x| x.jid == c.jid) {
                        z.novo_grupo.remove(i);
                    } else {
                        z.novo_grupo.push(c.clone());
                    }
                    cx.notify();
                },
            )));
        }
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(cabecalho_voltar(
                "Adicionar membros do grupo",
                &t,
                |z, w, cx| z.ir_lateral(Lateral::NovaConversa, w, cx),
                cx,
            ))
            .when(!escolhidos.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(16.))
                        .py(px(8.))
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(escolhidos.iter().enumerate().map(|(i, c)| {
                            let jid = c.jid.clone();
                            div()
                                .id(("escolhido", i))
                                .h(px(28.))
                                .pl(px(10.))
                                .pr(px(4.))
                                .rounded_full()
                                .bg(t.fundo_chip)
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(13.))
                                .child(if c.nome.is_empty() {
                                    c.numero.clone()
                                } else {
                                    c.nome.clone()
                                })
                                .child(icone(Icone::Fechar, px(16.), t.texto_secundario))
                                .cursor_pointer()
                                .on_click(cx.listener(move |z, _, _, cx| {
                                    z.novo_grupo.retain(|x| x.jid != jid);
                                    cx.notify();
                                }))
                        })),
                )
            })
            .child(caixa_busca(&self.busca, &t, vazio))
            .child(col)
            .when(!escolhidos.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(28.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            botao_redondo("avancar-grupo", Icone::ChevronDireita, &t).on_click(
                                cx.listener(|z, _, w, cx| {
                                    z.ir_lateral(Lateral::NovoGrupoNome, w, cx)
                                }),
                            ),
                        ),
                )
            })
    }

    fn render_nome_grupo(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(cabecalho_voltar(
                "Novo grupo",
                &t,
                |z, w, cx| z.ir_lateral(Lateral::NovoGrupo, w, cx),
                cx,
            ))
            .child(
                div().py(px(28.)).flex().justify_center().child(
                    div()
                        .size(px(200.))
                        .rounded_full()
                        .bg(t.fundo_chip)
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .text_color(t.texto_secundario)
                        .child(icone(Icone::GrupoCheio, px(80.), t.texto_secundario)),
                ),
            )
            .child(
                div()
                    .mx(px(30.))
                    .py(px(8.))
                    .border_b_2()
                    .border_color(t.destaque)
                    .text_size(px(16.))
                    .child(self.nome_grupo.clone()),
            )
            .child(
                div()
                    .mx(px(30.))
                    .mt(px(12.))
                    .text_size(px(13.))
                    .text_color(t.texto_secundario)
                    .child(format!("{} membros selecionados", self.novo_grupo.len())),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(28.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        botao_redondo("criar-grupo", Icone::Confirmar, &t)
                            .on_click(cx.listener(|z, _, w, cx| z.criar_grupo(w, cx))),
                    ),
            )
    }

    fn render_favoritas(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let favoritas = self.favoritas.clone();
        let fuso = self.fuso.clone();
        let agora = Timestamp::now();
        let mut col = div()
            .id("favoritas")
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if favoritas.is_empty() {
            col = col.child(
                div()
                    .p(px(40.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(16.))
                    .text_color(t.texto_secundario)
                    .child(icone(Icone::EstrelaContorno, px(64.), t.texto_secundario))
                    .child("Nenhuma mensagem favorita")
                    .child(div().text_center().text_size(px(13.)).child(
                        "Toque e segure qualquer mensagem para favoritá-la e encontrá-la depois.",
                    )),
            );
        }
        for (i, m) in favoritas.into_iter().enumerate() {
            let nome_conversa = self
                .conversa(&m.conversa)
                .map(|c| c.nome.clone())
                .unwrap_or_default();
            let autor = if m.de_mim {
                "Você".to_owned()
            } else {
                m.autor.clone()
            };
            let texto = if m.texto.is_empty() {
                crate::modelo::lista::rotulo_tipo(&m.tipo)
                    .map(|(_, r)| r.to_owned())
                    .unwrap_or_default()
            } else {
                m.texto.clone()
            };
            col = col.child(
                div()
                    .id(("favorita", i))
                    .px(px(20.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .cursor_pointer()
                    .hover(|d| d.bg(t.fundo_item_hover))
                    .border_b_1()
                    .border_color(t.divisoria)
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_size(px(13.))
                            .text_color(t.texto_secundario)
                            .child(format!("{autor} ▸ {nome_conversa}"))
                            .child(datas::rotulo_da_lista(m.em, agora, &fuso)),
                    )
                    .child(
                        div()
                            .p(px(8.))
                            .rounded(px(7.5))
                            .bg(if m.de_mim {
                                t.balao_saida
                            } else {
                                t.balao_entrada
                            })
                            .text_size(fonte::BALAO)
                            .child(texto),
                    )
                    .on_click(cx.listener(move |z, _, w, cx| {
                        z.lateral = Lateral::Conversas;
                        z.ir_para_mensagem(m.conversa.clone(), m.id.clone(), cx);
                        crate::ui::campo::focar(&z.compositor, w, cx);
                    })),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(cabecalho_voltar(
                "Mensagens favoritas",
                &t,
                |z, w, cx| z.ir_lateral(Lateral::Conversas, w, cx),
                cx,
            ))
            .child(col)
    }

    /// Menu dos três pontos da lista (lev. §2.1).
    fn menu_principal(&mut self, posicao: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        use crate::app::{ItemMenu, Menu, SubConfig};
        let mut itens = vec![
            ItemMenu::new("Novo grupo", |z, w, cx| {
                z.ir_lateral(Lateral::NovoGrupo, w, cx)
            })
            .icone(Icone::NovoGrupo),
            ItemMenu::new("Mensagens favoritas", |z, w, cx| {
                z.ir_lateral(Lateral::Favoritas, w, cx)
            })
            .icone(Icone::EstrelaContorno),
            ItemMenu::new("Selecionar conversas", |z, _, cx| {
                z.avisar("Use o botão direito em cada conversa", cx)
            })
            .icone(Icone::CaixaMarcada),
            ItemMenu::new("Marcar todas como lidas", |z, _, cx| {
                z.marcar_todas_lidas(cx)
            })
            .icone(Icone::MarcarLida),
            ItemMenu::new("Mensagens agendadas", |z, w, cx| {
                z.ir_lateral(Lateral::Configuracoes(SubConfig::Agendadas), w, cx)
            })
            .icone(Icone::Agenda),
            ItemMenu::new("Configurações", |z, w, cx| {
                z.ir_lateral(Lateral::Configuracoes(SubConfig::Raiz), w, cx)
            })
            .icone(Icone::Configuracoes)
            .separado(),
        ];
        // Os agendamentos de uma conta de agente ficam na principal.
        if self.conta_de_agente() {
            itens.retain(|i| i.rotulo != "Mensagens agendadas");
        }
        self.menu = Some(Menu {
            posicao,
            itens,
            reacoes: None,
        });
        cx.notify();
    }

    /// Abre a conversa com o número; com `dados`, já com o painel "Dados do contato" (o
    /// "Mostrar empresa" do cartão de contato).
    pub(crate) fn conversar_com_numero(
        &mut self,
        numero: String,
        dados: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.chamar(
            cx,
            move |s| {
                s.obter::<zap_api::SoJid>(&format!(
                    "/api/numero?n={}",
                    crate::api::codificar(&numero)
                ))
            },
            move |z, r, cx| match r {
                Ok(j) if !j.jid.is_empty() => {
                    z.lateral = Lateral::Conversas;
                    z.busca.update(cx, |b, cx| b.limpar(cx));
                    z.abrir(j.jid, cx);
                    if dados {
                        z.painel = Some(crate::app::Painel::Dados);
                    }
                }
                Ok(_) => z.avisar("Esse número não está no WhatsApp", cx),
                Err(e) => z.avisar(e.to_string(), cx),
            },
        );
        let _ = window;
    }

    pub(crate) fn pedir_convite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pedir_texto(
            "Link de convite (chat.whatsapp.com/…)",
            "",
            window,
            cx,
            |z, link, _, cx| {
                let l = link.clone();
                z.dialogo = Some(crate::app::Dialogo::Convite {
                    link: link.clone(),
                    previa: None,
                    erro: None,
                });
                z.chamar(
                    cx,
                    move |s| {
                        s.obter::<zap_api::PreviaConvite>(&format!(
                            "/api/convites?link={}",
                            crate::api::codificar(&l)
                        ))
                    },
                    |z, r, _| {
                        if let Some(crate::app::Dialogo::Convite { previa, erro, .. }) =
                            z.dialogo.as_mut()
                        {
                            match r {
                                Ok(p) => *previa = Some(p),
                                Err(e) => *erro = Some(e.to_string()),
                            }
                        }
                    },
                );
            },
        );
    }

    fn render_secundaria(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let (titulo, i, texto) = match self.lateral {
            Lateral::Status => (
                "Status",
                Icone::Status,
                "As atualizações de status dos seus contatos aparecem aqui.",
            ),
            Lateral::Canais => (
                "Canais",
                Icone::Canais,
                "Os canais que você segue aparecem aqui.",
            ),
            Lateral::Ligacoes => (
                "Ligações",
                Icone::Ligacoes,
                "Ligações não são suportadas pelo zapPessoal.",
            ),
            _ => ("Comunidades", Icone::Comunidades, ""),
        };
        let comunidades: Vec<Conversa> = if self.lateral == Lateral::Comunidades {
            let mut v: Vec<Conversa> = self
                .conversas
                .iter()
                .filter(|c| !c.comunidade.is_empty())
                .cloned()
                .collect();
            v.sort_by(|a, b| {
                a.comunidade_nome
                    .cmp(&b.comunidade_nome)
                    .then(b.eh_avisos.cmp(&a.eh_avisos))
            });
            v
        } else {
            Vec::new()
        };
        let mut col = div()
            .id("secundaria")
            .flex_1()
            .px(px(8.))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if self.lateral == Lateral::Comunidades {
            let mut atual = String::new();
            for c in comunidades {
                if c.comunidade != atual {
                    atual = c.comunidade.clone();
                    let (jid, nome) = (c.comunidade.clone(), c.comunidade_nome.clone());
                    col = col.child(
                        div()
                            .id(SharedString::from(format!("comunidade-{jid}")))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |z, e: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    z.abrir_comunidade(jid.clone(), nome.clone(), e.position, cx);
                                }),
                            )
                            .px(px(20.))
                            .pt(px(18.))
                            .pb(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .child(
                                div()
                                    .size(px(48.))
                                    .rounded(px(10.))
                                    .bg(t.fundo_chip)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icone(Icone::Comunidades, px(28.), t.texto_secundario)),
                            )
                            .child(
                                div()
                                    .text_size(fonte::TITULO_ITEM)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(if c.comunidade_nome.is_empty() {
                                        "Comunidade".to_owned()
                                    } else {
                                        c.comunidade_nome.clone()
                                    }),
                            ),
                    );
                }
                col = col.child(self.linha_conversa(&c, cx));
            }
            if atual.is_empty() {
                col = col.child(
                    div()
                        .p(px(40.))
                        .text_center()
                        .text_color(t.texto_secundario)
                        .child("Você não participa de nenhuma comunidade."),
                );
            }
        } else {
            col = col.child(
                div()
                    .p(px(40.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(16.))
                    .text_color(t.texto_secundario)
                    .child(icone(i, px(64.), t.texto_secundario))
                    .child(div().text_center().child(texto)),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(medida::CABECALHO)
                    .flex_none()
                    .px(px(20.))
                    .flex()
                    .items_center()
                    .text_size(fonte::TITULO_APP)
                    .font_weight(FontWeight::BOLD)
                    .child(titulo),
            )
            .child(col)
    }
}

/// Botão redondo verde flutuante (avançar/confirmar), 56 px.
pub(crate) fn botao_redondo(id: &'static str, i: Icone, t: &Tema) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(56.))
        .rounded_full()
        .bg(t.destaque)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .shadow_md()
        .child(icone(i, px(28.), gpui::white()))
}

/// Tiques de entrega (lev. §3.5): relógio, um tique, dois tiques, dois azuis.
pub(crate) fn tique(estado: &str, t: &Tema, tamanho: gpui::Pixels) -> impl IntoElement + use<> {
    let (i, cor) = match estado {
        "pendente" => (Icone::Pendente, t.meta_balao),
        "enviada" | "servidor" => (Icone::Enviada, t.meta_balao),
        "entregue" => (Icone::Entregue, t.meta_balao),
        "lida" | "tocada" => (Icone::Lida, t.tique_lido),
        "erro" => (Icone::Erro, t.perigo),
        _ => (Icone::Enviada, t.meta_balao),
    };
    icone(i, tamanho, cor)
}

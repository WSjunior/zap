//! Painel à direita: dados do contato/grupo, pesquisa na conversa, mídias e dados da mensagem (lev. §5).

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, MouseButton, MouseDownEvent, Pixels,
    Point, SharedString, Subscription, Window, div, img, prelude::*, px,
};

use jiff::Timestamp;
use zap_api::InfoGrupo;

use crate::api::ConversaExt;
use crate::app::{FotoAmpliada, ItemMenu, Menu, Painel, Zap};
use crate::datas;
use crate::modelo::grupo::{
    CliqueFoto, LIMITE_DESCRICAO, LIMITE_NOME, clique_foto, conferir_descricao, conferir_nome,
    pode_editar, restantes,
};
use crate::modelo::numero::{SEM_NOME, numero_do_participante, numero_exibido};
use crate::telas::lateral::caixa_busca;
use crate::telas::visual::e_pdf_da;
use crate::tema::{fonte, medida};
use crate::ui::campo::{CampoTexto, EventoCampo};
use crate::ui::comum::{avatar, botao_icone, girador, item_painel, secao, sublinhado};
use crate::ui::icone::{Icone, icone};

/// Lado da foto no alto de "Dados do contato" (medido no WhatsApp Web).
const FOTO_DADOS: f32 = 120.;

/// Quantos membros sem foto conhecida o painel do grupo manda buscar.
const FOTOS_DE_MEMBROS: usize = 50;

/// Nome ou descrição do grupo em edição no próprio lugar.
pub(crate) struct EdicaoGrupo {
    jid: String,
    descricao: bool,
    campo: Entity<CampoTexto>,
    salvando: bool,
    _assinatura: Subscription,
}

impl Zap {
    pub(crate) fn render_painel(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let Some(painel) = self.painel.clone() else {
            return div().into_any_element();
        };
        let (titulo, corpo): (&str, AnyElement) = match &painel {
            Painel::Dados => (
                if self
                    .aberta
                    .as_ref()
                    .is_some_and(|a| a.jid.ends_with("@g.us"))
                {
                    "Dados do grupo"
                } else {
                    "Dados do contato"
                },
                self.render_dados(cx).into_any_element(),
            ),
            Painel::Pesquisa => (
                "Pesquisar mensagens",
                self.render_pesquisa(cx).into_any_element(),
            ),
            Painel::Midias(cat) => (
                "Mídia, links e docs",
                self.render_midias(cat, cx).into_any_element(),
            ),
            Painel::Votos(m) => ("Dados da enquete", self.render_votos(m, cx)),
            Painel::DadosMensagem(m) => (
                "Dados da mensagem",
                self.render_dados_mensagem(m).into_any_element(),
            ),
        };
        let voltar_para_dados = matches!(painel, Painel::Midias(_));
        div()
            .id("painel")
            .w(medida::PAINEL_DIREITO)
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(t.fundo_lista)
            .border_l_1()
            .border_color(t.divisoria)
            .child(
                div()
                    .h(medida::CABECALHO)
                    .flex_none()
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(20.))
                    .child(
                        botao_icone(
                            "fechar-painel",
                            if voltar_para_dados {
                                Icone::Voltar
                            } else {
                                Icone::Fechar
                            },
                            &t,
                        )
                        .on_click(cx.listener(move |z, _, _, cx| {
                            z.painel = if voltar_para_dados {
                                Some(Painel::Dados)
                            } else {
                                None
                            };
                            cx.notify();
                        })),
                    )
                    .child(
                        div()
                            .text_size(fonte::TITULO_PAINEL)
                            .font_weight(FontWeight::MEDIUM)
                            .child(titulo),
                    ),
            )
            .child(
                div()
                    .id("painel-corpo")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(corpo),
            )
            .into_any_element()
    }

    fn render_dados(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let Some(a) = self.aberta.as_ref() else {
            return div();
        };
        let jid = a.jid.clone();
        let grupo = a.grupo.clone();
        let contato = a.contato.clone();
        let c = self.conversa(&jid).cloned().unwrap_or_default();
        let foto = self.foto(&jid, &c.foto_id, cx);
        let numero = jid.split('@').next().unwrap_or_default().to_owned();
        let nome = if !c.nome.is_empty() {
            c.nome.clone()
        } else {
            grupo
                .as_ref()
                .map(|g| g.nome.clone())
                .unwrap_or_else(|| format!("+{numero}"))
        };
        let agora = Timestamp::now();
        let mut col = div().flex().flex_col().pb(px(40.));
        // Cabeçalho como no WhatsApp: foto de 120, nome, número e os botões redondos.
        let tem_foto = foto.is_some();
        let ampliar = FotoAmpliada {
            jid: jid.clone(),
            foto_id: c.foto_id.clone(),
            nome: nome.clone(),
            grupo: grupo.is_some(),
        };
        let botoes = self.botoes_dos_dados(&jid, grupo.is_some(), cx);
        col = col.child(
            div()
                .pt(px(20.))
                .pb(px(24.))
                .px(px(20.))
                .flex()
                .flex_col()
                .items_center()
                .child({
                    let clique = grupo
                        .as_ref()
                        .map(|g| clique_foto(g, &c.foto_id))
                        .unwrap_or(CliqueFoto::Nada);
                    let pode = clique != CliqueFoto::Nada;
                    div()
                        .id("foto-dados")
                        .group("foto-dados")
                        .relative()
                        .size(px(FOTO_DADOS))
                        .rounded_full()
                        .overflow_hidden()
                        .when(pode || tem_foto, |d| d.cursor_pointer())
                        .child(avatar(&nome, foto, px(FOTO_DADOS), grupo.is_some(), &t))
                        .when(!pode && tem_foto, |d| {
                            d.on_click(cx.listener(move |z, _, _, cx| {
                                z.foto_ampliada = Some(ampliar.clone());
                                cx.notify();
                            }))
                        })
                        .when(pode, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    // O overflow_hidden do GPUI corta no retângulo, não no círculo.
                                    .rounded_full()
                                    .bg(gpui::black().opacity(0.45))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(4.))
                                    .text_size(px(11.))
                                    .text_center()
                                    .text_color(gpui::white())
                                    .invisible()
                                    .group_hover("foto-dados", |d| d.visible())
                                    .child(icone(Icone::Camera, px(22.), gpui::white()))
                                    .child("MUDAR FOTO")
                                    .child("DO GRUPO"),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |z, e: &MouseDownEvent, w, cx| match clique {
                                    CliqueFoto::Menu => z.menu_foto_grupo(e.position, cx),
                                    _ => z.trocar_foto_grupo(w, cx),
                                }),
                            )
                        })
                })
                .child(div().mt(px(10.)).max_w_full().child(self.nome_do_grupo(
                    &nome,
                    grupo.as_ref(),
                    cx,
                )))
                .child(
                    div()
                        .mt(px(10.))
                        .text_size(px(16.))
                        .text_color(t.texto_secundario)
                        .child(match &grupo {
                            Some(g) => format!("Grupo · {} membros", g.participantes.len()),
                            None => contato
                                .as_ref()
                                .filter(|c| !c.numero.is_empty())
                                .map(|c| format!("+{}", c.numero))
                                .unwrap_or_else(|| format!("+{numero}")),
                        }),
                )
                .child(botoes),
        );
        // Recado ou descrição.
        if let Some(g) = &grupo {
            col = col.child(self.descricao_do_grupo(g, cx));
        } else if let Some(ct) = &contato
            && !ct.recado.is_empty()
        {
            col = col.child(
                div()
                    .px(px(24.))
                    .py(px(14.))
                    .border_t_8()
                    .border_color(t.fundo_conversa)
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(t.texto_secundario)
                            .child("Recado"),
                    )
                    .child(div().pt(px(4.)).child(ct.recado.clone())),
            );
        }
        // Mídias.
        col = col.child(div().h(px(8.)).bg(t.fundo_conversa)).child(
            item_painel(
                "ir-midias",
                Some(Icone::Midia),
                "Mídia, links e docs",
                None,
                &t,
            )
            .on_click(cx.listener(|z, _, _, cx| {
                z.painel = Some(Painel::Midias("midia"));
                z.painel_midias.clear();
                z.carregar_midias("midia", cx);
                cx.notify();
            })),
        );
        let silenciada = c.silenciada(agora.as_second());
        let cc = c.clone();
        col = col
            .child(div().h(px(8.)).bg(t.fundo_conversa))
            .child(
                item_painel(
                    "dados-silenciar",
                    Some(Icone::Notificacoes),
                    if silenciada {
                        "Notificações silenciadas"
                    } else {
                        "Silenciar notificações"
                    },
                    None,
                    &t,
                )
                .on_click(cx.listener(move |z, _, _, cx| z.pedir_silenciar(&cc, cx))),
            )
            .child({
                let jid = jid.clone();
                let opcao = crate::telas::sobreposicao::opcao_temporarias(c.temporarias);
                item_painel(
                    "dados-temporarias",
                    Some(Icone::Temporarias),
                    "Mensagens temporárias",
                    Some(crate::telas::sobreposicao::TEMPORARIAS[opcao].0.into()),
                    &t,
                )
                .on_click(cx.listener(move |z, _, _, cx| {
                    z.dialogo = Some(crate::app::Dialogo::Temporarias {
                        jid: jid.clone(),
                        opcao,
                    });
                    cx.notify();
                }))
            })
            .child(item_painel(
                "dados-criptografia",
                Some(Icone::Cadeado),
                "Criptografia",
                Some("As mensagens são protegidas com a criptografia de ponta a ponta.".into()),
                &t,
            ));
        // Configurações do grupo (só admins), como em "Dados do grupo > Configurações do grupo".
        if let Some(g) = grupo.as_ref().filter(|g| g.sou_admin) {
            col = col
                .child(div().h(px(8.)).bg(t.fundo_conversa))
                .child(secao("Configurações do grupo", &t));
            for (chave, titulo, sub, ligado) in [
                (
                    "soAdminsEnviam",
                    "Só admins enviam mensagens",
                    "Os demais membros só leem",
                    g.so_admins_enviam,
                ),
                (
                    "soAdminsEditam",
                    "Só admins editam os dados do grupo",
                    "Nome, foto, descrição e mensagens temporárias",
                    g.so_admins_editam,
                ),
                (
                    "aprovacao",
                    "Aprovar novos membros",
                    "Quem entra pelo link espera a aprovação de um admin",
                    g.aprovacao,
                ),
            ] {
                let jid = jid.clone();
                col = col.child(linha_interruptor(chave, titulo, sub, ligado, &t).on_click(
                    cx.listener(move |z, _, _, cx| {
                        if let Some(g) = z.aberta.as_mut().and_then(|a| a.grupo.as_mut()) {
                            let campo = match chave {
                                "soAdminsEnviam" => &mut g.so_admins_enviam,
                                "soAdminsEditam" => &mut g.so_admins_editam,
                                _ => &mut g.aprovacao,
                            };
                            *campo = !ligado;
                        }
                        // Otimista: se o WhatsApp recusar, relê o grupo para o interruptor voltar.
                        let rota = format!(
                            "/api/conversas/{}/grupo/config",
                            crate::api::codificar(&jid)
                        );
                        let corpo = serde_json::json!({ chave: !ligado });
                        z.chamar(
                            cx,
                            move |s| s.enviar::<serde_json::Value>(&rota, &corpo),
                            |z, r, cx| {
                                if let Err(e) = r {
                                    z.avisar(e.to_string(), cx);
                                    z.recarregar_detalhes(cx);
                                }
                            },
                        );
                        cx.notify();
                    }),
                ));
            }
        }
        // Membros do grupo.
        if let Some(g) = &grupo {
            let sou_admin = g.sou_admin;
            col = col
                .child(div().h(px(8.)).bg(t.fundo_conversa))
                .child(secao(format!("{} membros", g.participantes.len()), &t));
            if sou_admin {
                col = col
                    .child(
                        item_painel(
                            "adicionar-membro",
                            Some(Icone::AdicionarPessoa),
                            "Adicionar membro",
                            None,
                            &t,
                        )
                        .on_click(cx.listener(|z, _, w, cx| {
                            z.novo_grupo.clear();
                            z.pedir_texto(
                                "Número do novo membro (com DDD)",
                                "",
                                w,
                                cx,
                                |z, numero, _, cx| {
                                    let n: String =
                                        numero.chars().filter(char::is_ascii_digit).collect();
                                    if let Some(jid) = z.aberta.as_ref().map(|a| a.jid.clone()) {
                                        z.alterar_membros(
                                            jid,
                                            "adicionar",
                                            vec![format!("{n}@s.whatsapp.net")],
                                            cx,
                                        );
                                    }
                                },
                            );
                        })),
                    )
                    .child(
                        item_painel(
                            "link-convite",
                            Some(Icone::Link),
                            "Convidar via link",
                            None,
                            &t,
                        )
                        .on_click(cx.listener(|z, _, _, cx| {
                            z.copiar_link_convite(cx);
                        })),
                    );
            }
            let mut participantes = g.participantes.clone();
            participantes.sort_by_key(|p| (!p.eu, !p.dono, !p.admin, p.nome.to_lowercase()));
            for (i, p) in participantes.into_iter().enumerate() {
                let nome_p = if p.eu {
                    "Você".to_owned()
                } else if p.nome.is_empty() {
                    numero_do_participante(&p).unwrap_or_else(|| SEM_NOME.to_owned())
                } else {
                    p.nome.clone()
                };
                let foto_id = self
                    .conversa(&p.jid)
                    .map(|c| c.foto_id.clone())
                    .unwrap_or_default();
                // Em grupo grande, só as primeiras pessoas sem foto conhecida: o serviço busca uma por segundo.
                let foto = if foto_id.is_empty() && i >= FOTOS_DE_MEMBROS {
                    None
                } else {
                    self.foto(&p.jid, &foto_id, cx)
                };
                let pj = p.clone();
                col = col.child(
                    div()
                        .id(SharedString::from(format!("membro-{}", p.jid)))
                        .h(px(64.))
                        .px(px(24.))
                        .flex()
                        .items_center()
                        .gap(px(14.))
                        .cursor_pointer()
                        .hover(|d| d.bg(t.fundo_item_hover))
                        .child(avatar(&nome_p, foto, px(40.), false, &t))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().truncate().child(nome_p))
                                .when(!p.eu && !p.nome.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(13.))
                                            .text_color(t.texto_secundario)
                                            .child(numero_do_participante(&p).unwrap_or_default()),
                                    )
                                }),
                        )
                        .when(p.admin || p.dono, |d| {
                            d.child(
                                div()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .bg(t.fundo_chip)
                                    .text_size(px(12.))
                                    .text_color(t.destaque)
                                    .child(if p.dono {
                                        "Criador do grupo"
                                    } else {
                                        "Admin do grupo"
                                    }),
                            )
                        })
                        .when(!p.eu, |d| {
                            d.on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |z, e: &MouseDownEvent, _, cx| {
                                    z.menu_membro(&pj, sou_admin, e.position, cx)
                                }),
                            )
                        }),
                );
            }
        }
        // Ações perigosas.
        col = col.child(div().h(px(8.)).bg(t.fundo_conversa));
        if grupo.is_some() && !c.saiu {
            let cc = c.clone();
            col = col.child(
                div()
                    .id("sair-grupo")
                    .h(px(56.))
                    .px(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(20.))
                    .cursor_pointer()
                    .text_color(t.perigo)
                    .hover(|d| d.bg(t.fundo_item_hover))
                    .child(icone(Icone::Sair, px(24.), t.perigo))
                    .child("Sair do grupo")
                    .on_click(cx.listener(move |z, _, _, cx| z.pedir_sair(&cc, cx))),
            );
        }
        if grupo.is_none() {
            let (j, n) = (jid.clone(), nome.clone());
            col = col.child(
                div()
                    .id("bloquear")
                    .h(px(56.))
                    .px(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(20.))
                    .cursor_pointer()
                    .text_color(t.perigo)
                    .hover(|d| d.bg(t.fundo_item_hover))
                    .child(icone(Icone::Bloquear, px(24.), t.perigo))
                    .child(format!("Bloquear {n}"))
                    .on_click(cx.listener(move |z, _, _, cx| {
                        z.pedir_bloquear(j.clone(), n.clone(), true, cx)
                    })),
            );
        }
        let cc = c.clone();
        col.child(
            div()
                .id("apagar-dados")
                .h(px(56.))
                .px(px(24.))
                .flex()
                .items_center()
                .gap(px(20.))
                .cursor_pointer()
                .text_color(t.perigo)
                .hover(|d| d.bg(t.fundo_item_hover))
                .child(icone(Icone::Apagar, px(24.), t.perigo))
                .child("Apagar conversa")
                .on_click(cx.listener(move |z, _, _, cx| z.pedir_apagar_conversa(&cc, cx))),
        )
    }

    fn menu_membro(
        &mut self,
        p: &zap_api::ParticipanteGrupo,
        sou_admin: bool,
        posicao: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        let mut itens = Vec::new();
        let jid = p.jid.clone();
        itens.push(
            ItemMenu::new(
                format!(
                    "Conversar com {}",
                    if p.nome.is_empty() {
                        numero_do_participante(p).unwrap_or_else(|| SEM_NOME.to_owned())
                    } else {
                        p.nome.clone()
                    }
                ),
                move |z, w, cx| {
                    z.menu = None;
                    z.abrir(jid.clone(), cx);
                    crate::ui::campo::focar(&z.compositor, w, cx);
                },
            )
            .icone(Icone::Conversas),
        );
        if sou_admin && !p.dono {
            let grupo = self
                .aberta
                .as_ref()
                .map(|a| a.jid.clone())
                .unwrap_or_default();
            let (g1, j1) = (grupo.clone(), p.jid.clone());
            itens.push(
                ItemMenu::new(
                    if p.admin {
                        "Remover como admin"
                    } else {
                        "Promover a admin do grupo"
                    },
                    {
                        let admin = p.admin;
                        move |z, _, cx| {
                            z.alterar_membros(
                                g1.clone(),
                                if admin { "rebaixar" } else { "promover" },
                                vec![j1.clone()],
                                cx,
                            )
                        }
                    },
                )
                .icone(if p.admin {
                    Icone::Rebaixar
                } else {
                    Icone::Promover
                }),
            );
            let (g2, j2) = (grupo, p.jid.clone());
            itens.push(
                ItemMenu::new("Remover", move |z, _, cx| {
                    z.alterar_membros(g2.clone(), "remover", vec![j2.clone()], cx)
                })
                .icone(Icone::RemoverPessoa)
                .perigo(),
            );
        }
        self.menu = Some(Menu {
            posicao,
            itens,
            reacoes: None,
        });
        cx.notify();
    }

    pub(crate) fn copiar_link_convite(&mut self, cx: &mut Context<Self>) {
        let Some(jid) = self.aberta.as_ref().map(|a| a.jid.clone()) else {
            return;
        };
        self.chamar(
            cx,
            move |s| {
                s.obter::<zap_api::LinkConvite>(&format!(
                    "/api/conversas/{}/convite",
                    crate::api::codificar(&jid)
                ))
            },
            |z, r, cx| match r {
                Ok(v) => {
                    let link = v.link;
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(link.clone()));
                    z.avisar(format!("Link copiado: {link}"), cx);
                }
                Err(e) => z.avisar(e.to_string(), cx),
            },
        );
    }

    // ---------- Edição do grupo no próprio lugar ----------

    fn editar_grupo(
        &mut self,
        descricao: bool,
        atual: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(jid) = self.aberta.as_ref().map(|a| a.jid.clone()) else {
            return;
        };
        let atual = atual.to_owned();
        let campo = cx.new(|cx| {
            let (limite, placeholder) = if descricao {
                (LIMITE_DESCRICAO, "Adicionar descrição do grupo")
            } else {
                (LIMITE_NOME, "Nome do grupo")
            };
            let mut c = CampoTexto::new(placeholder, descricao, cx).com_limite(limite);
            // Na descrição, Enter quebra a linha e Ctrl+Enter salva.
            c.enter_confirma = !descricao;
            c.edicao.definir(&atual);
            c
        });
        crate::ui::campo::focar(&campo, window, cx);
        let assinatura = cx.subscribe_in(&campo, window, |z, _, e, _, cx| match e {
            EventoCampo::Mudou => cx.notify(),
            EventoCampo::Confirmar => z.salvar_edicao_grupo(cx),
            EventoCampo::Cancelar => {
                z.edicao_grupo = None;
                cx.notify();
            }
            _ => {}
        });
        self.edicao_grupo = Some(EdicaoGrupo {
            jid,
            descricao,
            campo,
            salvando: false,
            _assinatura: assinatura,
        });
        cx.notify();
    }

    fn salvar_edicao_grupo(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.edicao_grupo.as_mut() else {
            return;
        };
        if e.salvando {
            return;
        }
        let Some(g) = self
            .aberta
            .as_ref()
            .filter(|a| a.jid == e.jid)
            .and_then(|a| a.grupo.clone())
        else {
            return;
        };
        let texto = e.campo.read(cx).texto().to_owned();
        let (jid, descricao) = (e.jid.clone(), e.descricao);
        let jid_resposta = jid.clone();
        let novo = if descricao {
            Ok(conferir_descricao(&texto, &g.descricao))
        } else {
            conferir_nome(&texto, &g.nome)
        };
        let novo = match novo {
            Err(aviso) => {
                self.avisar(aviso, cx);
                return;
            }
            Ok(None) => {
                self.edicao_grupo = None;
                cx.notify();
                return;
            }
            Ok(Some(n)) => n,
        };
        e.salvando = true;
        cx.notify();
        self.chamar(
            cx,
            move |s| {
                if descricao {
                    crate::rotas::descrever_grupo(s, &jid, &novo)
                } else {
                    crate::rotas::renomear_grupo(s, &jid, &novo)
                }
            },
            move |z, r, cx| match r {
                Ok(info) => {
                    z.edicao_grupo = None;
                    z.grupo_atualizado(&jid_resposta, info);
                }
                Err(e) => {
                    if let Some(ed) = z.edicao_grupo.as_mut() {
                        ed.salvando = false;
                    }
                    z.avisar(format!("Não foi possível salvar: {e}"), cx);
                }
            },
        );
    }

    /// Dados novos do grupo `jid`: o nome vai para a lista, e os dados para o painel só se a
    /// conversa aberta ainda for ele (a resposta pode chegar depois de trocar de conversa).
    fn grupo_atualizado(&mut self, jid: &str, info: InfoGrupo) {
        if let Some(c) = self.conversas.iter_mut().find(|c| c.jid == jid) {
            c.nome = info.nome.clone();
        }
        if let Some(a) = self.aberta.as_mut().filter(|a| a.jid == jid) {
            a.grupo = Some(info);
        }
    }

    /// Os botões redondos sob o número: Ligar e Vídeo (só conversa direta) e Pesquisar.
    fn botoes_dos_dados(&self, jid: &str, grupo: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.tema.clone();
        let botao = |id: &'static str, i: Icone, rotulo: &'static str| {
            div()
                .id(id)
                .w(px(76.))
                .h(px(72.))
                .px(px(8.))
                .rounded(px(8.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .child(
                    div()
                        .w(px(60.))
                        .h(px(48.))
                        .rounded_full()
                        .bg(t.fundo_chip)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icone(i, px(24.), t.texto)),
                )
                .child(div().text_size(px(12.)).text_color(t.texto).child(rotulo))
        };
        let direta = !grupo && (jid.ends_with("@s.whatsapp.net") || jid.ends_with("@lid"));
        let pode_ligar = direta && !self.conta_de_agente() && self.chamada.is_none();
        let j = jid.to_owned();
        div()
            .mt(px(8.))
            .px(px(16.))
            .flex()
            .justify_center()
            .when(pode_ligar, |d| {
                d.child(
                    botao("dados-ligar", Icone::Ligacoes, "Ligar").on_click(cx.listener(
                        move |z, _, _, cx| {
                            z.ligar_para(j.clone(), false, cx);
                        },
                    )),
                )
            })
            .when(pode_ligar, |d| {
                let j = jid.to_owned();
                d.child(
                    botao("dados-video", Icone::Video, "Vídeo").on_click(
                        cx.listener(move |z, _, _, cx| z.ligar_para(j.clone(), true, cx)),
                    ),
                )
            })
            .child(
                botao("dados-pesquisar", Icone::Pesquisar, "Pesquisar").on_click(cx.listener(
                    |z, _, w, cx| {
                        z.painel = Some(Painel::Pesquisa);
                        crate::ui::campo::focar(&z.painel_busca, w, cx);
                        cx.notify();
                    },
                )),
            )
            .into_any_element()
    }

    fn menu_foto_grupo(&mut self, posicao: Point<Pixels>, cx: &mut Context<Self>) {
        let ver = self.aberta.as_ref().map(|a| a.jid.clone()).and_then(|jid| {
            let c = self.conversa(&jid)?;
            Some(FotoAmpliada {
                nome: c.nome.clone(),
                foto_id: c.foto_id.clone(),
                jid,
                grupo: true,
            })
        });
        let mut itens = Vec::new();
        if let Some(f) = ver {
            itens.push(
                ItemMenu::new("Ver foto", move |z, _, cx| {
                    z.foto_ampliada = Some(f.clone());
                    cx.notify();
                })
                .icone(Icone::Visualizar),
            );
        }
        itens.extend([
            ItemMenu::new("Carregar foto", |z, w, cx| z.trocar_foto_grupo(w, cx))
                .icone(Icone::Camera),
            ItemMenu::new("Remover foto", |z, _, cx| {
                z.confirmar(
                    "Remover a foto do grupo?",
                    "O grupo fica com o ícone padrão para todos os membros.",
                    "Remover",
                    true,
                    |z, _, cx| z.remover_foto_grupo(cx),
                    cx,
                )
            })
            .icone(Icone::Apagar),
        ]);
        self.menu = Some(Menu {
            posicao,
            itens,
            reacoes: None,
        });
        cx.notify();
    }

    fn remover_foto_grupo(&mut self, cx: &mut Context<Self>) {
        let Some(jid) = self.aberta.as_ref().map(|a| a.jid.clone()) else {
            return;
        };
        self.avisar("Removendo a foto do grupo…", cx);
        let jid_resposta = jid.clone();
        self.chamar(
            cx,
            move |s| crate::rotas::remover_foto_grupo(s, &jid),
            move |z, r, cx| match r {
                Ok(info) => {
                    z.grupo_atualizado(&jid_resposta, info);
                    z.carregar_conversas(cx);
                    z.avisar("Foto do grupo removida", cx);
                }
                Err(e) => z.avisar(format!("Não foi possível remover: {e}"), cx),
            },
        );
    }

    /// Nome do grupo com o lápis (quem pode editar) ou o campo em edição com o contador.
    fn nome_do_grupo(
        &mut self,
        nome: &str,
        grupo: Option<&InfoGrupo>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        if let Some(e) = self.edicao_grupo.as_ref().filter(|e| !e.descricao) {
            // O campo do nome fica com a margem do painel, como no mock; o da descrição já está
            // dentro de uma seção com margem.
            let campo = self.campo_em_edicao(e.campo.clone(), e.salvando, LIMITE_NOME, px(17.), cx);
            return div().w_full().px(px(24.)).child(campo).into_any_element();
        }
        let pode = grupo.is_some_and(pode_editar);
        let atual = grupo
            .map(|g| g.nome.clone())
            .unwrap_or_else(|| nome.to_owned());
        div()
            .max_w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(24.))
                    .text_center()
                    .child(nome.to_owned()),
            )
            .when(pode, |d| {
                d.child(
                    div()
                        .id("editar-nome-grupo")
                        .flex_none()
                        .cursor_pointer()
                        .child(icone(Icone::Editar, px(20.), t.texto_secundario))
                        .on_click(
                            cx.listener(move |z, _, w, cx| z.editar_grupo(false, &atual, w, cx)),
                        ),
                )
            })
            .into_any_element()
    }

    /// Campo em edição: sublinhado verde, contador regressivo e o tique (ou o indicador).
    fn campo_em_edicao(
        &self,
        campo: Entity<CampoTexto>,
        salvando: bool,
        limite: usize,
        fonte_campo: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.tema;
        let resta = restantes(campo.read(cx).texto(), limite);
        let fim: AnyElement = if salvando {
            girador("salvando-grupo", px(20.), t.destaque, t)
        } else {
            div()
                .id("salvar-grupo")
                .cursor_pointer()
                .child(icone(Icone::Confirmar, px(24.), t.texto_secundario))
                .on_click(cx.listener(|z, _, _, cx| z.salvar_edicao_grupo(cx)))
                .into_any_element()
        };
        sublinhado(true, t)
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().flex_1().min_w_0().text_size(fonte_campo).child(campo))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(t.texto_secundario)
                    .child(resta.to_string()),
            )
            .child(fim)
            .into_any_element()
    }

    fn descricao_do_grupo(&mut self, g: &InfoGrupo, cx: &mut Context<Self>) -> AnyElement {
        let t = self.tema.clone();
        let pode = pode_editar(g);
        let descricao = g.descricao.clone();
        let criado = format!(
            "Grupo criado em {}",
            datas::dia_e_hora(g.criado_em, Timestamp::now(), &self.fuso)
        );
        let editando = self
            .edicao_grupo
            .as_ref()
            .filter(|e| e.descricao)
            .map(|e| (e.campo.clone(), e.salvando));
        let texto: AnyElement = match editando {
            Some((campo, salvando)) => {
                self.campo_em_edicao(campo, salvando, LIMITE_DESCRICAO, px(15.), cx)
            }
            None => div()
                .id("descricao-grupo")
                .when(pode, |d| d.cursor_pointer())
                .text_color(if descricao.is_empty() {
                    t.destaque
                } else {
                    t.texto
                })
                .child(if descricao.is_empty() {
                    "Adicionar descrição do grupo".to_owned()
                } else {
                    descricao.clone()
                })
                .when(pode, |d| {
                    d.on_click(
                        cx.listener(move |z, _, w, cx| z.editar_grupo(true, &descricao, w, cx)),
                    )
                })
                .into_any_element(),
        };
        div()
            .px(px(24.))
            .py(px(14.))
            .border_t_8()
            .border_color(t.fundo_conversa)
            .child(texto)
            .child(
                div()
                    .pt(px(6.))
                    .text_size(px(13.))
                    .text_color(t.texto_secundario)
                    .child(criado),
            )
            .into_any_element()
    }

    fn render_pesquisa(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let vazio = self.painel_busca.read(cx).texto().is_empty();
        let achados = self.painel_achados.clone();
        let fuso = self.fuso.clone();
        let agora = Timestamp::now();
        div()
            .flex()
            .flex_col()
            .child(caixa_busca(&self.painel_busca, &t, vazio))
            .when(achados.is_empty(), |d| {
                d.child(
                    div()
                        .p(px(40.))
                        .text_center()
                        .text_color(t.texto_secundario)
                        .child(if vazio {
                            "Pesquisar mensagens nesta conversa."
                        } else {
                            "Nenhuma mensagem encontrada."
                        }),
                )
            })
            .children(achados.into_iter().enumerate().map(|(i, a)| {
                let quando = datas::rotulo_da_lista(a.em, agora, &fuso);
                div()
                    .id(("achado-painel", i))
                    .px(px(24.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(t.divisoria)
                    .cursor_pointer()
                    .hover(|d| d.bg(t.fundo_item_hover))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(t.texto_secundario)
                            .child(quando),
                    )
                    .child(div().line_clamp(2).child(format!(
                        "{}{}",
                        if a.de_mim { "Você: " } else { "" },
                        a.texto
                    )))
                    .on_click(cx.listener(move |z, _, _, cx| {
                        z.ir_para_mensagem(a.conversa.clone(), a.id.clone(), cx)
                    }))
            }))
    }

    fn render_midias(
        &mut self,
        categoria: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let abas = [
            ("midia", "Mídia"),
            ("documentos", "Docs"),
            ("links", "Links"),
        ];
        let itens = self.painel_midias.clone();
        let mut grade = div().p(px(8.)).flex().flex_wrap().gap(px(4.));
        let mut lista = div().flex().flex_col();
        for m in itens.iter() {
            match categoria {
                "midia" => {
                    let mini = self.miniatura(m, cx);
                    let mm = m.clone();
                    grade = grade.child(
                        div()
                            .id(SharedString::from(format!("mid-{}", m.id)))
                            .size(px(128.))
                            .rounded(px(4.))
                            .overflow_hidden()
                            .bg(t.fundo_citacao)
                            .cursor_pointer()
                            .when_some(mini, |d, i| {
                                d.child(
                                    img(i)
                                        .size_full()
                                        .aspect_square()
                                        .object_fit(gpui::ObjectFit::Cover),
                                )
                            })
                            .when(m.tipo == "video", |d| {
                                d.child(icone(Icone::VideoCheio, px(18.), gpui::white()))
                            })
                            .on_click(cx.listener(move |z, _, _, cx| {
                                z.abrir_visualizador(&mm, cx);
                            })),
                    );
                }
                _ => {
                    let mm = m.clone();
                    let nome = m
                        .midia
                        .as_ref()
                        .map(|d| d.nome_arquivo.clone())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| m.texto.clone());
                    lista = lista.child(
                        div()
                            .id(SharedString::from(format!("item-{}", m.id)))
                            .px(px(24.))
                            .py(px(12.))
                            .flex()
                            .gap(px(12.))
                            .border_b_1()
                            .border_color(t.divisoria)
                            .cursor_pointer()
                            .hover(|d| d.bg(t.fundo_item_hover))
                            .child(icone(
                                if categoria == "links" {
                                    Icone::Link
                                } else {
                                    Icone::DocumentoCheio
                                },
                                px(28.),
                                t.texto_secundario,
                            ))
                            .child(div().flex_1().min_w_0().line_clamp(3).child(nome))
                            .on_click(cx.listener(move |z, _, _, cx| {
                                if categoria == "links" {
                                    if let Some((_, url)) =
                                        crate::modelo::formato::achar_links(&mm.texto)
                                            .into_iter()
                                            .next()
                                    {
                                        let url = if url.starts_with("http") {
                                            url
                                        } else {
                                            format!("https://{url}")
                                        };
                                        cx.open_url(&url);
                                    }
                                } else if mm.tipo == "documento" && e_pdf_da(&mm) {
                                    z.abrir_pdf(&mm, cx);
                                } else {
                                    z.abrir_midia(mm.clone(), false, cx);
                                }
                            })),
                    );
                }
            }
        }
        let vazio = itens.is_empty();
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .border_b_1()
                    .border_color(t.divisoria)
                    .children(abas.into_iter().map(|(id, rotulo)| {
                        let ativa = id == categoria;
                        div()
                            .id(id)
                            .flex_1()
                            .h(px(44.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_color(if ativa {
                                t.destaque
                            } else {
                                t.texto_secundario
                            })
                            .when(ativa, |d| d.border_b_2().border_color(t.destaque))
                            .child(rotulo)
                            .on_click(cx.listener(move |z, _, _, cx| {
                                z.painel = Some(Painel::Midias(id));
                                z.painel_midias.clear();
                                z.carregar_midias(id, cx);
                                cx.notify();
                            }))
                    })),
            )
            .when(vazio, |d| {
                d.child(
                    div()
                        .p(px(40.))
                        .text_center()
                        .text_color(t.texto_secundario)
                        .child(match categoria {
                            "midia" => "Nenhuma mídia",
                            "documentos" => "Nenhum documento",
                            _ => "Nenhum link",
                        }),
                )
            })
            .when(categoria == "midia", |d| d.child(grade))
            .when(categoria != "midia", |d| d.child(lista))
    }

    /// Recibos por participante (grupo): quem recebeu, leu ou ouviu a mensagem minha.
    pub(crate) fn carregar_recibos(&mut self, m: &crate::api::Mensagem, cx: &mut Context<Self>) {
        self.recibos = None;
        if !m.de_mim || !m.conversa.ends_with("@g.us") {
            return;
        }
        let id = m.id.clone();
        let rota = format!(
            "/api/conversas/{}/mensagens/{}/recibos",
            crate::api::codificar(&m.conversa),
            crate::api::codificar(&m.id)
        );
        self.chamar(
            cx,
            move |s| s.obter::<zap_api::ListaRecibos>(&rota),
            move |z, r, _| {
                if let Ok(l) = r {
                    z.recibos = Some((id, l.recibos));
                }
            },
        );
    }

    fn render_dados_mensagem(&self, m: &crate::api::Mensagem) -> impl IntoElement {
        let t = &self.tema;
        let agora = Timestamp::now();
        let estado = match m.estado.as_str() {
            "lida" | "tocada" => "Lida",
            "entregue" => "Entregue",
            "pendente" => "Pendente",
            _ => "Enviada",
        };
        let recibos = self
            .recibos
            .as_ref()
            .filter(|(id, r)| *id == m.id && !r.is_empty())
            .map(|(_, r)| r.clone());
        let mut col = div().flex().flex_col().child(
            div()
                .m(px(24.))
                .p(px(10.))
                .rounded(px(7.5))
                .bg(t.balao_saida)
                .child(if m.texto.is_empty() {
                    m.tipo.clone()
                } else {
                    m.texto.clone()
                }),
        );
        match recibos {
            // Em grupo, como o celular: "Lida por" e "Entregue a", cada um com a hora.
            Some(recibos) => {
                let (lidas, entregues) = separar_recibos(&recibos);
                for (titulo, estado_icone, lista) in [
                    ("Lida por", "lida", lidas),
                    ("Entregue a", "entregue", entregues),
                ] {
                    col = col.child(
                        div()
                            .px(px(24.))
                            .pt(px(16.))
                            .pb(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .text_color(t.texto_secundario)
                            .child(crate::telas::lateral::tique(estado_icone, t, px(18.)))
                            .child(titulo),
                    );
                    if lista.is_empty() {
                        col = col.child(
                            div()
                                .px(px(24.))
                                .py(px(6.))
                                .text_size(px(13.))
                                .text_color(t.texto_secundario)
                                .child("Ninguém ainda"),
                        );
                    }
                    for r in lista {
                        col = col.child(
                            div()
                                .px(px(24.))
                                .py(px(8.))
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .child(div().flex_1().min_w_0().truncate().child(
                                    if r.nome.is_empty() {
                                        numero_exibido(&r.participante)
                                            .unwrap_or_else(|| SEM_NOME.to_owned())
                                    } else {
                                        r.nome.clone()
                                    },
                                ))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .text_color(t.texto_secundario)
                                        .child(datas::dia_e_hora(r.em, agora, &self.fuso)),
                                ),
                        );
                    }
                }
            }
            None => {
                col = col.child(secao("Situação", t)).child(
                    div()
                        .px(px(24.))
                        .py(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(crate::telas::lateral::tique(&m.estado, t, px(20.)))
                        .child(estado),
                );
            }
        }
        col.child(secao("Enviada", t)).child(
            div()
                .px(px(24.))
                .py(px(10.))
                .child(datas::dia_e_hora(m.em, agora, &self.fuso)),
        )
    }
}

/// Linha com título, explicação e interruptor à direita.
fn linha_interruptor(
    chave: &'static str,
    titulo: &'static str,
    sub: &'static str,
    ligado: bool,
    t: &crate::tema::Tema,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(chave)
        .px(px(20.))
        .py(px(12.))
        .flex()
        .items_center()
        .gap(px(16.))
        .cursor_pointer()
        .hover(|d| d.bg(t.fundo_item_hover))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(titulo)
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(t.texto_secundario)
                        .child(sub),
                ),
        )
        .child(crate::ui::comum::interruptor((chave, 0usize), ligado, t))
}

/// Separa os recibos em lidos (lida ou tocada) e só entregues, cada grupo pela hora.
pub(crate) fn separar_recibos(
    recibos: &[zap_api::Recibo],
) -> (Vec<zap_api::Recibo>, Vec<zap_api::Recibo>) {
    let (mut lidas, mut entregues): (Vec<_>, Vec<_>) = recibos
        .iter()
        .cloned()
        .partition(|r| matches!(r.estado.as_str(), "lida" | "tocada"));
    lidas.sort_by_key(|r| r.em);
    entregues.sort_by_key(|r| r.em);
    (lidas, entregues)
}

#[cfg(test)]
mod testes {
    use super::*;
    use zap_api::Recibo;

    fn recibo(nome: &str, estado: &str, em: i64) -> Recibo {
        Recibo {
            participante: format!("{nome}@s.whatsapp.net"),
            nome: nome.into(),
            estado: estado.into(),
            em,
        }
    }

    #[test]
    fn ouvida_conta_como_lida_e_cada_lista_vai_pela_hora() {
        let (lidas, entregues) = separar_recibos(&[
            recibo("Ana", "lida", 30),
            recibo("Bia", "entregue", 20),
            recibo("Caio", "tocada", 10),
            recibo("Davi", "entregue", 5),
        ]);
        let nomes = |v: &[Recibo]| v.iter().map(|r| r.nome.clone()).collect::<Vec<_>>();
        assert_eq!(nomes(&lidas), ["Caio", "Ana"]);
        assert_eq!(nomes(&entregues), ["Davi", "Bia"]);
    }
}

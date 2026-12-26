//! Ações do usuário sobre conversas e mensagens: menus, diálogos e chamadas à API.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext as _, ClipboardItem, Context, PathPromptOptions, Pixels, Point, Window};
use jiff::Timestamp;
use serde_json::json;

use zap_api::{Armazenamento, Contato, ListaAgendamentos, PaginaMensagens};

use crate::api::{Conversa, ConversaExt, Mensagem, codificar};
use crate::app::{Arquivo, Dialogo, ItemMenu, Menu, Painel, Visualizador, Zap};
use crate::midia::audio::{Gravacao, para_wav};
use crate::ui::campo::{CampoTexto, EventoCampo};
use crate::ui::icone::Icone;

/// Opções do diálogo "Silenciar notificações" (lev. §4.3).
pub(crate) const SILENCIAR: [(&str, i64); 3] = [
    ("8 horas", 8 * 3600),
    ("1 semana", 7 * 86400),
    ("Sempre", -1),
];

/// Reações rápidas da barra acima do menu de mensagem.
pub(crate) const REACOES: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🙏"];

pub(crate) fn rota_conversa(jid: &str, resto: &str) -> String {
    format!("/api/conversas/{}/{resto}", codificar(jid))
}

fn rota_mensagem(m: &Mensagem, resto: &str) -> String {
    rota_da_mensagem(&m.conversa, &m.id, resto)
}

/// `/api/conversas/{conversa}/mensagens/{id}/{resto}`, com os dois codificados.
pub(crate) fn rota_da_mensagem(conversa: &str, id: &str, resto: &str) -> String {
    format!(
        "/api/conversas/{}/mensagens/{}/{resto}",
        codificar(conversa),
        codificar(id)
    )
}

impl Zap {
    // ---------- Conversa ----------

    pub(crate) fn alternar_lida(&mut self, c: &Conversa, cx: &mut Context<Self>) {
        let rota = rota_conversa(&c.jid, if c.nao_lida() { "lida" } else { "nao-lida" });
        self.acao(rota, json!({}), cx);
    }

    pub(crate) fn arquivar(&mut self, c: &Conversa, cx: &mut Context<Self>) {
        let sim = !c.arquivada;
        self.acao(rota_conversa(&c.jid, "arquivar"), json!({ "sim": sim }), cx);
        if sim && self.aberta.as_ref().is_some_and(|a| a.jid == c.jid) {
            self.fechar_conversa(cx);
        }
        self.avisar(
            if sim {
                "Conversa arquivada"
            } else {
                "Conversa desarquivada"
            },
            cx,
        );
    }

    pub(crate) fn fixar(&mut self, c: &Conversa, cx: &mut Context<Self>) {
        let sim = c.fixada_em == 0;
        if sim && self.conversas.iter().filter(|c| c.fixada_em != 0).count() >= 3 {
            self.avisar("Você só pode fixar até 3 conversas", cx);
            return;
        }
        self.acao(rota_conversa(&c.jid, "fixar"), json!({ "sim": sim }), cx);
    }

    pub(crate) fn favoritar_conversa(&mut self, c: &Conversa, cx: &mut Context<Self>) {
        self.acao(
            rota_conversa(&c.jid, "favorita"),
            json!({ "sim": !c.favorita }),
            cx,
        );
    }

    pub(crate) fn pedir_silenciar(&mut self, c: &Conversa, cx: &mut Context<Self>) {
        if c.silenciada(Timestamp::now().as_second()) {
            self.silenciar(c.jid.clone(), 0, cx);
        } else {
            self.dialogo = Some(Dialogo::Silenciar {
                jid: c.jid.clone(),
                opcao: 0,
            });
        }
        self.menu = None;
        cx.notify();
    }

    pub(crate) fn silenciar(&mut self, jid: String, ate: i64, cx: &mut Context<Self>) {
        let ate = if ate > 0 {
            Timestamp::now().as_second() + ate
        } else {
            ate
        };
        self.acao(rota_conversa(&jid, "silenciar"), json!({ "ate": ate }), cx);
    }

    pub(crate) fn confirmar(
        &mut self,
        titulo: impl Into<gpui::SharedString>,
        texto: impl Into<gpui::SharedString>,
        botao: impl Into<gpui::SharedString>,
        perigo: bool,
        acao: impl Fn(&mut Zap, &mut Window, &mut Context<Zap>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.dialogo = Some(Dialogo::Confirmar {
            titulo: titulo.into(),
            texto: texto.into(),
            botao: botao.into(),
            perigo,
            acao: Rc::new(acao),
        });
        cx.notify();
    }

    pub(crate) fn pedir_limpar(&mut self, c: &Conversa, cx: &mut Context<Self>) {
        let jid = c.jid.clone();
        self.confirmar(
            "Limpar esta conversa?",
            "As mensagens serão apagadas deste aparelho e dos outros aparelhos conectados.",
            "Limpar conversa",
            true,
            move |z, _, cx| {
                z.acao(rota_conversa(&jid, "limpar"), json!({}), cx);
                if let Some(a) = z.aberta.as_mut().filter(|a| a.jid == jid) {
                    a.mensagens.clear();
                    a.linhas.clear();
                    a.lista.reset(0);
                }
            },
            cx,
        );
    }

    pub(crate) fn pedir_apagar_conversa(&mut self, c: &Conversa, cx: &mut Context<Self>) {
        let jid = c.jid.clone();
        self.confirmar(
            format!("Apagar conversa com \"{}\"?", c.nome),
            "A conversa será apagada deste aparelho e dos outros aparelhos conectados.",
            "Apagar conversa",
            true,
            move |z, _, cx| {
                z.acao(rota_conversa(&jid, "apagar"), json!({}), cx);
                if z.aberta.as_ref().is_some_and(|a| a.jid == jid) {
                    z.fechar_conversa(cx);
                }
            },
            cx,
        );
    }

    pub(crate) fn pedir_sair(&mut self, c: &Conversa, cx: &mut Context<Self>) {
        let jid = c.jid.clone();
        self.confirmar(
            format!("Sair do grupo \"{}\"?", c.nome),
            "Você não receberá mais mensagens deste grupo.",
            "Sair do grupo",
            true,
            move |z, _, cx| z.acao(rota_conversa(&jid, "sair"), json!({}), cx),
            cx,
        );
    }

    pub(crate) fn pedir_bloquear(
        &mut self,
        jid: String,
        nome: String,
        bloquear: bool,
        cx: &mut Context<Self>,
    ) {
        let (titulo, botao) = if bloquear {
            (format!("Bloquear {nome}?"), "Bloquear")
        } else {
            (format!("Desbloquear {nome}?"), "Desbloquear")
        };
        self.confirmar(
            titulo,
            if bloquear {
                "Contatos bloqueados não poderão ligar ou enviar mensagens para você."
            } else {
                "Este contato poderá voltar a ligar e enviar mensagens para você."
            },
            botao,
            bloquear,
            move |z, _, cx| {
                z.acao(
                    "/api/bloqueados".into(),
                    json!({ "jid": jid, "bloquear": bloquear }),
                    cx,
                );
                z.recarregar_detalhes(cx);
            },
            cx,
        );
    }

    pub(crate) fn marcar_todas_lidas(&mut self, cx: &mut Context<Self>) {
        self.acao("/api/marcar-todas".into(), json!({}), cx);
        self.menu = None;
    }

    /// Menu de contexto de uma conversa da lista (lev. §2.3).
    pub(crate) fn menu_conversa(
        &mut self,
        c: &Conversa,
        posicao: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let agora = Timestamp::now().as_second();
        let mut itens = Vec::new();
        let cc = c.clone();
        itens.push(
            ItemMenu::new(
                if c.arquivada {
                    "Desarquivar conversa"
                } else {
                    "Arquivar conversa"
                },
                move |z, _, cx| z.arquivar(&cc, cx),
            )
            .icone(if c.arquivada {
                Icone::Desarquivar
            } else {
                Icone::Arquivar
            }),
        );
        let cc = c.clone();
        itens.push(
            ItemMenu::new(
                if c.silenciada(agora) {
                    "Reativar notificações"
                } else {
                    "Silenciar notificações"
                },
                move |z, _, cx| z.pedir_silenciar(&cc, cx),
            )
            .icone(Icone::Silenciada),
        );
        if !c.arquivada {
            let cc = c.clone();
            itens.push(
                ItemMenu::new(
                    if c.fixada_em != 0 {
                        "Desafixar conversa"
                    } else {
                        "Fixar conversa"
                    },
                    move |z, _, cx| z.fixar(&cc, cx),
                )
                .icone(if c.fixada_em != 0 {
                    Icone::Desafixar
                } else {
                    Icone::Fixada
                }),
            );
        }
        let cc = c.clone();
        itens.push(
            ItemMenu::new(
                if c.nao_lida() {
                    "Marcar como lida"
                } else {
                    "Marcar como não lida"
                },
                move |z, _, cx| z.alternar_lida(&cc, cx),
            )
            .icone(if c.nao_lida() {
                Icone::MarcarLida
            } else {
                Icone::MarcarNaoLida
            }),
        );
        let cc = c.clone();
        itens.push(
            ItemMenu::new(
                if c.favorita {
                    "Remover dos favoritos"
                } else {
                    "Adicionar aos favoritos"
                },
                move |z, _, cx| z.favoritar_conversa(&cc, cx),
            )
            .icone(if c.favorita {
                Icone::SemEstrela
            } else {
                Icone::EstrelaContorno
            }),
        );
        if !c.eh_grupo() {
            let (jid, nome) = (c.jid.clone(), c.nome.clone());
            itens.push(
                ItemMenu::new("Bloquear", move |z, _, cx| {
                    z.pedir_bloquear(jid.clone(), nome.clone(), true, cx)
                })
                .icone(Icone::Bloquear)
                .separado(),
            );
        }
        let cc = c.clone();
        itens.push(
            ItemMenu::new("Limpar conversa", move |z, _, cx| z.pedir_limpar(&cc, cx))
                .icone(Icone::Cancelar)
                .separado(),
        );
        let cc = c.clone();
        itens.push(
            ItemMenu::new("Apagar conversa", move |z, _, cx| {
                z.pedir_apagar_conversa(&cc, cx)
            })
            .icone(Icone::Apagar)
            .perigo(),
        );
        if c.eh_grupo() && !c.saiu {
            let cc = c.clone();
            itens.push(
                ItemMenu::new("Sair do grupo", move |z, _, cx| z.pedir_sair(&cc, cx))
                    .icone(Icone::Sair)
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

    // ---------- Mensagem ----------

    pub(crate) fn responder(&mut self, m: Mensagem, window: &mut Window, cx: &mut Context<Self>) {
        self.resposta = Some(m);
        self.menu = None;
        crate::ui::campo::focar(&self.compositor, window, cx);
        cx.notify();
    }

    pub(crate) fn reagir(&mut self, m: &Mensagem, emoji: &str, cx: &mut Context<Self>) {
        // Mesma reação de novo tira a reação (como no WhatsApp).
        let eu = &self.estado.eu;
        let ja = m
            .reacoes
            .iter()
            .any(|r| r.emoji == emoji && (r.remetente == *eu || r.remetente.is_empty()));
        let emoji = if ja { "" } else { emoji };
        self.acao(rota_mensagem(m, "reagir"), json!({ "emoji": emoji }), cx);
        self.config.usar_emoji(emoji);
        self.menu = None;
        cx.notify();
    }

    pub(crate) fn copiar(&mut self, m: &Mensagem, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(m.texto.clone()));
        self.menu = None;
        self.avisar("Mensagem copiada", cx);
    }

    pub(crate) fn estrelar(&mut self, m: &Mensagem, cx: &mut Context<Self>) {
        let sim = !m.favorita;
        self.acao(rota_mensagem(m, "favoritar"), json!({ "sim": sim }), cx);
        if let Some(a) = self.aberta.as_mut()
            && let Some(i) = a.indice_de(&m.id)
        {
            a.mensagens[i].favorita = sim;
        }
        if let Some(x) = self
            .visualizador
            .as_mut()
            .and_then(|v| v.itens.iter_mut().find(|x| x.id == m.id))
        {
            x.favorita = sim;
        }
        self.menu = None;
        cx.notify();
    }

    pub(crate) fn pedir_apagar(&mut self, msgs: Vec<Mensagem>, cx: &mut Context<Self>) {
        self.menu = None;
        self.dialogo = Some(Dialogo::Apagar { msgs });
        cx.notify();
    }

    /// Apaga para todos (revoga) ou só neste aparelho.
    pub(crate) fn apagar(&mut self, msgs: Vec<Mensagem>, para_todos: bool, cx: &mut Context<Self>) {
        for m in &msgs {
            self.acao(
                rota_mensagem(m, "apagar"),
                json!({ "paraMim": !para_todos }),
                cx,
            );
        }
        if !para_todos && let Some(a) = self.aberta.as_mut() {
            let ids: HashSet<&str> = msgs.iter().map(|m| m.id.as_str()).collect();
            a.mensagens.retain(|m| !ids.contains(m.id.as_str()));
            self.remontar(cx);
            if let Some(a) = self.aberta.as_ref() {
                a.lista.reset(a.linhas.len());
            }
        }
        self.selecao = None;
        self.dialogo = None;
        cx.notify();
    }

    pub(crate) fn pedir_encaminhar(
        &mut self,
        conversa: String,
        ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let busca =
            cx.new(|cx| CampoTexto::new("Pesquisar nome, número ou @nomedeusuário", false, cx));
        let mensagem = cx.new(|cx| CampoTexto::new("Adicione uma mensagem", false, cx));
        for campo in [&busca, &mensagem] {
            let sub = cx.subscribe_in(campo, window, |z, campo, e, _, cx| match e {
                EventoCampo::Mudou => cx.notify(),
                EventoCampo::Cancelar => {
                    z.dialogo = None;
                    cx.notify();
                }
                // O Enter na mensagem envia, como o botão verde.
                EventoCampo::Confirmar => {
                    if matches!(&z.dialogo, Some(Dialogo::Encaminhar { mensagem, .. }) if mensagem == campo)
                    {
                        z.encaminhar(cx);
                    }
                }
                _ => {}
            });
            self.assinaturas.push(sub);
        }
        crate::ui::campo::focar(&busca, window, cx);
        self.menu = None;
        self.dialogo = Some(Dialogo::Encaminhar {
            conversa,
            ids,
            busca,
            mensagem,
            escolhidos: Vec::new(),
        });
        cx.notify();
    }

    pub(crate) fn encaminhar(&mut self, cx: &mut Context<Self>) {
        let Some(Dialogo::Encaminhar {
            conversa,
            ids,
            mensagem,
            escolhidos,
            ..
        }) = self.dialogo.take()
        else {
            return;
        };
        if escolhidos.is_empty() {
            return;
        }
        let texto = mensagem.read(cx).texto().to_owned();
        let n = escolhidos.len();
        self.selecao = None;
        self.chamar(
            cx,
            move |s| crate::rotas::encaminhar(s, &conversa, &ids, &escolhidos, &texto),
            move |z, r, cx| match r {
                Ok(()) => z.avisar(
                    if n == 1 {
                        "Mensagem encaminhada".into()
                    } else {
                        format!("Encaminhada para {n} conversas")
                    },
                    cx,
                ),
                Err(e) => z.avisar(e.to_string(), cx),
            },
        );
    }

    pub(crate) fn votar(&mut self, m: &Mensagem, opcao: &str, cx: &mut Context<Self>) {
        let Some(enquete) = m.midia.as_ref().and_then(|d| d.enquete.as_ref()) else {
            return;
        };
        let eu = &self.estado.eu;
        let mut minhas: Vec<String> = m
            .votos
            .iter()
            .find(|v| v.votante == *eu)
            .map(|v| v.opcoes.clone())
            .unwrap_or_default();
        if minhas.iter().any(|o| o == opcao) {
            minhas.retain(|o| o != opcao);
        } else if enquete.multipla {
            minhas.push(opcao.to_owned());
        } else {
            minhas = vec![opcao.to_owned()];
        }
        self.acao(rota_mensagem(m, "votar"), json!({ "opcoes": minhas }), cx);
    }

    /// Menu de contexto de uma mensagem (lev. §4.4), com a barra de reações acima.
    /// O menu do balão: o da mensagem, ou o do álbum, que vale para todas as mídias dele.
    pub(crate) fn menu_do_balao(
        &mut self,
        m: &Mensagem,
        itens: &[Mensagem],
        posicao: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        match itens.first() {
            Some(primeira) => self.menu_album(m, primeira, itens, posicao, cx),
            None => self.menu_mensagem(m, posicao, cx),
        }
    }

    fn menu_album(
        &mut self,
        album: &Mensagem,
        primeira: &Mensagem,
        itens: &[Mensagem],
        posicao: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<String> = itens.iter().map(|m| m.id.clone()).collect();
        let mm = primeira.clone();
        let mut menu = vec![
            ItemMenu::new("Responder", move |z, w, cx| z.responder(mm.clone(), w, cx))
                .icone(Icone::Responder),
        ];
        if !album.texto.is_empty() {
            let mm = album.clone();
            menu.push(
                ItemMenu::new("Copiar", move |z, _, cx| z.copiar(&mm, cx)).icone(Icone::Copiar),
            );
        }
        let todas = itens.to_vec();
        menu.push(
            ItemMenu::new("Baixar tudo", move |z, _, cx| {
                z.menu = None;
                for m in &todas {
                    z.abrir_midia(m.clone(), true, cx);
                }
            })
            .icone(Icone::Baixar),
        );
        let (conversa, encaminhar) = (album.conversa.clone(), ids.clone());
        menu.push(
            ItemMenu::new("Encaminhar tudo", move |z, w, cx| {
                z.pedir_encaminhar(conversa.clone(), encaminhar.clone(), w, cx)
            })
            .icone(Icone::EncaminharMenu),
        );
        // Com uma já favorita, o menu desfaz as que são; sem nenhuma, marca todas.
        let mudar: Vec<Mensagem> = itens
            .iter()
            .filter(|m| m.favorita == album.favorita)
            .cloned()
            .collect();
        let (rotulo, icone) = if album.favorita {
            ("Desfavoritar tudo", Icone::SemEstrela)
        } else {
            ("Favoritar tudo", Icone::EstrelaContorno)
        };
        menu.push(
            ItemMenu::new(rotulo, move |z, _, cx| {
                for m in &mudar {
                    z.estrelar(m, cx);
                }
            })
            .icone(icone),
        );
        menu.push(
            ItemMenu::new("Selecionar", move |z, _, cx| {
                z.selecao = Some(ids.iter().cloned().collect());
                z.encaminhando = false;
                z.menu = None;
                cx.notify();
            })
            .icone(Icone::CaixaMarcada)
            .separado(),
        );
        let todas = itens.to_vec();
        menu.push(
            ItemMenu::new("Apagar tudo", move |z, _, cx| {
                z.pedir_apagar(todas.clone(), cx)
            })
            .icone(Icone::Apagar)
            .perigo(),
        );
        self.menu = Some(Menu {
            posicao,
            itens: menu,
            reacoes: Some(primeira.clone()),
        });
        cx.notify();
    }

    pub(crate) fn menu_mensagem(
        &mut self,
        m: &Mensagem,
        posicao: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let agora = Timestamp::now().as_second();
        let mut itens = Vec::new();
        // A linha de ligação não existe no WhatsApp: só selecionar e apagar daqui.
        let chamada = m.tipo == "chamada";
        if m.de_mim && !chamada {
            let mm = m.clone();
            itens.push(
                ItemMenu::new("Dados da mensagem", move |z, _, cx| {
                    z.painel = Some(Painel::DadosMensagem(Box::new(mm.clone())));
                    z.carregar_recibos(&mm, cx);
                    z.menu = None;
                    cx.notify();
                })
                .icone(Icone::Info),
            );
        }
        if !m.apagada && !chamada {
            let mm = m.clone();
            itens.push(
                ItemMenu::new("Responder", move |z, w, cx| z.responder(mm.clone(), w, cx))
                    .icone(Icone::Responder),
            );
        }
        if !m.texto.is_empty() && !m.apagada && !chamada {
            let mm = m.clone();
            itens.push(
                ItemMenu::new("Copiar", move |z, _, cx| z.copiar(&mm, cx)).icone(Icone::Copiar),
            );
        }
        if m.midia.as_ref().is_some_and(|x| x.baixavel) && !m.apagada {
            let mm = m.clone();
            itens.push(
                ItemMenu::new("Baixar", move |z, _, cx| {
                    z.menu = None;
                    z.abrir_midia(mm.clone(), true, cx)
                })
                .icone(Icone::Baixar),
            );
        }
        if !m.apagada && !chamada {
            let id = m.id.clone();
            itens.push(
                // Como no WhatsApp: entra na seleção com a mensagem marcada; a seta da barra abre
                // a lista de destinos.
                ItemMenu::new("Encaminhar", move |z, _, cx| {
                    z.selecao = Some(HashSet::from([id.clone()]));
                    z.encaminhando = true;
                    z.menu = None;
                    cx.notify();
                })
                .icone(Icone::EncaminharMenu),
            );
            let mm = m.clone();
            itens.push(
                ItemMenu::new(
                    if m.favorita {
                        "Desfavoritar"
                    } else {
                        "Favoritar"
                    },
                    move |z, _, cx| z.estrelar(&mm, cx),
                )
                .icone(if m.favorita {
                    Icone::SemEstrela
                } else {
                    Icone::EstrelaContorno
                }),
            );
        }
        if m.de_mim && m.tipo == "texto" && !m.apagada && agora - m.em < 15 * 60 {
            let mm = m.clone();
            itens.push(
                ItemMenu::new("Editar", move |z, w, cx| z.abrir_edicao(mm.clone(), w, cx))
                    .icone(Icone::Editar),
            );
        }
        let id = m.id.clone();
        itens.push(
            ItemMenu::new("Selecionar", move |z, _, cx| {
                z.selecao = Some(HashSet::from([id.clone()]));
                z.encaminhando = false;
                z.menu = None;
                cx.notify();
            })
            .icone(Icone::CaixaMarcada)
            .separado(),
        );
        let mm = m.clone();
        itens.push(
            ItemMenu::new("Apagar", move |z, _, cx| {
                z.pedir_apagar(vec![mm.clone()], cx)
            })
            .icone(Icone::Apagar)
            .perigo(),
        );
        self.menu = Some(Menu {
            posicao,
            itens,
            reacoes: (!m.apagada && !matches!(m.tipo.as_str(), "sistema" | "chamada"))
                .then(|| m.clone()),
        });
        cx.notify();
    }

    /// Só a barra de reações, do ícone ao lado do balão.
    pub(crate) fn abrir_reacoes(
        &mut self,
        m: &Mensagem,
        posicao: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.menu = Some(Menu {
            posicao,
            itens: Vec::new(),
            reacoes: Some(m.clone()),
        });
        cx.notify();
    }

    pub(crate) fn mensagens_selecionadas(&self) -> Vec<Mensagem> {
        let (Some(sel), Some(a)) = (self.selecao.as_ref(), self.aberta.as_ref()) else {
            return Vec::new();
        };
        a.mensagens
            .iter()
            .filter(|m| sel.contains(&m.id))
            .cloned()
            .collect()
    }

    // ---------- Anexos ----------

    pub(crate) fn escolher_arquivos(
        &mut self,
        filtro_midia: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.anexos = false;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(if filtro_midia {
                "Fotos e vídeos".into()
            } else {
                "Documento".into()
            }),
        });
        let janela = window.window_handle();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(caminhos))) = rx.await else {
                return;
            };
            cx.update_window(janela, |_, window, cx| {
                this.update(cx, |z, cx| z.anexar_caminhos(caminhos, window, cx))
                    .ok();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn abrir_enquete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pergunta = cx.new(|cx| CampoTexto::new("Faça uma pergunta", false, cx));
        let opcoes = vec![
            cx.new(|cx| CampoTexto::new("Adicionar", false, cx)),
            cx.new(|cx| CampoTexto::new("Adicionar", false, cx)),
        ];
        crate::ui::campo::focar(&pergunta, window, cx);
        for o in &opcoes {
            self.observar_opcao(o, window, cx);
        }
        self.anexos = false;
        self.dialogo = Some(Dialogo::Enquete {
            pergunta,
            opcoes,
            multipla: true,
        });
        cx.notify();
    }

    /// Ao digitar na última opção da enquete, abre uma nova (até 12).
    fn observar_opcao(
        &mut self,
        campo: &gpui::Entity<CampoTexto>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sub = cx.subscribe_in(campo, window, |z, campo, e, window, cx| {
            if !matches!(e, EventoCampo::Mudou) {
                return;
            }
            let Some(Dialogo::Enquete { opcoes, .. }) = z.dialogo.as_ref() else {
                return;
            };
            let ultima = opcoes.last().is_some_and(|o| o == campo);
            if ultima && !campo.read(cx).texto().is_empty() && opcoes.len() < 12 {
                let nova = cx.new(|cx| CampoTexto::new("Adicionar", false, cx));
                z.observar_opcao(&nova, window, cx);
                if let Some(Dialogo::Enquete { opcoes, .. }) = z.dialogo.as_mut() {
                    opcoes.push(nova);
                }
            }
            cx.notify();
        });
        self.assinaturas.push(sub);
    }

    pub(crate) fn enviar_enquete(&mut self, cx: &mut Context<Self>) {
        let Some(Dialogo::Enquete {
            pergunta,
            opcoes,
            multipla,
        }) = self.dialogo.as_ref()
        else {
            return;
        };
        let pergunta = pergunta.read(cx).texto().trim().to_owned();
        let opcoes: Vec<String> = opcoes
            .iter()
            .map(|o| o.read(cx).texto().trim().to_owned())
            .filter(|o| !o.is_empty())
            .collect();
        if pergunta.is_empty() || opcoes.len() < 2 {
            self.avisar(
                "A enquete precisa de uma pergunta e de pelo menos 2 opções",
                cx,
            );
            return;
        }
        let multipla = *multipla;
        self.dialogo = None;
        let Some(jid) = self.aberta.as_ref().map(|a| a.jid.clone()) else {
            return;
        };
        self.chamar(
            cx,
            move |s| {
                s.enviar::<Mensagem>(
                    &rota_conversa(&jid, "enquete"),
                    &json!({ "pergunta": pergunta, "opcoes": opcoes, "multipla": multipla }),
                )
            },
            |z, r, cx| match r {
                Ok(m) => z.receber_enviada(m, cx),
                Err(e) => z.avisar(e.aviso_de_envio("Enquete não enviada"), cx),
            },
        );
    }

    pub(crate) fn abrir_contatos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let busca = cx.new(|cx| CampoTexto::new("Pesquisar nome ou número", false, cx));
        let sub = cx.subscribe_in(&busca, window, |z, campo, e, _, cx| {
            if matches!(e, EventoCampo::Mudou) {
                let termo = campo.read(cx).texto().to_owned();
                z.carregar_contatos(termo, cx);
            }
        });
        self.assinaturas.push(sub);
        crate::ui::campo::focar(&busca, window, cx);
        self.carregar_contatos(String::new(), cx);
        self.anexos = false;
        self.dialogo = Some(Dialogo::EnviarContatos {
            busca,
            escolhidos: Vec::new(),
        });
        cx.notify();
    }

    pub(crate) fn enviar_contatos(&mut self, cx: &mut Context<Self>) {
        let Some(Dialogo::EnviarContatos { escolhidos, .. }) = self.dialogo.take() else {
            return;
        };
        let Some(jid) = self.aberta.as_ref().map(|a| a.jid.clone()) else {
            return;
        };
        let contatos: Vec<String> = escolhidos.iter().map(|c: &Contato| c.jid.clone()).collect();
        if contatos.is_empty() {
            return;
        }
        self.acao(
            rota_conversa(&jid, "contatos"),
            json!({ "contatos": contatos }),
            cx,
        );
    }

    /// Mensagem que a própria API devolveu ao enviar: entra na lista na hora.
    pub(crate) fn receber_enviada(&mut self, m: Mensagem, cx: &mut Context<Self>) {
        if let Some(a) = self.aberta.as_mut().filter(|a| a.jid == m.conversa) {
            crate::modelo::mensagens::inserir(&mut a.mensagens, m);
            self.remontar(cx);
            if let Some(a) = self.aberta.as_ref() {
                a.lista.reset(a.linhas.len());
                a.lista.scroll_to_end();
            }
        }
        cx.notify();
    }

    // ---------- Voz ----------

    pub(crate) fn iniciar_gravacao(&mut self, cx: &mut Context<Self>) {
        if self.aberta.is_none() || self.audio.gravacao.is_some() {
            return;
        }
        match Gravacao::iniciar() {
            Ok(g) => {
                self.audio.gravacao = Some(g);
                self.redesenhar_enquanto(cx, |z| z.audio.gravacao.is_some());
            }
            Err(e) => self.avisar(format!("Não foi possível usar o microfone: {e}"), cx),
        }
        cx.notify();
    }

    pub(crate) fn cancelar_gravacao(&mut self, cx: &mut Context<Self>) {
        if let Some(g) = self.audio.gravacao.take() {
            g.cancelar();
        }
        cx.notify();
    }

    pub(crate) fn concluir_gravacao(&mut self, cx: &mut Context<Self>) {
        let Some(g) = self.audio.gravacao.take() else {
            return;
        };
        let Some(jid) = self.aberta.as_ref().map(|a| a.jid.clone()) else {
            g.cancelar();
            return;
        };
        if g.duracao() < Duration::from_millis(800) {
            g.cancelar();
            self.avisar("Segure para gravar uma mensagem de voz mais longa", cx);
            return;
        }
        match g.concluir() {
            Ok(wav) => {
                let cita = self.resposta.take().map(|m| m.id).unwrap_or_default();
                let a = Arquivo {
                    nome: "voz.wav".into(),
                    mime: "audio/wav".into(),
                    dados: Arc::new(wav),
                    imagem: None,
                };
                self.enviar_midia(jid, a, "voz", String::new(), cita, cx);
            }
            Err(e) => self.avisar(format!("Gravação falhou: {e}"), cx),
        }
        cx.notify();
    }

    /// Redesenha a cada 100 ms enquanto `cond` valer (gravação, áudio tocando).
    pub(crate) fn redesenhar_enquanto(&self, cx: &mut Context<Self>, cond: fn(&Zap) -> bool) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let seguir = this
                    .update(cx, |z, cx| {
                        cx.notify();
                        cond(z)
                    })
                    .unwrap_or(false);
                if !seguir {
                    break;
                }
            }
        })
        .detach();
    }

    // ---------- Áudio ----------

    pub(crate) fn tocar_audio(&mut self, m: &Mensagem, cx: &mut Context<Self>) {
        if self
            .audio
            .tocando
            .as_ref()
            .is_some_and(|t| t.id == m.id && !t.terminou())
        {
            self.audio.alternar_pausa();
            cx.notify();
            return;
        }
        self.comecar_audio(m, 0., cx);
    }

    /// Leva a reprodução ao ponto (0 a 1); parada, começa dele.
    pub(crate) fn ir_para_no_audio(&mut self, m: &Mensagem, ponto: f32, cx: &mut Context<Self>) {
        if self
            .audio
            .tocando
            .as_ref()
            .is_some_and(|t| t.id == m.id && !t.terminou())
        {
            self.audio.ir_para(ponto);
            cx.notify();
        } else {
            self.comecar_audio(m, ponto, cx);
        }
    }

    fn comecar_audio(&mut self, m: &Mensagem, ponto: f32, cx: &mut Context<Self>) {
        self.audio.parar();
        let rota = crate::app::rota_midia(m);
        let id = m.id.clone();
        let duracao = Duration::from_secs(m.midia.as_ref().map_or(0, |d| d.duracao as u64));
        self.chamar(
            cx,
            move |s| {
                let bytes = s.bytes(&rota)?;
                para_wav(&bytes)
                    .map_err(|e| crate::api::ErroApi::Io(std::io::Error::other(e.to_string())))
            },
            move |z, r, cx| match r {
                Ok(wav) => match z.audio.tocar(id, wav, duracao) {
                    Ok(()) => {
                        if ponto > 0. {
                            z.audio.ir_para(ponto);
                        }
                        z.redesenhar_enquanto(cx, |z| {
                            z.audio.tocando.as_ref().is_some_and(|t| !t.terminou())
                        });
                    }
                    Err(e) => z.avisar(format!("Não foi possível tocar: {e}"), cx),
                },
                Err(e) => z.avisar(format!("Não foi possível baixar o áudio: {e}"), cx),
            },
        );
    }

    // ---------- Visualizador ----------

    pub(crate) fn abrir_visualizador(&mut self, m: &Mensagem, cx: &mut Context<Self>) {
        let Some(a) = self.aberta.as_ref() else {
            return;
        };
        let visuais = |lista: &[Mensagem]| -> Vec<Mensagem> {
            lista
                .iter()
                .filter(|x| {
                    matches!(x.tipo.as_str(), "imagem" | "video" | "figurinha") && !x.apagada
                })
                .cloned()
                .collect()
        };
        let posicao = |itens: &[Mensagem]| itens.iter().position(|x| x.id == m.id);
        let mut itens = visuais(&a.mensagens);
        if posicao(&itens).is_none() {
            // Do painel de mídias, de antes do que a conversa carregou; ali a mais nova vem primeiro.
            itens = visuais(&self.painel_midias);
            itens.reverse();
        }
        if posicao(&itens).is_none() {
            itens = vec![m.clone()];
        }
        let atual = posicao(&itens).unwrap_or(0);
        self.visualizador = Some(Visualizador {
            itens,
            atual,
            enquadramento: Default::default(),
            medidas: None,
            arrasto: None,
            tela_cheia: false,
        });
        cx.notify();
    }

    // ---------- Listas auxiliares ----------

    pub(crate) fn carregar_favoritas(&self, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            |s| s.obter::<PaginaMensagens>("/api/favoritas"),
            |z, r, cx| match r {
                Ok(l) => z.favoritas = l.mensagens,
                Err(e) => z.avisar(format!("Favoritas: {e}"), cx),
            },
        );
    }

    pub(crate) fn carregar_midias(&self, categoria: &'static str, cx: &mut Context<Self>) {
        let Some(jid) = self.aberta.as_ref().map(|a| a.jid.clone()) else {
            return;
        };
        self.chamar(
            cx,
            move |s| {
                s.obter::<PaginaMensagens>(&format!(
                    "{}?categoria={categoria}",
                    rota_conversa(&jid, "midias")
                ))
            },
            |z, r, _| {
                if let Ok(l) = r {
                    z.painel_midias = l.mensagens;
                }
            },
        );
    }

    pub(crate) fn carregar_armazenamento(&self, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            |s| s.obter::<Armazenamento>("/api/armazenamento"),
            |z, r, _| {
                if let Ok(v) = r {
                    z.armazenamento = Some(v);
                }
            },
        );
    }

    pub(crate) fn carregar_agendamentos(&self, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            |s| s.obter::<ListaAgendamentos>("/api/agendamentos"),
            |z, r, _| {
                if let Ok(l) = r {
                    z.agendamentos = l.agendamentos;
                }
            },
        );
    }

    /// Diálogo de uma linha de texto (renomear grupo, descrição, recado, link de convite).
    pub(crate) fn pedir_texto(
        &mut self,
        titulo: &str,
        inicial: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        acao: impl Fn(&mut Zap, String, &mut Window, &mut Context<Zap>) + 'static,
    ) {
        let campo = cx.new(|cx| {
            let mut c = CampoTexto::new(titulo.to_owned(), false, cx);
            c.edicao.definir(inicial);
            c
        });
        let sub = cx.subscribe_in(&campo, window, |z, campo, e, window, cx| match e {
            EventoCampo::Confirmar => {
                let texto = campo.read(cx).texto().trim().to_owned();
                if let Some(Dialogo::Texto { acao, .. }) = z.dialogo.take() {
                    acao(z, texto, window, cx);
                }
                cx.notify();
            }
            EventoCampo::Cancelar => {
                z.dialogo = None;
                cx.notify();
            }
            _ => {}
        });
        self.assinaturas.push(sub);
        crate::ui::campo::focar(&campo, window, cx);
        self.menu = None;
        self.dialogo = Some(Dialogo::Texto {
            titulo: titulo.to_owned().into(),
            campo,
            acao: Rc::new(acao),
        });
        cx.notify();
    }

    pub(crate) fn alterar_membros(
        &mut self,
        jid: String,
        acao: &'static str,
        membros: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.chamar(
            cx,
            move |s| {
                s.enviar::<zap_api::Falhas>(
                    &rota_conversa(&jid, "membros"),
                    &json!({ "acao": acao, "membros": membros }),
                )
            },
            |z, r, cx| {
                match r {
                    Ok(f) => {
                        for f in f.falhas {
                            z.avisar(format!("{}: {}", f.nome, f.motivo), cx);
                        }
                    }
                    Err(e) => z.avisar(e.to_string(), cx),
                }
                z.recarregar_detalhes(cx);
            },
        );
    }

    pub(crate) fn trocar_foto_grupo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(jid) = self.aberta.as_ref().map(|a| a.jid.clone()) else {
            return;
        };
        self.enviar_foto(
            rota_conversa(&jid, "grupo/foto"),
            "Foto do grupo",
            window,
            cx,
        );
    }

    /// Escolhe uma imagem e a manda em `rota` (foto do grupo ou do perfil); relê a lista e o perfil.
    pub(crate) fn enviar_foto(
        &mut self,
        rota: String,
        titulo: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(titulo.into()),
        });
        let _ = window;
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(caminhos))) = rx.await else {
                return;
            };
            let Some(caminho): Option<PathBuf> = caminhos.into_iter().next() else {
                return;
            };
            this.update(cx, |z, cx| match std::fs::read(&caminho) {
                Ok(dados) => {
                    let mime = crate::telas::mime_do_nome(&caminho.to_string_lossy());
                    z.chamar(
                        cx,
                        move |s| s.enviar_foto(&rota, &mime, &dados),
                        |z, r, cx| match r {
                            Ok(_) => {
                                z.carregar_conversas(cx);
                                if z.perfil.is_some() {
                                    z.carregar_perfil(cx);
                                }
                            }
                            Err(e) => z.avisar(e.to_string(), cx),
                        },
                    );
                }
                Err(e) => z.avisar(e.to_string(), cx),
            })
            .ok();
        })
        .detach();
    }
}

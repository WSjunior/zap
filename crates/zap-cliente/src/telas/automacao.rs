//! Configurações > Conversas permitidas: silenciamento e arquivamento automático e as conversas
//! que ficam visíveis, da conta aberta na janela. Também a busca de conversas que as listas das
//! Configurações usam.

use std::collections::HashMap;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, SharedString, Stateful, Subscription, Window,
    div, prelude::*, px,
};

use zap_api::{Automacao, Contato};

use crate::app::Zap;
use crate::modelo::automacao::{Alvo, candidatos, detalhe_de, nome_de};
use crate::modelo::carga::Carga;
use crate::telas::lateral::caixa_busca;
use crate::ui::campo::{CampoTexto, EventoCampo};
use crate::ui::comum::{
    avatar, botao_salvar, botao_texto, carregando, erro_centro, linha_com_interruptor,
    rodape_lateral, secao,
};
use crate::ui::icone::{Icone, icone};

/// Estado da tela enquanto ela está aberta.
pub(crate) struct TelaAutomacao {
    /// A automação lida, editada até salvar.
    carga: Carga<Automacao>,
    /// Contatos da conta, para os nomes e a busca da lista.
    contatos: Vec<Contato>,
    busca: Entity<CampoTexto>,
    salvando: bool,
    _assinatura: Subscription,
}

impl Zap {
    /// Abre a tela e lê a automação da conta aberta.
    pub(crate) fn abrir_automacao(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let busca = cx.new(|cx| CampoTexto::new("Pesquisar pessoa, grupo ou número", false, cx));
        let assinatura = cx.subscribe_in(&busca, window, |z, campo, e, _, cx| match e {
            EventoCampo::Mudou => cx.notify(),
            EventoCampo::Cancelar => campo.update(cx, |c, cx| c.limpar(cx)),
            EventoCampo::Confirmar => {
                if let Some(c) = z.permitidas_achadas(cx).into_iter().next() {
                    z.incluir_permitida(c.jid, cx);
                }
            }
            _ => {}
        });
        self.tela_automacao = Some(TelaAutomacao {
            carga: Carga::Carregando,
            contatos: Vec::new(),
            busca,
            salvando: false,
            _assinatura: assinatura,
        });
        self.carregar_automacao(cx);
    }

    fn carregar_automacao(&mut self, cx: &mut Context<Self>) {
        let Some(tela) = self.tela_automacao.as_mut() else {
            return;
        };
        tela.carga = Carga::Carregando;
        self.chamar(cx, crate::rotas::automacao, |z, r, _| {
            let Some(tela) = z.tela_automacao.as_mut() else {
                return;
            };
            match r {
                Ok((config, contatos)) => {
                    tela.contatos = contatos;
                    tela.carga = Carga::Pronta(config);
                }
                Err(e) => tela.carga = Carga::Falhou(e.to_string()),
            }
        });
    }

    fn editar_automacao(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Automacao)) {
        if let Some(TelaAutomacao {
            carga: Carga::Pronta(config),
            ..
        }) = self.tela_automacao.as_mut()
        {
            f(config);
            cx.notify();
        }
    }

    fn incluir_permitida(&mut self, jid: String, cx: &mut Context<Self>) {
        let Some(tela) = self.tela_automacao.as_ref() else {
            return;
        };
        let busca = tela.busca.clone();
        busca.update(cx, |c, cx| c.limpar(cx));
        self.editar_automacao(cx, |c| c.permitidas.push(jid));
    }

    fn permitidas_achadas(&self, cx: &gpui::App) -> Vec<Contato> {
        let Some(TelaAutomacao {
            carga: Carga::Pronta(config),
            contatos,
            busca,
            ..
        }) = self.tela_automacao.as_ref()
        else {
            return Vec::new();
        };
        candidatos(
            busca.read(cx).texto(),
            contatos,
            &config.permitidas,
            Alvo::Conversas,
        )
    }

    fn salvar_automacao(&mut self, cx: &mut Context<Self>) {
        let Some(tela) = self.tela_automacao.as_mut() else {
            return;
        };
        let Carga::Pronta(config) = &tela.carga else {
            return;
        };
        if tela.salvando {
            return;
        }
        tela.salvando = true;
        let corpo = config.clone();
        cx.notify();
        self.chamar(
            cx,
            move |s| crate::rotas::salvar_automacao(s, &corpo),
            |z, r, cx| {
                if let Some(tela) = z.tela_automacao.as_mut() {
                    tela.salvando = false;
                }
                match r {
                    Ok(()) => {
                        z.avisar("Configurações salvas", cx);
                        z.carregar_automacao(cx);
                    }
                    Err(e) => z.avisar(e.to_string(), cx),
                }
            },
        );
    }

    /// Corpo da tela e o rodapé com "Salvar configurações".
    pub(crate) fn config_automacao(
        &mut self,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        let t = self.tema.clone();
        let Some(tela) = self.tela_automacao.as_ref() else {
            return (div().into_any_element(), None);
        };
        let config = match &tela.carga {
            Carga::Carregando => {
                let corpo = carregando("automacao-carregando", px(300.), &t);
                return (corpo.into_any_element(), None);
            }
            Carga::Falhou(motivo) => {
                let corpo = erro_centro(motivo.clone(), px(300.), &t).child(
                    botao_texto("automacao-de-novo", "Tentar de novo", false, false, &t)
                        .on_click(cx.listener(|z, _, _, cx| z.carregar_automacao(cx))),
                );
                return (corpo.into_any_element(), None);
            }
            Carga::Pronta(config) => config.clone(),
        };
        let conhecidos: HashMap<String, Contato> = tela
            .contatos
            .iter()
            .map(|c| (c.jid.clone(), c.clone()))
            .collect();
        let busca = tela.busca.clone();
        let salvando = tela.salvando;
        let corpo = div()
            .flex()
            .flex_col()
            .pt(px(8.))
            .child(
                linha_com_interruptor(
                    "silenciar-arquivar",
                    "Silenciar e arquivar automaticamente",
                    Some(
                        "As demais pessoas e grupos ficam silenciados e arquivados nesta conta, \
                         inclusive no celular."
                            .into(),
                    ),
                    config.silenciar_arquivar,
                    &t,
                )
                .on_click(cx.listener(|z, _, _, cx| {
                    z.editar_automacao(cx, |c| c.silenciar_arquivar = !c.silenciar_arquivar)
                })),
            )
            .child(secao("Conversas que permanecem visíveis", &t))
            .child(self.lista_permitidas(&config.permitidas, &conhecidos, cx))
            .child(self.busca_permitidas(&busca, cx));
        let salvar = botao_salvar("salvar-automacao", "Salvar configurações", salvando, &t)
            .when(!salvando, |b| {
                b.on_click(cx.listener(|z, _, _, cx| z.salvar_automacao(cx)))
            });
        let rodape = rodape_lateral(&t).child(salvar);
        (
            corpo.pb(px(16.)).into_any_element(),
            Some(rodape.into_any_element()),
        )
    }

    fn lista_permitidas(
        &mut self,
        jids: &[String],
        conhecidos: &HashMap<String, Contato>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let mut col = div().flex().flex_col();
        if jids.is_empty() {
            col = col.child(nenhuma("Nenhuma conversa selecionada", &t));
        }
        for (i, jid) in jids.iter().enumerate() {
            let nome = self.nome_na_lista(jid, conhecidos);
            let grupo = jid.ends_with("@g.us");
            let foto = self.foto_na_lista(jid, cx);
            col = col.child(
                div()
                    .px(px(20.))
                    .py(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(avatar(&nome, foto, px(40.), grupo, &t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(nome))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(t.texto_secundario)
                                    .child(detalhe_de(jid)),
                            ),
                    )
                    .child(
                        div()
                            .id(("remover-permitida", i))
                            .text_size(px(13.))
                            .text_color(t.perigo)
                            .cursor_pointer()
                            .child("Remover")
                            .on_click(cx.listener(move |z, _, _, cx| {
                                z.editar_automacao(cx, |c| {
                                    c.permitidas.remove(i);
                                });
                            })),
                    ),
            );
        }
        col
    }

    fn busca_permitidas(
        &mut self,
        campo: &Entity<CampoTexto>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let achados = self.permitidas_achadas(cx);
        let mut col = self.caixa_e_aviso(campo, achados.is_empty(), cx);
        for (i, c) in achados.into_iter().enumerate() {
            let jid = c.jid.clone();
            col = col.child(
                self.linha_achado(SharedString::from(format!("achado-permitida-{i}")), &c, cx)
                    .on_click(cx.listener(move |z, _, _, cx| z.incluir_permitida(jid.clone(), cx))),
            );
        }
        col
    }

    /// A caixa de busca de uma lista e, com termo e sem resultado, o aviso "Nenhuma conversa
    /// encontrada"; os resultados entram depois, pelo chamador.
    pub(crate) fn caixa_e_aviso(
        &self,
        campo: &Entity<CampoTexto>,
        sem_achados: bool,
        cx: &gpui::App,
    ) -> gpui::Div {
        let t = &self.tema;
        let vazio = campo.read(cx).texto().trim().is_empty();
        div()
            .flex()
            .flex_col()
            .child(caixa_busca(campo, t, vazio))
            .when(!vazio && sem_achados, |d| {
                d.child(nenhuma("Nenhuma conversa encontrada", t))
            })
    }

    /// Um resultado da busca de uma lista: foto, nome, segunda linha e o "+"; o clique é do
    /// chamador.
    pub(crate) fn linha_achado(
        &mut self,
        id: SharedString,
        c: &Contato,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let t = self.tema.clone();
        let grupo = c.jid.ends_with("@g.us");
        let foto = self.foto_na_lista(&c.jid, cx);
        div()
            .id(id)
            .mx(px(8.))
            .h(px(56.))
            .px(px(12.))
            .rounded(px(10.))
            .flex()
            .items_center()
            .gap(px(14.))
            .cursor_pointer()
            .hover(|d| d.bg(t.fundo_item_hover))
            .child(avatar(&c.nome, foto, px(40.), grupo, &t))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(c.nome.clone()))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(t.texto_secundario)
                            .child(detalhe_de(&c.jid)),
                    ),
            )
            .child(icone(Icone::Adicionar, px(22.), t.destaque))
    }

    /// Nome de uma conversa das listas: o dos contatos da conta, o da conversa aberta na janela
    /// ou o número.
    pub(crate) fn nome_na_lista(&self, jid: &str, conhecidos: &HashMap<String, Contato>) -> String {
        match (conhecidos.get(jid), self.conversa(jid)) {
            (Some(c), _) if !c.nome.is_empty() => c.nome.clone(),
            (_, Some(c)) if !c.nome.is_empty() => c.nome.clone(),
            _ => nome_de(jid, conhecidos),
        }
    }

    /// A foto de uma conversa das listas, quando a janela a conhece.
    pub(crate) fn foto_na_lista(
        &mut self,
        jid: &str,
        cx: &mut Context<Self>,
    ) -> Option<std::sync::Arc<gpui::Image>> {
        let foto_id = self
            .conversa(jid)
            .map(|c| c.foto_id.clone())
            .unwrap_or_default();
        self.foto(jid, &foto_id, cx)
    }
}

/// Texto cinza de lista vazia ou busca sem resultado.
pub(crate) fn nenhuma(texto: &'static str, t: &crate::tema::Tema) -> gpui::Div {
    div()
        .px(px(20.))
        .py(px(8.))
        .text_size(px(13.))
        .text_color(t.texto_secundario)
        .child(texto)
}

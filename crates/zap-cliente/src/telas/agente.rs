//! Configurações > Agente, na janela de uma conta de agente: a conexão do agente e a fila, o dono,
//! quem mais pode pedir, os grupos em que a menção vale como pedido e as estatísticas de envio.
//! Tudo vem do socket da própria conta; "Salvar" grava o `conta.toml` por `POST /conta`.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, SharedString, Subscription, Window,
    div, prelude::*, px,
};
use jiff::Timestamp;

use zap_api::{Contato, EstadoAgente, ResumoEnvios};

use crate::app::Zap;
use crate::assets::FONTE_MONO;
use crate::modelo::agente::{
    EdicaoAgente, Estatisticas, PainelAgente, conexao, contagens, detalhe_mono, detalhe_ocorrencia,
    linhas, milhar, numero_editavel, resumo_da_fila, titulo_ocorrencia, ultima_falha, ultimo_envio,
};
use crate::modelo::automacao::{Alvo, candidatos};
use crate::modelo::carga::Carga;
use crate::telas::automacao::nenhuma;
use crate::tema::Tema;
use crate::ui::campo::{CampoTexto, EventoCampo};
use crate::ui::comum::{
    avatar, botao_salvar, botao_texto, carregando, cor_do_tom, erro_centro, rodape_lateral, secao,
    sublinhado,
};
use crate::ui::icone::{Icone, icone};

/// Qual das duas listas da tela.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lista {
    /// Quem mais pode pedir (só pessoas).
    Autorizados,
    /// Grupos em que a menção vale como pedido.
    Grupos,
}

impl Lista {
    fn alvo(self) -> Alvo {
        match self {
            Lista::Autorizados => Alvo::Pessoas,
            Lista::Grupos => Alvo::Grupos,
        }
    }
}

/// Estado da tela enquanto ela está aberta. O painel lido não muda até a próxima carga: fica num
/// `Rc` para o desenho de cada quadro não copiar os contatos.
pub(crate) struct TelaAgente {
    carga: Carga<(Rc<PainelAgente>, EdicaoAgente)>,
    dono: Entity<CampoTexto>,
    busca_autorizados: Entity<CampoTexto>,
    busca_grupos: Entity<CampoTexto>,
    ocorrencia_aberta: Option<usize>,
    salvando: bool,
    _assinaturas: [Subscription; 3],
}

impl Zap {
    /// Abre a tela e lê a conta, a fila e as estatísticas no socket da conta aberta.
    pub(crate) fn abrir_agente(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dono = cx.new(|cx| CampoTexto::new("", false, cx));
        let busca_autorizados = cx.new(|cx| CampoTexto::new("Buscar contato ou número", false, cx));
        let busca_grupos = cx.new(|cx| CampoTexto::new("Buscar grupo desta conta", false, cx));
        let ao_buscar = |z: &mut Zap,
                         campo: &Entity<CampoTexto>,
                         e: &EventoCampo,
                         _: &mut Window,
                         cx: &mut Context<Zap>| match e {
            EventoCampo::Mudou => cx.notify(),
            EventoCampo::Cancelar => campo.update(cx, |c, cx| c.limpar(cx)),
            EventoCampo::Confirmar => z.incluir_primeiro(campo, cx),
            _ => {}
        };
        let assinaturas = [
            cx.subscribe_in(&dono, window, |z, _, e, _, cx| match e {
                EventoCampo::Mudou => cx.notify(),
                EventoCampo::Confirmar => z.salvar_agente(cx),
                _ => {}
            }),
            cx.subscribe_in(&busca_autorizados, window, ao_buscar),
            cx.subscribe_in(&busca_grupos, window, ao_buscar),
        ];
        self.tela_agente = Some(TelaAgente {
            carga: Carga::Carregando,
            dono,
            busca_autorizados,
            busca_grupos,
            ocorrencia_aberta: None,
            salvando: false,
            _assinaturas: assinaturas,
        });
        self.carregar_agente(cx);
    }

    fn carregar_agente(&mut self, cx: &mut Context<Self>) {
        let Some(tela) = self.tela_agente.as_mut() else {
            return;
        };
        tela.carga = Carga::Carregando;
        tela.ocorrencia_aberta = None;
        self.chamar(cx, crate::rotas::agente, |z, r, cx| {
            let Some(tela) = z.tela_agente.as_mut() else {
                return;
            };
            match r {
                Ok(painel) => {
                    let numero = numero_editavel(&painel.config.dono);
                    tela.dono.update(cx, |c, cx| c.definir(&numero, cx));
                    let edicao = EdicaoAgente::de(&painel.config);
                    tela.carga = Carga::Pronta((Rc::new(painel), edicao));
                }
                Err(e) => tela.carga = Carga::Falhou(e.to_string()),
            }
        });
    }

    fn editar_agente(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut EdicaoAgente)) {
        if let Some(TelaAgente {
            carga: Carga::Pronta((_, edicao)),
            ..
        }) = self.tela_agente.as_mut()
        {
            f(edicao);
            cx.notify();
        }
    }

    fn lista_do_campo(&self, campo: &Entity<CampoTexto>) -> Lista {
        match self.tela_agente.as_ref() {
            Some(tela) if *campo == tela.busca_grupos => Lista::Grupos,
            _ => Lista::Autorizados,
        }
    }

    /// Enter na busca: entra o primeiro resultado.
    fn incluir_primeiro(&mut self, campo: &Entity<CampoTexto>, cx: &mut Context<Self>) {
        let lista = self.lista_do_campo(campo);
        if let Some(c) = self.achados_agente(lista, cx).into_iter().next() {
            self.incluir_no_agente(lista, c.jid, cx);
        }
    }

    fn incluir_no_agente(&mut self, lista: Lista, jid: String, cx: &mut Context<Self>) {
        let Some(tela) = self.tela_agente.as_ref() else {
            return;
        };
        let campo = match lista {
            Lista::Autorizados => tela.busca_autorizados.clone(),
            Lista::Grupos => tela.busca_grupos.clone(),
        };
        campo.update(cx, |c, cx| c.limpar(cx));
        self.editar_agente(cx, |e| match lista {
            Lista::Autorizados => e.autorizados.push(jid),
            Lista::Grupos => e.grupos.push(jid),
        });
    }

    fn achados_agente(&self, lista: Lista, cx: &gpui::App) -> Vec<Contato> {
        let Some(TelaAgente {
            carga: Carga::Pronta((painel, edicao)),
            busca_autorizados,
            busca_grupos,
            dono,
            ..
        }) = self.tela_agente.as_ref()
        else {
            return Vec::new();
        };
        let (campo, escolhidos) = match lista {
            Lista::Autorizados => {
                // O dono já pode pedir: não volta como opção.
                let mut v = edicao.autorizados.clone();
                if let Ok(jid) = zap_regras::contas::normalizar_destino(dono.read(cx).texto()) {
                    v.push(jid);
                }
                (busca_autorizados, v)
            }
            Lista::Grupos => (busca_grupos, edicao.grupos.clone()),
        };
        candidatos(
            campo.read(cx).texto(),
            &painel.contatos,
            &escolhidos,
            lista.alvo(),
        )
    }

    fn salvar_agente(&mut self, cx: &mut Context<Self>) {
        let Some(tela) = self.tela_agente.as_mut() else {
            return;
        };
        let Carga::Pronta((_, edicao)) = &tela.carga else {
            return;
        };
        if tela.salvando {
            return;
        }
        tela.salvando = true;
        let corpo = edicao.corpo(tela.dono.read(cx).texto());
        cx.notify();
        self.chamar(
            cx,
            move |s| crate::rotas::salvar_agente(s, &corpo),
            |z, r, cx| {
                let Some(tela) = z.tela_agente.as_mut() else {
                    return;
                };
                tela.salvando = false;
                match r {
                    Ok(gravada) => {
                        let numero = numero_editavel(&gravada.dono);
                        tela.dono.update(cx, |c, cx| c.definir(&numero, cx));
                        if let Carga::Pronta((_, edicao)) = &mut tela.carga {
                            *edicao = EdicaoAgente::de(&gravada);
                        }
                        z.avisar("Configurações salvas", cx);
                    }
                    Err(e) => z.avisar(e.to_string(), cx),
                }
            },
        );
    }

    /// Corpo da tela e o rodapé com "Salvar".
    pub(crate) fn config_agente(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        let t = self.tema.clone();
        let Some(tela) = self.tela_agente.as_ref() else {
            return (div().into_any_element(), None);
        };
        let (painel, edicao) = match &tela.carga {
            Carga::Carregando => {
                let corpo = carregando("agente-carregando", px(456.), &t);
                return (corpo.into_any_element(), None);
            }
            Carga::Falhou(motivo) => {
                let corpo = erro_centro(motivo.clone(), px(456.), &t).child(
                    botao_texto("agente-de-novo", "Tentar de novo", false, false, &t)
                        .on_click(cx.listener(|z, _, _, cx| z.carregar_agente(cx))),
                );
                return (corpo.into_any_element(), None);
            }
            Carga::Pronta((painel, edicao)) => (Rc::clone(painel), edicao.clone()),
        };
        let dono = tela.dono.clone();
        let busca_autorizados = tela.busca_autorizados.clone();
        let busca_grupos = tela.busca_grupos.clone();
        let ocorrencia_aberta = tela.ocorrencia_aberta;
        let salvando = tela.salvando;
        let foco = crate::ui::campo::focado(&dono, window, cx);
        let conhecidos: HashMap<String, Contato> = painel
            .contatos
            .iter()
            .map(|c| (c.jid.clone(), c.clone()))
            .collect();
        let corpo = div()
            .flex()
            .flex_col()
            .pb(px(16.))
            .child(secao("Conexão", &t))
            .child(self.conexao_agente(&painel.estado, ocorrencia_aberta, &t, cx))
            .child(secao("Dono", &t))
            .child(
                div()
                    .px(px(20.))
                    .flex()
                    .flex_col()
                    .child(sublinhado(foco, &t).child(dono))
                    .child(
                        div()
                            .pt(px(6.))
                            .text_size(px(13.))
                            .text_color(t.texto_secundario)
                            .child("Recebe os avisos e aprova o que o agente pede."),
                    ),
            )
            .child(secao("Quem mais pode pedir", &t))
            .child(self.lista_agente(Lista::Autorizados, &edicao.autorizados, &conhecidos, cx))
            .child(self.busca_agente(Lista::Autorizados, &busca_autorizados, cx))
            .child(secao("Grupos em que a menção vale como pedido", &t))
            .child(self.lista_agente(Lista::Grupos, &edicao.grupos, &conhecidos, cx))
            .child(self.busca_agente(Lista::Grupos, &busca_grupos, cx))
            .child(secao("Envios", &t))
            .child(self.estatisticas_agente(&painel.estatisticas, &t));
        let salvar = botao_salvar("salvar-agente", "Salvar", salvando, &t).when(!salvando, |b| {
            b.on_click(cx.listener(|z, _, _, cx| z.salvar_agente(cx)))
        });
        let rodape = rodape_lateral(&t).child(salvar);
        (corpo.into_any_element(), Some(rodape.into_any_element()))
    }

    fn lista_agente(
        &mut self,
        lista: Lista,
        jids: &[String],
        conhecidos: &HashMap<String, Contato>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let mut col = div().flex().flex_col();
        if jids.is_empty() {
            col = col.child(nenhuma(
                match lista {
                    Lista::Autorizados => "Só o dono pode pedir",
                    Lista::Grupos => "Nenhum grupo",
                },
                &t,
            ));
        }
        for (i, jid) in jids.iter().enumerate() {
            let nome = self.nome_na_lista(jid, conhecidos);
            let foto = self.foto_na_lista(jid, cx);
            col = col.child(
                div()
                    .px(px(20.))
                    .py(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(avatar(&nome, foto, px(40.), lista == Lista::Grupos, &t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(nome))
                            .child(
                                div()
                                    .truncate()
                                    .font_family(FONTE_MONO)
                                    .text_size(px(12.5))
                                    .text_color(t.texto_secundario)
                                    .child(detalhe_mono(jid)),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("remover-{lista:?}-{i}")))
                            .size(px(32.))
                            .flex_none()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|d| d.bg(t.fundo_item_hover))
                            .child(icone(Icone::Fechar, px(20.), t.texto_secundario))
                            .on_click(cx.listener(move |z, _, _, cx| {
                                z.editar_agente(cx, |e| {
                                    match lista {
                                        Lista::Autorizados => e.autorizados.remove(i),
                                        Lista::Grupos => e.grupos.remove(i),
                                    };
                                })
                            })),
                    ),
            );
        }
        col
    }

    fn busca_agente(
        &mut self,
        lista: Lista,
        campo: &Entity<CampoTexto>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let achados = self.achados_agente(lista, cx);
        let mut col = self.caixa_e_aviso(campo, achados.is_empty(), cx);
        for (i, c) in achados.into_iter().enumerate() {
            let jid = c.jid.clone();
            col = col.child(
                self.linha_achado(SharedString::from(format!("achado-{lista:?}-{i}")), &c, cx)
                    .on_click(
                        cx.listener(move |z, _, _, cx| z.incluir_no_agente(lista, jid.clone(), cx)),
                    ),
            );
        }
        col
    }

    /// A caixa da conexão (bolinha, nome e fila) e, abaixo, o que pede atenção: o erro do agente,
    /// as contagens da fila e as ocorrências.
    fn conexao_agente(
        &self,
        e: &EstadoAgente,
        aberta: Option<usize>,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let agora = Timestamp::now().as_second();
        let (titulo, conectado) = conexao(&e.agente_nome, &e.agente_visto, agora);
        let cor = if conectado { t.destaque } else { t.perigo };
        let incertos = e.contagens.get("incerto").copied().unwrap_or(0);
        let mut col = div().flex().flex_col().child(
            div()
                .mx(px(20.))
                .px(px(14.))
                .py(px(12.))
                .rounded(px(12.))
                .bg(t.fundo_compositor)
                .flex()
                .items_center()
                .gap(px(12.))
                .child(div().flex_none().size(px(10.)).rounded_full().bg(cor))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_size(px(16.)).child(titulo))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(t.texto_secundario)
                                .child(resumo_da_fila(e, agora)),
                        ),
                ),
        );
        col = col.when(!e.agente_erro.is_empty(), |d| {
            d.child(
                div()
                    .px(px(24.))
                    .pt(px(8.))
                    .text_size(px(13.5))
                    .text_color(t.perigo)
                    .child(e.agente_erro.clone()),
            )
        });
        let linhas_fila = contagens(e);
        if !linhas_fila.is_empty() {
            let mut tabela = div().px(px(24.)).pt(px(6.)).flex().flex_col();
            for (rotulo, n, tom) in linhas_fila {
                tabela = tabela.child(
                    div()
                        .py(px(6.))
                        .flex()
                        .justify_between()
                        .border_b_1()
                        .border_color(t.divisoria)
                        .child(rotulo)
                        .child(div().text_color(cor_do_tom(tom, t)).child(n.to_string())),
                );
            }
            col = col.child(tabela);
        }
        col = col
            .when(!e.automacao_erro.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(24.))
                        .pt(px(10.))
                        .text_size(px(13.5))
                        .text_color(t.perigo)
                        .child(e.automacao_erro.clone()),
                )
            })
            .when(incertos > 0, |d| {
                d.child(
                    div()
                        .px(px(24.))
                        .pt(px(6.))
                        .text_size(px(13.))
                        .text_color(t.texto_secundario)
                        .child(
                            "Confira o resultado no WhatsApp antes de enviar o pedido novamente.",
                        ),
                )
            });
        for (i, o) in e.ocorrencias.iter().enumerate() {
            let aberta = aberta == Some(i);
            let (conversa, descricao) = detalhe_ocorrencia(o);
            col = col.child(
                div()
                    .mx(px(20.))
                    .mt(px(8.))
                    .rounded(px(12.))
                    .bg(t.fundo_compositor)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(("ocorrencia", i))
                            .h(px(44.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .cursor_pointer()
                            .child(icone(Icone::Erro, px(20.), t.perigo))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(titulo_ocorrencia(o)),
                            )
                            .child(icone(Icone::Expandir, px(22.), t.texto_secundario).when(
                                aberta,
                                |s| {
                                    s.with_transformation(gpui::Transformation::rotate(
                                        gpui::percentage(0.5),
                                    ))
                                },
                            ))
                            .on_click(cx.listener(move |z, _, _, cx| {
                                if let Some(tela) = z.tela_agente.as_mut() {
                                    tela.ocorrencia_aberta = if tela.ocorrencia_aberta == Some(i) {
                                        None
                                    } else {
                                        Some(i)
                                    };
                                }
                                cx.notify();
                            })),
                    )
                    .when(aberta, |d| {
                        d.child(
                            div()
                                .pl(px(42.))
                                .pr(px(12.))
                                .pb(px(12.))
                                .text_size(px(13.5))
                                .flex()
                                .flex_col()
                                .child(conversa)
                                .child(descricao)
                                .when(!o.erro.is_empty(), |d| {
                                    d.child(div().text_color(t.perigo).child(o.erro.clone()))
                                })
                                .child(
                                    div()
                                        .pt(px(4.))
                                        .text_size(px(13.))
                                        .text_color(t.texto_secundario)
                                        .child(
                                            "Compare esta ocorrência com a conversa no WhatsApp \
                                             antes de repetir o pedido. Não há reenvio automático.",
                                        ),
                                ),
                        )
                    }),
            );
        }
        col
    }

    fn estatisticas_agente(&self, e: &Estatisticas, t: &Tema) -> AnyElement {
        let caixa = div().px(px(20.)).pt(px(4.));
        match e {
            Estatisticas::Tabela(r) => caixa.child(self.tabela_envios(r, t)).into_any_element(),
            Estatisticas::Falha(motivo) => caixa
                .text_color(t.perigo)
                .child(motivo.clone())
                .into_any_element(),
        }
    }

    fn tabela_envios(&self, r: &ResumoEnvios, t: &Tema) -> impl IntoElement {
        let numero = |n: String| div().w(px(80.)).flex_none().flex().justify_end().child(n);
        let cabecalho = div()
            .py(px(8.))
            .flex()
            .border_b_1()
            .border_color(t.divisoria)
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.texto_secundario)
            .child(div().flex_1().child("Envios"))
            .child(div().w(px(80.)).flex().justify_end().child("Hoje"))
            .child(div().w(px(80.)).flex().justify_end().child("Total"));
        let mut tabela = div().flex().flex_col().child(cabecalho);
        for (rotulo, hoje, total) in linhas(r) {
            tabela = tabela.child(
                div()
                    .py(px(9.))
                    .flex()
                    .border_b_1()
                    .border_color(t.divisoria)
                    .child(div().flex_1().child(rotulo))
                    .child(numero(milhar(hoje)))
                    .child(numero(milhar(total))),
            );
        }
        let fuso = &self.fuso;
        tabela
            .child(
                div()
                    .pt(px(8.))
                    .text_size(px(13.))
                    .text_color(t.texto_secundario)
                    .child("Envios aceitos não indicam entrega ou leitura."),
            )
            .when_some(ultimo_envio(r, fuso), |d, s| {
                d.child(div().pt(px(12.)).child(s))
            })
            .when_some(ultima_falha(r, fuso), |d, s| {
                d.child(div().pt(px(4.)).text_color(t.perigo).child(s))
            })
    }
}

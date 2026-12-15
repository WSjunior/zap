//! Mensagem interativa (lista ou botões): estado do menu no balão e os textos dele. A escolha sai
//! sem confirmação; depois dela, o balão mostra a opção escolhida.

use zap_api::{Interacao, OpcaoInteracao};

use crate::modelo::carga::Tom;

/// Texto mostrado quando a rota responde 409.
pub(crate) const RECUSADA: &str =
    "Decisão encerrada ou envio não confirmado. Não reenvie automaticamente.";

/// Estado do menu de uma mensagem interativa.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EstadoInteracao {
    Consultando,
    /// A rota devolveu `null`: outra conversa ou mensagem sem opções.
    SemMenu,
    /// A consulta falhou.
    Indisponivel,
    Aberta(Interacao),
    /// A escolha saiu e espera a resposta da rota.
    Enviando {
        interacao: Interacao,
        opcao: String,
    },
    /// A rota aceitou a escolha.
    Enviada {
        interacao: Interacao,
        opcao: String,
    },
    /// A rota recusou (409): encerrada ou envio incerto.
    Recusada(Interacao),
    /// O menu fechou; `escolhida` é a opção guardada pelo serviço, se houver.
    Encerrada(Interacao),
}

/// Ícone da nota abaixo do texto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IconeNota {
    Info,
    Relogio,
    Erro,
    Bloqueio,
    Girando,
    Escolhida,
}

/// Como um botão de opção aparece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Botao {
    Ativo,
    Travado,
    /// A opção escolhida, em destaque com o tique.
    Escolhido,
}

impl EstadoInteracao {
    /// Estado a partir da resposta do `GET`.
    pub(crate) fn de_resposta(r: Option<Interacao>) -> Self {
        match r {
            None => EstadoInteracao::SemMenu,
            Some(i) if i.fechada || i.escolhida.is_some() => EstadoInteracao::Encerrada(i),
            Some(i) => EstadoInteracao::Aberta(i),
        }
    }

    /// Nota abaixo do texto: ícone, texto e tom.
    pub(crate) fn nota(&self) -> (IconeNota, String, Tom) {
        use EstadoInteracao::*;
        let (icone, texto, tom) = match self {
            Consultando => (
                IconeNota::Girando,
                "Consultando as opções…",
                Tom::Secundario,
            ),
            SemMenu => (
                IconeNota::Bloqueio,
                "Opções não clicáveis nesta conversa. Nenhuma autorização foi concedida.",
                Tom::Secundario,
            ),
            Indisponivel => (
                IconeNota::Erro,
                "Interação indisponível; nenhuma autorização foi concedida.",
                Tom::Perigo,
            ),
            Aberta(_) => (
                IconeNota::Info,
                "Escolha uma única decisão para este pedido.",
                Tom::Secundario,
            ),
            Enviando { .. } => (
                IconeNota::Girando,
                "Enviando decisão; aguardando confirmação.",
                Tom::Secundario,
            ),
            Enviada { .. } => (
                IconeNota::Relogio,
                "Decisão enviada; aguardando o motor de aprovação.",
                Tom::Secundario,
            ),
            Recusada(_) => (IconeNota::Erro, RECUSADA, Tom::Perigo),
            Encerrada(i) => match titulo_da(i, i.escolhida.as_deref()) {
                Some(titulo) => {
                    return (
                        IconeNota::Escolhida,
                        format!("Opção escolhida: {titulo}"),
                        Tom::Destaque,
                    );
                }
                None => (
                    IconeNota::Info,
                    "Decisão encerrada; nenhuma nova escolha será enviada.",
                    Tom::Secundario,
                ),
            },
        };
        (icone, texto.to_owned(), tom)
    }

    /// Opções do menu (vazio sem menu).
    pub(crate) fn opcoes(&self) -> &[OpcaoInteracao] {
        self.interacao()
            .map(|i| i.opcoes.as_slice())
            .unwrap_or_default()
    }

    /// Lista ("Ver opções" e diálogo) em vez de botões.
    pub(crate) fn lista(&self) -> bool {
        self.interacao().is_some_and(|i| i.tipo == "list")
    }

    /// Como mostrar o botão da opção `id`.
    pub(crate) fn botao(&self, id: &str) -> Botao {
        use EstadoInteracao::*;
        let escolhida = match self {
            Aberta(_) => return Botao::Ativo,
            Enviando { opcao, .. } | Enviada { opcao, .. } => Some(opcao.as_str()),
            Encerrada(i) => i.escolhida.as_deref(),
            _ => None,
        };
        if escolhida == Some(id) {
            Botao::Escolhido
        } else {
            Botao::Travado
        }
    }

    /// Começa o envio da opção `id`; `None` quando o menu não aceita escolha agora (um pedido só).
    pub(crate) fn escolher(&self, id: &str) -> Option<Self> {
        match self {
            EstadoInteracao::Aberta(i) if i.opcoes.iter().any(|o| o.id == id) => {
                Some(EstadoInteracao::Enviando {
                    interacao: i.clone(),
                    opcao: id.to_owned(),
                })
            }
            _ => None,
        }
    }

    fn interacao(&self) -> Option<&Interacao> {
        use EstadoInteracao::*;
        match self {
            Aberta(i) | Recusada(i) | Encerrada(i) => Some(i),
            Enviando { interacao, .. } | Enviada { interacao, .. } => Some(interacao),
            Consultando | SemMenu | Indisponivel => None,
        }
    }
}

fn titulo_da<'a>(i: &'a Interacao, id: Option<&str>) -> Option<&'a str> {
    let id = id?;
    i.opcoes
        .iter()
        .find(|o| o.id == id)
        .map(|o| o.titulo.as_str())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn menu(tipo: &str) -> Interacao {
        Interacao {
            tipo: tipo.into(),
            opcoes: vec![
                OpcaoInteracao {
                    id: "sim".into(),
                    titulo: "Aprovar".into(),
                },
                OpcaoInteracao {
                    id: "nao".into(),
                    titulo: "Recusar".into(),
                },
            ],
            fechada: false,
            em: 1,
            escolhida: None,
        }
    }

    #[test]
    fn resposta_vira_estado() {
        assert_eq!(EstadoInteracao::de_resposta(None), EstadoInteracao::SemMenu);
        assert_eq!(
            EstadoInteracao::de_resposta(Some(menu("button"))),
            EstadoInteracao::Aberta(menu("button"))
        );
        let fechada = Interacao {
            fechada: true,
            ..menu("button")
        };
        assert_eq!(
            EstadoInteracao::de_resposta(Some(fechada.clone())),
            EstadoInteracao::Encerrada(fechada)
        );
        // Escolha guardada pelo serviço também encerra, mesmo antes do prazo.
        let escolhida = Interacao {
            escolhida: Some("sim".into()),
            ..menu("button")
        };
        assert_eq!(
            EstadoInteracao::de_resposta(Some(escolhida.clone())),
            EstadoInteracao::Encerrada(escolhida)
        );
    }

    #[test]
    fn notas_com_os_textos_da_pagina_go() {
        use EstadoInteracao::*;
        let nota = |e: EstadoInteracao| e.nota();
        assert_eq!(
            nota(Aberta(menu("button"))),
            (
                IconeNota::Info,
                "Escolha uma única decisão para este pedido.".into(),
                Tom::Secundario
            )
        );
        assert_eq!(
            nota(Consultando),
            (
                IconeNota::Girando,
                "Consultando as opções…".into(),
                Tom::Secundario
            )
        );
        assert_eq!(
            nota(SemMenu),
            (
                IconeNota::Bloqueio,
                "Opções não clicáveis nesta conversa. Nenhuma autorização foi concedida.".into(),
                Tom::Secundario
            )
        );
        assert_eq!(
            nota(Indisponivel),
            (
                IconeNota::Erro,
                "Interação indisponível; nenhuma autorização foi concedida.".into(),
                Tom::Perigo
            )
        );
        assert_eq!(
            nota(Enviando {
                interacao: menu("button"),
                opcao: "sim".into()
            }),
            (
                IconeNota::Girando,
                "Enviando decisão; aguardando confirmação.".into(),
                Tom::Secundario
            )
        );
        assert_eq!(
            nota(Enviada {
                interacao: menu("button"),
                opcao: "sim".into()
            }),
            (
                IconeNota::Relogio,
                "Decisão enviada; aguardando o motor de aprovação.".into(),
                Tom::Secundario
            )
        );
        assert_eq!(
            nota(Recusada(menu("button"))),
            (IconeNota::Erro, RECUSADA.into(), Tom::Perigo)
        );
        assert_eq!(
            nota(Encerrada(Interacao {
                fechada: true,
                ..menu("button")
            })),
            (
                IconeNota::Info,
                "Decisão encerrada; nenhuma nova escolha será enviada.".into(),
                Tom::Secundario
            )
        );
        assert_eq!(
            nota(Encerrada(Interacao {
                fechada: true,
                escolhida: Some("nao".into()),
                ..menu("button")
            })),
            (
                IconeNota::Escolhida,
                "Opção escolhida: Recusar".into(),
                Tom::Destaque
            )
        );
    }

    #[test]
    fn botoes_ativos_so_no_menu_aberto_e_escolhido_em_destaque() {
        use EstadoInteracao::*;
        assert_eq!(Aberta(menu("button")).botao("sim"), Botao::Ativo);
        let enviada = Enviada {
            interacao: menu("button"),
            opcao: "sim".into(),
        };
        assert_eq!(enviada.botao("sim"), Botao::Escolhido);
        assert_eq!(enviada.botao("nao"), Botao::Travado);
        assert_eq!(Recusada(menu("button")).botao("sim"), Botao::Travado);
        let guardada = Encerrada(Interacao {
            escolhida: Some("nao".into()),
            ..menu("button")
        });
        assert_eq!(guardada.botao("nao"), Botao::Escolhido);
        assert_eq!(guardada.botao("sim"), Botao::Travado);
    }

    #[test]
    fn escolher_so_uma_vez_e_sem_confirmacao() {
        let aberta = EstadoInteracao::Aberta(menu("button"));
        let enviando = aberta.escolher("sim").unwrap();
        assert_eq!(
            enviando,
            EstadoInteracao::Enviando {
                interacao: menu("button"),
                opcao: "sim".into()
            }
        );
        assert_eq!(enviando.escolher("nao"), None);
        assert_eq!(aberta.escolher("talvez"), None);
        assert_eq!(EstadoInteracao::SemMenu.escolher("sim"), None);
    }

    #[test]
    fn lista_pelo_tipo_e_opcoes_do_estado() {
        assert!(EstadoInteracao::Aberta(menu("list")).lista());
        assert!(!EstadoInteracao::Aberta(menu("button")).lista());
        assert_eq!(EstadoInteracao::Aberta(menu("list")).opcoes().len(), 2);
        assert!(EstadoInteracao::SemMenu.opcoes().is_empty());
    }
}

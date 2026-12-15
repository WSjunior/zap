//! Regras do tray: quando uma mensagem vira notificação, o texto da notificação e o total de
//! não lidas do ícone.

use jiff::{SignedDuration, Timestamp};

use zap_api::{MensagemUI, ResumoConversa};

use crate::agenda::atrasado_alem;

/// Mensagem que chega mais atrasada que isto (computador desligado, reconexão) não vira
/// notificação: aparece só no contador.
pub const ANTIGA_DEMAIS: SignedDuration = SignedDuration::from_mins(10);

/// Tamanho máximo do corpo da notificação, em caracteres, antes da reticência.
pub const LIMITE_CORPO: usize = 200;

/// O que o tray sabe sobre o usuário neste momento.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EstadoTray {
    /// Notificações pausadas até este instante (`None` = sem pausa).
    pub pausado_ate: Option<Timestamp>,
    /// Conversa aberta no cliente.
    pub conversa_em_foco: String,
    /// A janela do cliente está em foco.
    pub janela_focada: bool,
}

impl EstadoTray {
    /// As notificações estão pausadas em `agora`.
    #[must_use]
    pub fn pausado(&self, agora: Timestamp) -> bool {
        self.pausado_ate.is_some_and(|ate| agora < ate)
    }
}

/// Aplica as regras do WhatsApp: nada de conversa silenciada ou arquivada, nada das minhas
/// mensagens, nada de canal ou status, nada durante a pausa, nada da conversa que está na tela
/// com a janela em foco e nada de mensagem antiga demais.
pub fn deve_notificar(
    estado: &EstadoTray,
    conversa: &ResumoConversa,
    mensagem: &MensagemUI,
    agora: Timestamp,
) -> bool {
    let fora_da_lista =
        mensagem.conversa.ends_with("@newsletter") || mensagem.conversa.ends_with("@broadcast");
    let pausado = estado.pausado(agora);
    let em_foco = estado.janela_focada && estado.conversa_em_foco == mensagem.conversa;
    !(mensagem.de_mim
        || conversa.arquivada
        || silenciada(conversa, agora)
        || fora_da_lista
        || pausado
        || em_foco
        || antiga_demais(mensagem.em, agora))
}

/// Título (o nome da conversa) e corpo da notificação: o rótulo da mídia, `Autor: texto` em
/// grupo e o corte em [`LIMITE_CORPO`] caracteres.
pub fn texto_notificacao(conversa: &ResumoConversa, mensagem: &MensagemUI) -> (String, String) {
    let mut texto = mensagem
        .texto
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if let Some(rotulo) = rotulo(&mensagem.tipo) {
        if texto.is_empty() {
            texto = rotulo.to_owned();
        } else if mensagem.tipo != "documento" {
            texto = format!("{rotulo}: {texto}");
        }
    }
    if conversa.tipo == "grupo" && !mensagem.autor.is_empty() {
        texto = format!("{}: {texto}", mensagem.autor);
    }
    if texto.chars().count() > LIMITE_CORPO {
        texto = texto.chars().take(LIMITE_CORPO).chain(['…']).collect();
    }
    (conversa.nome.clone(), texto)
}

/// Total do ícone: mensagens não lidas e conversas com não lidas, sem as silenciadas e as
/// arquivadas; conversa marcada como não lida vale uma.
pub fn total_nao_lidas(conversas: &[ResumoConversa], agora: Timestamp) -> (i64, i64) {
    let mut mensagens = 0;
    let mut com_nao_lidas = 0;
    for c in conversas {
        if c.arquivada || silenciada(c, agora) {
            continue;
        }
        let n = if c.nao_lidas == 0 && c.marcada_nao_lida {
            1
        } else {
            c.nao_lidas
        };
        if n > 0 {
            mensagens += n;
            com_nao_lidas += 1;
        }
    }
    (mensagens, com_nao_lidas)
}

/// Silenciada para sempre (`-1`) ou até um instante ainda no futuro.
fn silenciada(conversa: &ResumoConversa, agora: Timestamp) -> bool {
    conversa.silenciada_ate == -1 || conversa.silenciada_ate > agora.as_second()
}

/// A mensagem chegou mais de [`ANTIGA_DEMAIS`] depois do horário dela.
fn antiga_demais(em: i64, agora: Timestamp) -> bool {
    atrasado_alem(em, agora, ANTIGA_DEMAIS)
}

/// Rótulo da mídia no corpo da notificação.
fn rotulo(tipo: &str) -> Option<&'static str> {
    match tipo {
        "imagem" => Some("Foto"),
        "video" => Some("Vídeo"),
        "audio" => Some("Áudio"),
        "documento" => Some("Documento"),
        "figurinha" => Some("Figurinha"),
        "outro" => Some("Mensagem"),
        "enquete" => Some("Enquete"),
        "contato" => Some("Contato"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agora() -> Timestamp {
        Timestamp::from_second(1_000_000).expect("instante válido")
    }

    fn grupo() -> ResumoConversa {
        ResumoConversa {
            jid: "g@g.us".to_owned(),
            nome: "Futebol".to_owned(),
            tipo: "grupo".to_owned(),
            ..ResumoConversa::default()
        }
    }

    fn recebida(texto: &str) -> MensagemUI {
        MensagemUI {
            conversa: "g@g.us".to_owned(),
            id: "A1".to_owned(),
            autor: "Marcos".to_owned(),
            tipo: "texto".to_owned(),
            texto: texto.to_owned(),
            em: agora().as_second(),
            ..MensagemUI::default()
        }
    }

    type Mudanca = fn(&mut ResumoConversa, &mut MensagemUI);

    #[test]
    fn deve_notificar_casos() {
        let casos: Vec<(&str, EstadoTray, Option<Mudanca>, bool)> = vec![
            ("mensagem comum", EstadoTray::default(), None, true),
            (
                "canal fora da lista de conversas",
                EstadoTray::default(),
                Some(|r, m| {
                    r.jid = "123@newsletter".to_owned();
                    m.conversa = "123@newsletter".to_owned();
                }),
                false,
            ),
            (
                "status fora da lista de conversas",
                EstadoTray::default(),
                Some(|r, m| {
                    r.jid = "status@broadcast".to_owned();
                    m.conversa = "status@broadcast".to_owned();
                }),
                false,
            ),
            (
                "silenciada até o futuro",
                EstadoTray::default(),
                Some(|r, _| r.silenciada_ate = 1_000_000 + 60),
                false,
            ),
            (
                "silenciada para sempre",
                EstadoTray::default(),
                Some(|r, _| r.silenciada_ate = -1),
                false,
            ),
            (
                "silêncio vencido",
                EstadoTray::default(),
                Some(|r, _| r.silenciada_ate = 1_000_000 - 1),
                true,
            ),
            (
                "arquivada",
                EstadoTray::default(),
                Some(|r, _| r.arquivada = true),
                false,
            ),
            (
                "minha",
                EstadoTray::default(),
                Some(|_, m| m.de_mim = true),
                false,
            ),
            (
                "conversa aberta com janela focada",
                EstadoTray {
                    conversa_em_foco: "g@g.us".to_owned(),
                    janela_focada: true,
                    ..EstadoTray::default()
                },
                None,
                false,
            ),
            (
                "conversa aberta sem foco",
                EstadoTray {
                    conversa_em_foco: "g@g.us".to_owned(),
                    ..EstadoTray::default()
                },
                None,
                true,
            ),
            (
                "outra conversa aberta e focada",
                EstadoTray {
                    conversa_em_foco: "x@g.us".to_owned(),
                    janela_focada: true,
                    ..EstadoTray::default()
                },
                None,
                true,
            ),
            (
                "pausado",
                EstadoTray {
                    pausado_ate: Some(agora() + SignedDuration::from_hours(1)),
                    ..EstadoTray::default()
                },
                None,
                false,
            ),
            (
                "pausa vencida",
                EstadoTray {
                    pausado_ate: Some(agora() - SignedDuration::from_mins(1)),
                    ..EstadoTray::default()
                },
                None,
                true,
            ),
            (
                "mensagem antiga (sincronização)",
                EstadoTray::default(),
                Some(|_, m| m.em = 1_000_000 - 3600),
                false,
            ),
        ];
        let mut falhas = Vec::new();
        for (nome, estado, muda, espera) in casos {
            let (mut r, mut m) = (grupo(), recebida("oi"));
            if let Some(muda) = muda {
                muda(&mut r, &mut m);
            }
            let veio = deve_notificar(&estado, &r, &m, agora());
            if veio != espera {
                falhas.push(format!("{nome}: veio {veio}, queria {espera}"));
            }
        }
        assert!(falhas.is_empty(), "{falhas:#?}");
    }

    #[test]
    fn texto_notificacao_casos() {
        let (titulo, corpo) = texto_notificacao(&grupo(), &recebida("alguém leva a bola?"));
        assert_eq!(
            (titulo.as_str(), corpo.as_str()),
            ("Futebol", "Marcos: alguém leva a bola?"),
            "grupo"
        );
        let direta = ResumoConversa {
            jid: "1@s.whatsapp.net".to_owned(),
            nome: "Ana".to_owned(),
            tipo: "direta".to_owned(),
            ..ResumoConversa::default()
        };
        let mut m = recebida("");
        m.tipo = "imagem".to_owned();
        m.texto = "praia".to_owned();
        let (titulo, corpo) = texto_notificacao(&direta, &m);
        assert_eq!(
            (titulo.as_str(), corpo.as_str()),
            ("Ana", "Foto: praia"),
            "direta com mídia"
        );
        m.tipo = "audio".to_owned();
        m.texto = String::new();
        assert_eq!(texto_notificacao(&direta, &m).1, "Áudio", "áudio");
        let longo = recebida(&"a".repeat(300));
        let (_, corpo) = texto_notificacao(&grupo(), &longo);
        assert!(
            corpo.chars().count() <= 210,
            "corpo deveria ser cortado: {}",
            corpo.chars().count()
        );
    }

    #[test]
    fn total_nao_lidas_conta_como_o_icone() {
        let conversa = |jid: &str, nao_lidas: i64| ResumoConversa {
            jid: jid.to_owned(),
            nao_lidas,
            ..ResumoConversa::default()
        };
        let cs = vec![
            conversa("a", 3),
            ResumoConversa {
                silenciada_ate: -1,
                ..conversa("b", 2)
            },
            ResumoConversa {
                arquivada: true,
                ..conversa("c", 5)
            },
            ResumoConversa {
                marcada_nao_lida: true,
                ..conversa("d", 0)
            },
            ResumoConversa {
                silenciada_ate: 1_000_000 - 10,
                ..conversa("e", 1)
            },
        ];
        assert_eq!(total_nao_lidas(&cs, agora()), (5, 3));
    }
}

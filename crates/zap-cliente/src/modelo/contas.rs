//! As contas deste computador: quais existem e quais são de agente, e, para a barra da esquerda,
//! quem são as outras, quantas conversas não lidas têm e o que reler a cada evento do serviço
//! delas.

use std::io;
use std::path::Path;

use zap_api::{EstadoConexao, Evento, ListaConversas, Perfil};
use zap_sock::Notificacao;

use crate::api::{ConversaExt, Resultado, Transporte, codificar};

/// Uma conta da pasta de dados e o papel dela, lido do `conta.toml` da conta (o mesmo arquivo
/// que o serviço lê na subida).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContaDaPasta {
    pub nome: String,
    /// A conta é de agente: tem as configurações do agente e não tem a agenda.
    pub agente: bool,
}

/// As contas de `raiz`, a pessoal primeiro, com o papel de cada uma. O `conta.toml` que não se lê
/// deixa a conta como comum, com o motivo no log: o serviço dela também não sobe com ele.
///
/// # Errors
///
/// A falha ao listar a pasta `contas/`.
pub(crate) fn contas_da_pasta(raiz: &Path) -> io::Result<Vec<ContaDaPasta>> {
    let contas = zap_sock::papeis_das_contas(raiz).map_err(io::Error::other)?;
    Ok(contas
        .into_iter()
        .map(|(nome, lida)| {
            let agente = lida
                .inspect_err(|erro| log::warn!("conta {nome}: {erro}"))
                .is_ok_and(|politica| politica.is_some());
            ContaDaPasta { nome, agente }
        })
        .collect())
}

/// O que a barra mostra de outra conta.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ResumoConta {
    /// JID da conta; vazio sem sessão.
    pub eu: String,
    /// O nome do perfil no WhatsApp.
    pub nome: String,
    /// A conta ainda não foi conectada a um celular.
    pub falta_conectar: bool,
    pub nao_lidas: usize,
}

/// O que reler da conta depois de uma notificação; a ordem é do mais barato ao mais completo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Releitura {
    /// Só as não lidas.
    NaoLidas,
    /// Quem é a conta, a foto e as não lidas.
    Tudo,
}

impl ResumoConta {
    /// Lê a conta inteira pelo serviço dela. O perfil que falha só deixa o nome vazio.
    pub(crate) fn ler(servico: &impl Transporte) -> Resultado<Self> {
        let estado: EstadoConexao = servico.obter("/api/estado")?;
        if estado.pareamento.is_some() {
            return Ok(Self {
                falta_conectar: true,
                ..Self::default()
            });
        }
        let perfil: Perfil = servico.obter("/api/perfil").unwrap_or_default();
        Ok(Self {
            eu: estado.eu,
            nome: perfil.nome,
            falta_conectar: false,
            nao_lidas: nao_lidas(servico)?,
        })
    }

    /// Como a conta é chamada na barra: o nome do perfil, o telefone ou o `nome` da pasta.
    pub(crate) fn rotulo(&self, nome: &str) -> String {
        let telefone = self.eu.split(['@', ':']).next().unwrap_or_default();
        if !self.nome.is_empty() {
            self.nome.clone()
        } else if !telefone.is_empty() {
            format!("+{telefone}")
        } else {
            nome.to_owned()
        }
    }
}

/// Quantas conversas da lista principal têm mensagem não lida, como o selo da própria janela.
pub(crate) fn nao_lidas(servico: &impl Transporte) -> Resultado<usize> {
    let lista: ListaConversas = servico.obter("/api/conversas")?;
    Ok(lista.conversas.iter().filter(|c| c.nao_lida()).count())
}

/// A foto do perfil da conta `eu`; `None` sem foto ou enquanto o serviço a busca.
pub(crate) fn foto(servico: &impl Transporte, eu: &str) -> Option<Vec<u8>> {
    if eu.is_empty() {
        return None;
    }
    servico
        .bytes(&format!("/api/conversas/{}/foto?v=eu", codificar(eu)))
        .ok()
}

/// O que a notificação do serviço da conta `eu` pede para reler.
pub(crate) fn releitura(notificacao: &Notificacao, eu: &str) -> Option<Releitura> {
    match notificacao {
        Notificacao::Conectado => Some(Releitura::Tudo),
        Notificacao::Evento(evento) => match evento {
            Evento::Recarregar | Evento::Pareamento(_) => Some(Releitura::Tudo),
            // A foto da própria conta chegou ou mudou.
            Evento::Conversa(c) if !eu.is_empty() && c.jid == eu => Some(Releitura::Tudo),
            Evento::Conversa(_) | Evento::Mensagem(_) | Evento::Automacao => {
                Some(Releitura::NaoLidas)
            }
            _ => None,
        },
        Notificacao::Desconectado(_) | Notificacao::EventoInvalido(_) => None,
    }
}

#[cfg(test)]
mod testes {
    use zap_api::SoJid;

    use super::*;
    use crate::falso::TransporteFalso;

    const EU: &str = "5511900000000@s.whatsapp.net";

    #[test]
    fn contas_da_pasta_com_o_papel_lido_do_conta_toml() {
        let raiz = tempfile::tempdir().unwrap();
        for nome in ["loja", "familia", "quebrada"] {
            std::fs::create_dir_all(raiz.path().join("contas").join(nome)).unwrap();
        }
        let politica =
            zap_regras::agente::Politica::nova("5511900000001", &[], &[]).expect("política");
        zap_sock::gravar_conta(raiz.path(), "loja", &politica).unwrap();
        std::fs::write(
            raiz.path().join("contas/quebrada/conta.toml"),
            "tipo = \"robo\"",
        )
        .unwrap();
        let conta = |nome: &str, agente: bool| ContaDaPasta {
            nome: nome.into(),
            agente,
        };
        assert_eq!(
            contas_da_pasta(raiz.path()).unwrap(),
            [
                conta("pessoal", false),
                conta("familia", false),
                conta("loja", true),
                conta("quebrada", false),
            ]
        );
    }

    #[test]
    fn conta_conectada_mostra_o_perfil_e_as_conversas_nao_lidas() {
        let t = TransporteFalso::default();
        t.responde("GET /api/estado", &format!(r#"{{"conectado":true,"eu":"{EU}"}}"#))
            .responde("GET /api/perfil", r#"{"nome":"Loja"}"#)
            .responde(
                "GET /api/conversas",
                r#"{"conversas":[{"jid":"1","naoLidas":7},{"jid":"2"},{"jid":"3","marcadaNaoLida":true}]}"#,
            );
        let resumo = ResumoConta::ler(&t).unwrap();
        assert_eq!(
            resumo,
            ResumoConta {
                eu: EU.into(),
                nome: "Loja".into(),
                falta_conectar: false,
                nao_lidas: 2,
            }
        );
        assert_eq!(resumo.rotulo("conta-2"), "Loja");
    }

    #[test]
    fn conta_sem_sessao_so_consulta_o_estado() {
        let t = TransporteFalso::default();
        t.responde("GET /api/estado", r#"{"pareamento":{}}"#);
        let resumo = ResumoConta::ler(&t).unwrap();
        assert!(resumo.falta_conectar);
        assert_eq!(resumo.rotulo("conta-2"), "conta-2");
        assert_eq!(t.rotas(), ["GET /api/estado"]);
    }

    #[test]
    fn sem_nome_no_perfil_vale_o_telefone() {
        let t = TransporteFalso::default();
        t.responde("GET /api/estado", &format!(r#"{{"eu":"{EU}"}}"#))
            .recusa("GET /api/perfil", 502, "sem resposta")
            .responde("GET /api/conversas", r#"{"conversas":[]}"#);
        assert_eq!(
            ResumoConta::ler(&t).unwrap().rotulo("agentes"),
            "+5511900000000"
        );
    }

    #[test]
    fn so_os_eventos_que_mudam_a_barra_pedem_releitura() {
        let conversa = |jid: &str| Notificacao::Evento(Evento::Conversa(SoJid { jid: jid.into() }));
        assert_eq!(
            releitura(&Notificacao::Conectado, EU),
            Some(Releitura::Tudo)
        );
        assert_eq!(releitura(&conversa(EU), EU), Some(Releitura::Tudo));
        assert_eq!(
            releitura(&conversa("1@g.us"), EU),
            Some(Releitura::NaoLidas)
        );
        assert_eq!(releitura(&Notificacao::Evento(Evento::Politica), EU), None);
        assert!(
            Releitura::Tudo > Releitura::NaoLidas,
            "a mais completa vence"
        );
    }
}

//! A conta de agente: a marca e a política no `conta.toml` da pasta da conta, e quem pode fazer
//! pedidos ao agente (na conversa direta e por menção num grupo autorizado).
//!
//! Sem I/O: quem lê e grava o arquivo passa o conteúdo; o instante atual também vem de fora.

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use waproto::whatsapp as wa;

use crate::contas::{self, ErroContas};
use crate::jid::Jid;

/// O arquivo da conta, na pasta dela.
pub const ARQUIVO: &str = "conta.toml";

/// O único `tipo` aceito no arquivo.
const TIPO_AGENTE: &str = "agente";

/// Idade máxima da mensagem: menção mais antiga que isso (reentrega, histórico) é ignorada.
pub const IDADE_MAXIMA: SignedDuration = SignedDuration::from_mins(5);
/// Folga para relógio adiantado do remetente.
pub const FOLGA_FUTURA: SignedDuration = SignedDuration::from_mins(1);

/// Falha ao ler ou montar a configuração da conta de agente.
#[derive(Debug, Error)]
pub enum ErroConta {
    /// O arquivo não é TOML ou tem campo desconhecido.
    #[error("conta.toml inválido: {0}")]
    Formato(String),
    /// `tipo` diferente de `agente`.
    #[error("tipo de conta desconhecido: {0:?} (o único aceito é \"agente\")")]
    Tipo(String),
    /// Conta de agente sem dono.
    #[error("a conta de agente precisa de um dono: zap contas agente <nome> --dono <número>")]
    SemDono,
    /// A conta principal marcada como de agente.
    #[error("a conta principal não pode ser conta de agente")]
    Principal,
    /// O dono não é um número com DDI e DDD.
    #[error("dono inválido: {0}")]
    Dono(#[source] ErroContas),
    /// Um autorizado não é um número com DDI e DDD.
    #[error("autorizado inválido: {0}")]
    Autorizado(#[source] ErroContas),
    /// Um grupo autorizado não é `<número>@g.us`.
    #[error("grupo autorizado inválido: {0:?} (esperado <número>@g.us)")]
    Grupo(String),
}

/// O que o `conta.toml` guarda.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Arquivo {
    tipo: String,
    #[serde(default)]
    dono: String,
    #[serde(default)]
    autorizados: Vec<String>,
    #[serde(default)]
    grupos: Vec<String>,
}

/// Quem pode pedir ao agente de uma conta: o dono, os autorizados e os grupos autorizados, em
/// JIDs completos, ordenados e sem repetição.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Politica {
    dono: String,
    /// Inclui o dono.
    autorizados: Vec<String>,
    grupos: Vec<String>,
}

impl Politica {
    /// Monta a política a partir do que a pessoa informou: números com ou sem DDI formatado e
    /// JIDs de grupo.
    ///
    /// # Errors
    ///
    /// [`ErroConta::SemDono`], [`ErroConta::Dono`], [`ErroConta::Autorizado`] ou
    /// [`ErroConta::Grupo`] no primeiro valor fora do formato.
    pub fn nova(dono: &str, autorizados: &[String], grupos: &[String]) -> Result<Self, ErroConta> {
        if dono.trim().is_empty() {
            return Err(ErroConta::SemDono);
        }
        let dono = contas::normalizar_destino(dono).map_err(ErroConta::Dono)?;
        let mut autorizados =
            contas::normalizar_lista(autorizados, false).map_err(ErroConta::Autorizado)?;
        autorizados.push(dono.clone());
        autorizados.sort();
        autorizados.dedup();
        let mut lista = Vec::with_capacity(grupos.len());
        for grupo in grupos {
            let grupo = grupo.trim();
            if !contas::grupo_valido(grupo) {
                return Err(ErroConta::Grupo(grupo.to_owned()));
            }
            lista.push(grupo.to_owned());
        }
        lista.sort();
        lista.dedup();
        Ok(Self {
            dono,
            autorizados,
            grupos: lista,
        })
    }

    /// O dono: recebe os avisos e os menus de aprovação.
    pub fn dono(&self) -> &str {
        &self.dono
    }

    /// Os autorizados, com o dono.
    pub fn autorizados(&self) -> &[String] {
        &self.autorizados
    }

    /// Os grupos autorizados.
    pub fn grupos(&self) -> &[String] {
        &self.grupos
    }

    /// Os autorizados além do dono.
    pub fn outros_autorizados(&self) -> impl Iterator<Item = &String> {
        self.autorizados.iter().filter(|a| **a != self.dono)
    }

    /// Se `jid` é o dono.
    pub fn e_dono(&self, jid: &str) -> bool {
        self.dono == jid
    }

    /// Se a conversa direta com `jid` pode fazer pedidos: é de telefone e está nos autorizados.
    pub fn autoriza_conversa(&self, jid: &str) -> bool {
        jid.ends_with("@s.whatsapp.net") && self.autorizados.iter().any(|a| a == jid)
    }

    /// Se `jid` é um grupo autorizado.
    pub fn autoriza_grupo(&self, jid: &str) -> bool {
        self.grupos.iter().any(|g| g == jid)
    }
}

/// Interpreta o `conta.toml` da conta `conta`: quem tem o arquivo é conta de agente.
///
/// # Errors
///
/// [`ErroConta::Formato`], [`ErroConta::Tipo`], [`ErroConta::Principal`] e os de
/// [`Politica::nova`].
pub fn ler(conta: &str, conteudo: &str) -> Result<Politica, ErroConta> {
    let arquivo: Arquivo =
        toml::from_str(conteudo).map_err(|e| ErroConta::Formato(e.message().to_owned()))?;
    if arquivo.tipo != TIPO_AGENTE {
        return Err(ErroConta::Tipo(arquivo.tipo));
    }
    if contas::e_principal(conta) {
        return Err(ErroConta::Principal);
    }
    Politica::nova(&arquivo.dono, &arquivo.autorizados, &arquivo.grupos)
}

/// O `conta.toml` de uma conta de agente com a `politica`. O dono não se repete nos autorizados.
///
/// # Errors
///
/// [`ErroConta::Formato`] quando o TOML não pode ser montado.
pub fn gravar(politica: &Politica) -> Result<String, ErroConta> {
    let arquivo = Arquivo {
        tipo: TIPO_AGENTE.to_owned(),
        dono: politica.dono.clone(),
        autorizados: politica.outros_autorizados().cloned().collect(),
        grupos: politica.grupos.clone(),
    };
    toml::to_string(&arquivo).map_err(|e| ErroConta::Formato(e.to_string()))
}

/// A mensagem recebida num grupo, como o evento do protocolo a descreve.
#[derive(Debug, Clone, Copy)]
pub struct Mencao<'a> {
    /// JID da conversa.
    pub conversa: &'a str,
    /// A conversa é um grupo.
    pub grupo: bool,
    /// Enviada pela própria conta.
    pub de_mim: bool,
    /// Horário da mensagem.
    pub em: Timestamp,
    /// Telefone (PN) autenticado do remetente; vazio quando não se sabe.
    pub solicitante: &'a str,
    /// O conteúdo recebido.
    pub mensagem: &'a wa::Message,
}

/// Os JIDs da própria conta de agente: telefone e `@lid` (vazio quando a conta ainda não sabe).
#[derive(Debug, Clone, Copy)]
pub struct ContaPropria<'a> {
    pub jid: &'a str,
    pub lid: &'a str,
}

/// A mensagem é um pedido ao agente num grupo: vem de um grupo autorizado, não é da própria
/// conta, é de um autorizado, tem no máximo cinco minutos (e no máximo um minuto no futuro) e o
/// conteúdo recebido menciona diretamente a conta, sem `@todos` e sem ser encaminhado. Menção
/// dentro de citação não conta.
pub fn autoriza_mencao(
    mencao: &Mencao<'_>,
    politica: &Politica,
    conta: ContaPropria<'_>,
    agora: Timestamp,
) -> bool {
    if mencao.solicitante.is_empty() || !mencao.grupo || mencao.de_mim {
        return false;
    }
    let no_grupo = sem_dispositivo(mencao.conversa).is_some_and(|g| politica.autoriza_grupo(&g));
    if !no_grupo || !politica.autoriza_conversa(mencao.solicitante) || !recente(mencao.em, agora) {
        return false;
    }
    let Some(contexto) = contexto_recebido(mencao.mensagem) else {
        return false;
    };
    if contexto.non_jid_mentions.unwrap_or_default() != 0
        || contexto.is_forwarded.unwrap_or_default()
    {
        return false;
    }
    let propria: Vec<String> = [conta.jid, conta.lid]
        .into_iter()
        .filter(|j| !j.is_empty())
        .filter_map(sem_dispositivo)
        .collect();
    contexto
        .mentioned_jid
        .iter()
        .filter_map(|j| sem_dispositivo(j))
        .any(|j| propria.contains(&j))
}

/// Se a mensagem de `em` é recente: tem no máximo [`IDADE_MAXIMA`] e está no máximo
/// [`FOLGA_FUTURA`] no futuro.
pub fn recente(em: Timestamp, agora: Timestamp) -> bool {
    agora
        .checked_sub(IDADE_MAXIMA)
        .is_ok_and(|limite| em >= limite)
        && agora
            .checked_add(FOLGA_FUTURA)
            .is_ok_and(|limite| em <= limite)
}

/// O contexto do conteúdo efetivamente recebido (texto, imagem, vídeo, áudio ou documento, o
/// primeiro presente); nunca o de uma citação.
pub fn contexto_recebido(m: &wa::Message) -> Option<&wa::ContextInfo> {
    if let Some(x) = m.extended_text_message.as_option() {
        x.context_info.as_option()
    } else if let Some(x) = m.image_message.as_option() {
        x.context_info.as_option()
    } else if let Some(x) = m.video_message.as_option() {
        x.context_info.as_option()
    } else if let Some(x) = m.audio_message.as_option() {
        x.context_info.as_option()
    } else if let Some(x) = m.document_message.as_option() {
        x.context_info.as_option()
    } else {
        None
    }
}

/// O JID sem dispositivo, como texto; `None` quando não é JID.
fn sem_dispositivo(texto: &str) -> Option<String> {
    Jid::ler(texto).map(|j| j.sem_dispositivo().to_string())
}

#[cfg(test)]
mod tests {
    use waproto::protobuf::MessageField;
    use waproto::whatsapp::message::ExtendedTextMessage;

    use super::*;

    const DONO: &str = "5511900000001@s.whatsapp.net";
    const AMIGO: &str = "5511900000002@s.whatsapp.net";
    const GRUPO: &str = "120363000000000001@g.us";
    const BOT: &str = "5500000000000@s.whatsapp.net";
    const BOT_LID: &str = "777@lid";

    fn textos(lista: &[&str]) -> Vec<String> {
        lista.iter().map(|s| (*s).to_owned()).collect()
    }

    fn politica() -> Politica {
        Politica::nova(
            "+55 (11) 90000-0001",
            &textos(&["5511900000002"]),
            &textos(&[GRUPO]),
        )
        .expect("política válida")
    }

    #[test]
    fn arquivo_de_agente_vira_politica_com_o_dono_entre_os_autorizados() {
        let conteudo = r#"
tipo = "agente"
dono = "5511900000001"
autorizados = ["+55 11 90000-0002", "5511900000002@s.whatsapp.net"]
grupos = ["120363000000000001@g.us"]
"#;
        let p = ler("loja", conteudo).expect("arquivo válido");
        assert_eq!(p.dono(), DONO);
        assert_eq!(p.autorizados(), textos(&[DONO, AMIGO]));
        assert_eq!(p.grupos(), textos(&[GRUPO]));
    }

    #[test]
    fn arquivo_invalido_e_recusado_com_o_motivo() {
        let casos = [
            ("tipo = \"bot\"\ndono = \"5511900000001\"", "tipo"),
            ("tipo = \"agente\"", "dono"),
            ("tipo = \"agente\"\ndono = \"123\"", "dono"),
            (
                "tipo = \"agente\"\ndono = \"5511900000001\"\nautorizados = [\"1@g.us\"]",
                "autorizado",
            ),
            (
                "tipo = \"agente\"\ndono = \"5511900000001\"\ngrupos = [\"5511900000002\"]",
                "grupo",
            ),
            (
                "tipo = \"agente\"\ndono = \"5511900000001\"\ncor = 1",
                "inválido",
            ),
            ("não é toml", "inválido"),
        ];
        for (conteudo, motivo) in casos {
            let erro = ler("loja", conteudo).expect_err(conteudo).to_string();
            assert!(erro.contains(motivo), "{conteudo:?}: {erro}");
        }
    }

    #[test]
    fn conta_principal_nunca_e_de_agente() {
        let conteudo = "tipo = \"agente\"\ndono = \"5511900000001\"";
        assert!(matches!(
            ler(contas::PESSOAL, conteudo),
            Err(ErroConta::Principal)
        ));
    }

    #[test]
    fn gravar_e_ler_devolve_a_mesma_politica() {
        let p = politica();
        let texto = gravar(&p).expect("gravado");
        assert!(texto.contains("tipo = \"agente\""), "{texto}");
        assert_eq!(ler("loja", &texto).expect("lido"), p);
        assert!(
            !texto.contains("autorizados = [\"5511900000001"),
            "o dono não se repete nos autorizados: {texto}"
        );
    }

    #[test]
    fn conversa_direta_so_de_autorizado_e_grupo_so_da_lista() {
        let p = politica();
        assert!(p.e_dono(DONO));
        assert!(!p.e_dono(AMIGO));
        assert!(p.autoriza_conversa(DONO));
        assert!(p.autoriza_conversa(AMIGO));
        assert!(!p.autoriza_conversa("5511900000003@s.whatsapp.net"));
        assert!(!p.autoriza_conversa(GRUPO), "grupo não é conversa direta");
        assert!(p.autoriza_grupo(GRUPO));
        assert!(!p.autoriza_grupo("120363000000000002@g.us"));
    }

    fn texto(contexto: wa::ContextInfo) -> wa::Message {
        let mut texto = ExtendedTextMessage::default();
        texto.text = Some("@bot faz imagem".to_owned());
        texto.context_info = MessageField::some(contexto);
        let mut m = wa::Message::default();
        m.extended_text_message = MessageField::some(texto);
        m
    }

    fn agora() -> Timestamp {
        Timestamp::from_second(1_800_000_000).expect("instante do teste")
    }

    struct Caso {
        nome: &'static str,
        remetente: &'static str,
        grupo: &'static str,
        mencoes: &'static [&'static str],
        todos: u32,
        propria: bool,
        citada: bool,
        encaminhada: bool,
        idade: SignedDuration,
        esperado: bool,
    }

    const PADRAO: Caso = Caso {
        nome: "",
        remetente: DONO,
        grupo: GRUPO,
        mencoes: &[BOT],
        todos: 0,
        propria: false,
        citada: false,
        encaminhada: false,
        idade: SignedDuration::ZERO,
        esperado: false,
    };

    #[test]
    fn mencao_direta_de_autorizado_em_grupo_autorizado() {
        let casos = [
            Caso {
                nome: "dono",
                esperado: true,
                ..PADRAO
            },
            Caso {
                nome: "outro autorizado",
                remetente: AMIGO,
                esperado: true,
                ..PADRAO
            },
            Caso {
                nome: "menção ao LID da conta",
                mencoes: &[BOT_LID],
                esperado: true,
                ..PADRAO
            },
            Caso {
                nome: "menção ao aparelho da conta",
                mencoes: &["5500000000000:12@s.whatsapp.net"],
                esperado: true,
                ..PADRAO
            },
            Caso {
                nome: "um minuto no futuro",
                idade: SignedDuration::from_secs(60),
                esperado: true,
                ..PADRAO
            },
            Caso {
                nome: "não autorizado",
                remetente: "5511900000003@s.whatsapp.net",
                ..PADRAO
            },
            Caso {
                nome: "sem menção",
                mencoes: &[],
                ..PADRAO
            },
            Caso {
                nome: "menção dentro de citação",
                citada: true,
                ..PADRAO
            },
            Caso {
                nome: "@todos",
                todos: 1,
                ..PADRAO
            },
            Caso {
                nome: "encaminhada",
                encaminhada: true,
                ..PADRAO
            },
            Caso {
                nome: "grupo fora da lista",
                grupo: "120363000000000002@g.us",
                ..PADRAO
            },
            Caso {
                nome: "da própria conta",
                propria: true,
                ..PADRAO
            },
            Caso {
                nome: "antiga",
                idade: SignedDuration::from_mins(-10),
                ..PADRAO
            },
            Caso {
                nome: "mais de um minuto no futuro",
                idade: SignedDuration::from_secs(61),
                ..PADRAO
            },
            Caso {
                nome: "remetente desconhecido",
                remetente: "",
                ..PADRAO
            },
        ];
        let p = politica();
        let conta = ContaPropria {
            jid: BOT,
            lid: BOT_LID,
        };
        for c in casos {
            let mut contexto = wa::ContextInfo::default();
            contexto.mentioned_jid = c.mencoes.iter().map(|&j| j.to_owned()).collect();
            contexto.non_jid_mentions = Some(c.todos);
            contexto.is_forwarded = Some(c.encaminhada);
            let mut mensagem = texto(contexto);
            if c.citada {
                let mut citacao = wa::ContextInfo::default();
                citacao.quoted_message = MessageField::some(mensagem.clone());
                mensagem = texto(citacao);
            }
            let mencao = Mencao {
                conversa: c.grupo,
                grupo: true,
                de_mim: c.propria,
                em: agora() + c.idade,
                solicitante: c.remetente,
                mensagem: &mensagem,
            };
            assert_eq!(
                autoriza_mencao(&mencao, &p, conta, agora()),
                c.esperado,
                "{}",
                c.nome
            );
        }
    }

    #[test]
    fn mencao_fora_de_grupo_ou_sem_o_lid_da_conta_nao_vale() {
        let p = politica();
        let mut contexto = wa::ContextInfo::default();
        contexto.mentioned_jid = vec![BOT.to_owned()];
        let mensagem = texto(contexto);
        let direta = Mencao {
            conversa: GRUPO,
            grupo: false,
            de_mim: false,
            em: agora(),
            solicitante: DONO,
            mensagem: &mensagem,
        };
        let conta = ContaPropria {
            jid: BOT,
            lid: BOT_LID,
        };
        assert!(
            !autoriza_mencao(&direta, &p, conta, agora()),
            "evento que não é de grupo"
        );
        let mut ao_lid = wa::ContextInfo::default();
        ao_lid.mentioned_jid = vec!["@lid".to_owned(), String::new()];
        let mensagem = texto(ao_lid);
        let vazia = Mencao {
            grupo: true,
            mensagem: &mensagem,
            ..direta
        };
        let sem_lid = ContaPropria { jid: BOT, lid: "" };
        assert!(
            !autoriza_mencao(&vazia, &p, sem_lid, agora()),
            "sem o LID da conta, menção vazia não autoriza"
        );
    }
}

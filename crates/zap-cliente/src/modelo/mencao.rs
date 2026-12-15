//! Menções no compositor dos grupos: a lista de sugestões do `@termo`, com a escolhida pelas
//! setas, e o texto que sai no envio.
//!
//! O campo mostra `@Nome`, como o celular; o WhatsApp precisa de `@<usuário do JID>` no texto e do
//! JID na lista de menções, então o envio troca cada `@Nome` de participante pelo usuário dele.

use zap_api::ParticipanteGrupo;

use crate::modelo::numero::{SEM_NOME, numero_do_participante};

/// Quantas sugestões a lista mostra.
const LIMITE_SUGESTOES: usize = 8;
/// Menor número que um `@` digitado à mão precisa ter para valer como menção.
const MINIMO_DIGITOS: usize = 5;

/// Uma pessoa sugerida para o `@termo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sugestao {
    pub(crate) nome: String,
    pub(crate) jid: String,
    /// O telefone com `+`, quando se sabe; o `@lid` sem telefone não mostra número.
    pub(crate) telefone: Option<String>,
    /// O que entra no campo depois do `@` ao escolher.
    pub(crate) texto: String,
}

/// As sugestões abertas e a escolhida (a que o Enter e o Tab completam).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Sugestoes {
    pub(crate) itens: Vec<Sugestao>,
    pub(crate) escolhida: usize,
}

impl Sugestoes {
    /// As sugestões para o texto antes do cursor, quando ele termina em `@termo`; a primeira fica
    /// escolhida.
    pub(crate) fn para(antes_do_cursor: &str, participantes: &[ParticipanteGrupo]) -> Self {
        let Some(termo) = termo_em_aberto(antes_do_cursor) else {
            return Self::default();
        };
        let t = crate::modelo::lista::normalizar(termo);
        let itens = participantes
            .iter()
            .filter(|p| !p.eu)
            .map(|p| (p, numero_do_participante(p)))
            .filter(|(p, telefone)| {
                crate::modelo::lista::normalizar(&p.nome).contains(&t)
                    || telefone.as_ref().is_some_and(|n| n.contains(&t))
            })
            .take(LIMITE_SUGESTOES)
            .map(|(p, telefone)| Sugestao {
                nome: if p.nome.is_empty() {
                    telefone.clone().unwrap_or_else(|| SEM_NOME.to_owned())
                } else {
                    p.nome.clone()
                },
                jid: p.jid.clone(),
                // Sem nome, o usuário do JID: o envio o reconhece como menção digitada.
                texto: if p.nome.is_empty() {
                    p.jid.split('@').next().unwrap_or_default().to_owned()
                } else {
                    p.nome.clone()
                },
                telefone,
            })
            .collect();
        Self {
            itens,
            escolhida: 0,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.itens.is_empty()
    }

    /// A escolhida, para o Enter e o Tab.
    pub(crate) fn atual(&self) -> Option<&Sugestao> {
        self.itens.get(self.escolhida)
    }

    /// Seta para cima: a anterior, voltando à última depois da primeira.
    pub(crate) fn subir(&mut self) {
        if !self.itens.is_empty() {
            self.escolhida = self
                .escolhida
                .checked_sub(1)
                .unwrap_or(self.itens.len() - 1);
        }
    }

    /// Seta para baixo: a seguinte, voltando à primeira depois da última.
    pub(crate) fn descer(&mut self) {
        if !self.itens.is_empty() {
            self.escolhida = (self.escolhida + 1) % self.itens.len();
        }
    }
}

/// O `termo` quando o texto termina em `@termo` no começo de uma palavra, sem espaço no termo.
fn termo_em_aberto(antes: &str) -> Option<&str> {
    let at = antes.rfind('@')?;
    let termo = &antes[at + 1..];
    let colado = antes[..at]
        .chars()
        .next_back()
        .is_some_and(char::is_alphanumeric);
    (!termo.contains(char::is_whitespace) && !colado).then_some(termo)
}

/// O texto do campo ao escolher a sugestão: `@Nome ` no lugar do `@termo` antes do cursor.
pub(crate) fn texto_completado(nome: &str) -> String {
    format!("@{nome} ")
}

/// O texto e os JIDs mencionados que saem no envio: cada `@Nome` de participante vira
/// `@<usuário do JID>` (o nome mais longo primeiro, para "Ana Paula" não virar "Ana"), e um
/// `@<número>` digitado à mão de participante também menciona.
pub(crate) fn para_envio(
    texto: &str,
    participantes: &[ParticipanteGrupo],
) -> (String, Vec<String>) {
    if !texto.contains('@') {
        return (texto.to_owned(), Vec::new());
    }
    let mut outros: Vec<&ParticipanteGrupo> = participantes
        .iter()
        .filter(|p| !p.eu && !p.nome.is_empty())
        .collect();
    outros.sort_by_key(|p| std::cmp::Reverse(p.nome.chars().count()));
    let mut saida = texto.to_owned();
    for p in outros {
        let usuario = p.jid.split('@').next().unwrap_or_default();
        saida = trocar_mencao(&saida, &p.nome, usuario);
    }
    let mut mencoes: Vec<String> = Vec::new();
    for pedaco in saida.split('@').skip(1) {
        let numero: String = pedaco.chars().take_while(char::is_ascii_digit).collect();
        if numero.len() < MINIMO_DIGITOS {
            continue;
        }
        let prefixo = format!("{numero}@");
        if let Some(p) = participantes.iter().find(|p| p.jid.starts_with(&prefixo))
            && !mencoes.contains(&p.jid)
        {
            mencoes.push(p.jid.clone());
        }
    }
    (saida, mencoes)
}

/// Troca cada `@nome` inteiro (seguido de fim, espaço ou pontuação) por `@usuario`.
fn trocar_mencao(texto: &str, nome: &str, usuario: &str) -> String {
    let alvo = format!("@{nome}");
    let mut saida = String::with_capacity(texto.len());
    let mut resto = texto;
    while let Some(i) = resto.find(&alvo) {
        let depois = &resto[i + alvo.len()..];
        let inteiro = depois.chars().next().is_none_or(|c| !c.is_alphanumeric());
        saida.push_str(&resto[..i]);
        if inteiro {
            saida.push('@');
            saida.push_str(usuario);
        } else {
            saida.push_str(&alvo);
        }
        resto = depois;
    }
    saida.push_str(resto);
    saida
}

#[cfg(test)]
mod tests {
    use super::*;

    fn participante(jid: &str, telefone: &str, nome: &str) -> ParticipanteGrupo {
        ParticipanteGrupo {
            jid: jid.to_owned(),
            telefone: telefone.to_owned(),
            nome: nome.to_owned(),
            ..ParticipanteGrupo::default()
        }
    }

    fn grupo() -> Vec<ParticipanteGrupo> {
        vec![
            participante("100000000000001@lid", "", "Brendon Programador"),
            participante(
                "100000000000002@lid",
                "5500000000002@s.whatsapp.net",
                "Bruna",
            ),
            participante("5500000000003@s.whatsapp.net", "", "Ana"),
            participante("100000000000004@lid", "", "Ana Paula"),
            ParticipanteGrupo {
                eu: true,
                ..participante("5500000000009@s.whatsapp.net", "", "Eu")
            },
        ]
    }

    #[test]
    fn mencao_lid_sem_telefone_nao_mostra_numero() {
        let s = Sugestoes::para("oi @br", &grupo());
        assert_eq!(
            s.itens
                .iter()
                .map(|i| (i.nome.as_str(), i.telefone.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("Brendon Programador", None),
                ("Bruna", Some("+5500000000002"))
            ]
        );
        assert_eq!(
            Sugestoes::para("@an", &grupo()).itens[0]
                .telefone
                .as_deref(),
            Some("+5500000000003")
        );
    }

    #[test]
    fn mencao_de_quem_nao_tem_nome_vai_pelo_numero() {
        let sem_nome = [participante("5500000000005@s.whatsapp.net", "", "")];
        let s = Sugestoes::para("@55", &sem_nome);
        let item = s.atual().expect("sugestão");
        assert_eq!(item.texto, "5500000000005");
        let (texto, mencoes) = para_envio(&texto_completado(&item.texto), &sem_nome);
        assert_eq!(
            (texto.as_str(), mencoes),
            (
                "@5500000000005 ",
                vec!["5500000000005@s.whatsapp.net".to_owned()]
            )
        );
    }

    #[test]
    fn mencao_so_abre_no_comeco_de_palavra_e_sem_espaco() {
        assert!(Sugestoes::para("email@br", &grupo()).is_empty());
        assert!(Sugestoes::para("@br x", &grupo()).is_empty());
        assert!(Sugestoes::para("sem arroba", &grupo()).is_empty());
        assert!(
            Sugestoes::para("@eu", &grupo()).is_empty(),
            "não sugere a própria conta"
        );
    }

    #[test]
    fn mencao_setas_trocam_a_escolhida_em_volta() {
        let mut s = Sugestoes::para("@b", &grupo());
        assert_eq!(
            s.atual().map(|i| i.nome.as_str()),
            Some("Brendon Programador")
        );
        s.descer();
        assert_eq!(s.atual().map(|i| i.nome.as_str()), Some("Bruna"));
        s.descer();
        assert_eq!(
            s.atual().map(|i| i.nome.as_str()),
            Some("Brendon Programador")
        );
        s.subir();
        assert_eq!(s.atual().map(|i| i.nome.as_str()), Some("Bruna"));
    }

    #[test]
    fn mencao_campo_mostra_o_nome() {
        assert_eq!(
            texto_completado("Brendon Programador"),
            "@Brendon Programador "
        );
    }

    #[test]
    fn mencao_envio_troca_o_nome_pelo_usuario_do_jid() {
        let (texto, mencoes) =
            para_envio("ola @Brendon Programador, e @Ana Paula e @Ana!", &grupo());
        assert_eq!(
            texto,
            "ola @100000000000001, e @100000000000004 e @5500000000003!"
        );
        assert_eq!(
            mencoes,
            [
                "100000000000001@lid",
                "100000000000004@lid",
                "5500000000003@s.whatsapp.net"
            ]
        );
    }

    #[test]
    fn mencao_envio_sem_participante_fica_como_texto() {
        let (texto, mencoes) = para_envio("@Anabela e @Fulano e @12", &grupo());
        assert_eq!(texto, "@Anabela e @Fulano e @12");
        assert!(mencoes.is_empty());
    }

    #[test]
    fn mencao_envio_aceita_o_numero_digitado() {
        let (texto, mencoes) = para_envio("@5500000000003 oi", &grupo());
        assert_eq!(texto, "@5500000000003 oi");
        assert_eq!(mencoes, ["5500000000003@s.whatsapp.net"]);
    }
}

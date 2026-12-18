//! Contas e automação: a pasta de cada conta, a normalização dos números e das listas da
//! automação e a pergunta que o serviço faz a ela (arquivar a conversa).

use std::path::{Path, PathBuf};

use thiserror::Error;

use zap_api::Automacao;

/// O socket Unix da API de uma conta, na pasta de dados dela.
#[cfg(unix)]
pub const ARQUIVO_SOCKET: &str = "zap.sock";

/// No Windows, o arquivo com a porta e a chave da API da conta ([`crate::endereco`]).
#[cfg(windows)]
pub const ARQUIVO_SOCKET: &str = "zap.endereco";

/// A conta pessoal, cujos dados ficam na raiz da pasta de dados.
pub const PESSOAL: &str = "pessoal";

/// Se `conta` é a principal: a pessoal, também quando o nome vem vazio. A principal nunca é de
/// agente.
pub fn e_principal(conta: &str) -> bool {
    matches!(conta, "" | PESSOAL)
}

/// A pasta, na raiz, com uma pasta por conta além da pessoal.
pub const PASTA_CONTAS: &str = "contas";

/// Começo do nome das contas criadas sem nome escolhido.
const PREFIXO_NOVA: &str = "conta-";

/// Maior nome de conta aceito.
const LIMITE_NOME: usize = 32;

/// Falha nas regras das contas.
#[derive(Debug, Error)]
pub enum ErroContas {
    /// Nome de conta fora do formato de [`nome_valido`].
    #[error("nome de conta inválido: {0:?} (use letras minúsculas sem acento, números e hífen)")]
    NomeInvalido(String),
    /// O destino não é um número com DDI e DDD.
    #[error("destinatário inválido: informe o número pessoal com DDI e DDD, somente dígitos")]
    DestinoInvalido,
    /// Um item das listas não é número nem, onde grupo vale, grupo.
    #[error("destino inválido na lista: {0}")]
    ListaInvalida(Box<ErroContas>),
}

/// A conta dona de uma pasta de dados: a raiz comum a todas e o nome dela.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Local {
    /// A pasta de dados (a da conta pessoal).
    pub raiz: PathBuf,
    /// O nome da conta.
    pub nome: String,
}

impl Local {
    /// A conta que atende no `socket`: `contas/<nome>/zap.sock` é a conta `<nome>`; em qualquer
    /// outro lugar, é a pessoal.
    pub fn do_socket(socket: &Path) -> Self {
        let pasta = socket.parent().unwrap_or(Path::new(""));
        let nome = pasta.file_name().and_then(|nome| nome.to_str());
        let contas = pasta.parent();
        match (nome, contas.and_then(Path::parent)) {
            (Some(nome), Some(raiz))
                if nome_valido(nome)
                    && contas
                        .and_then(Path::file_name)
                        .is_some_and(|p| p == PASTA_CONTAS) =>
            {
                Self {
                    raiz: raiz.to_path_buf(),
                    nome: nome.to_owned(),
                }
            }
            _ => Self {
                raiz: pasta.to_path_buf(),
                nome: PESSOAL.to_owned(),
            },
        }
    }
}

/// O nome serve de conta: de 1 a 32 letras minúsculas sem acento, números e hífens, sem hífen
/// na ponta. Vira nome de pasta, de unit do systemd e de classe de janela.
pub fn nome_valido(nome: &str) -> bool {
    (1..=LIMITE_NOME).contains(&nome.len())
        && nome
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !nome.starts_with('-')
        && !nome.ends_with('-')
}

/// Pasta de dados da conta: a raiz para a pessoal (nome vazio ou `pessoal`) e `contas/<nome>`
/// para as outras.
///
/// # Errors
///
/// [`ErroContas::NomeInvalido`] quando o nome não passa em [`nome_valido`].
pub fn pasta(raiz: &Path, conta: &str) -> Result<PathBuf, ErroContas> {
    match conta {
        "" | PESSOAL => Ok(raiz.to_path_buf()),
        nome if nome_valido(nome) => Ok(raiz.join(PASTA_CONTAS).join(nome)),
        _ => Err(ErroContas::NomeInvalido(conta.to_owned())),
    }
}

/// O nome da próxima conta criada sem nome: `conta-2`, `conta-3`..., o primeiro fora das
/// `existentes`.
pub fn proxima(existentes: &[String]) -> String {
    let mut numero = 2_u32;
    loop {
        let nome = format!("{PREFIXO_NOVA}{numero}");
        if !existentes.contains(&nome) {
            return nome;
        }
        numero += 1;
    }
}

/// A classe (`app_id`) da janela do cliente da conta, uma por conta: é por ela que se acha a
/// janela já aberta.
pub fn classe_janela(conta: &str) -> String {
    match conta {
        "" | PESSOAL => "zap".to_owned(),
        nome => format!("zap-{nome}"),
    }
}

/// O título da janela que mostra a conta.
pub fn titulo_janela(conta: &str) -> String {
    match conta {
        "" | PESSOAL => "zap".to_owned(),
        nome => format!("zap ({nome})"),
    }
}

/// Normaliza o destino dos avisos para o JID do número: tira espaços, `-`, `(`, `)`, `.`, o `+`
/// do começo e o sufixo `@s.whatsapp.net`, e exige de 10 a 15 dígitos sem zero à esquerda.
///
/// # Errors
///
/// [`ErroContas::DestinoInvalido`] quando o resultado não é um número assim.
pub fn normalizar_destino(destino: &str) -> Result<String, ErroContas> {
    let destino = destino.trim();
    let destino = destino.strip_suffix("@s.whatsapp.net").unwrap_or(destino);
    let limpo: String = destino
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '(' | ')' | '.'))
        .collect();
    let numero = limpo.strip_prefix('+').unwrap_or(&limpo);
    if numero_valido(numero) {
        Ok(format!("{numero}@s.whatsapp.net"))
    } else {
        Err(ErroContas::DestinoInvalido)
    }
}

/// Normaliza as `permitidas` da automação, que aceitam grupos (`<n>@g.us` ou `<n>-<n>@g.us`) e
/// números; a lista sai ordenada e sem repetição.
///
/// # Errors
///
/// [`ErroContas::ListaInvalida`] com o motivo, no primeiro item que não for aceito.
pub fn normalizar_automacao(automacao: Automacao) -> Result<Automacao, ErroContas> {
    Ok(Automacao {
        permitidas: normalizar_lista(&automacao.permitidas, true)?,
        ..automacao
    })
}

/// A conversa deve ser arquivada: a automação silencia e arquiva, e a conversa não está nas
/// permitidas.
pub fn arquivar(automacao: &Automacao, jid: &str) -> bool {
    automacao.silenciar_arquivar && !automacao.permitidas.iter().any(|p| p == jid)
}

pub(crate) fn normalizar_lista(
    lista: &[String],
    aceita_grupos: bool,
) -> Result<Vec<String>, ErroContas> {
    let mut saida = Vec::with_capacity(lista.len());
    for valor in lista {
        let valor = valor.trim();
        if aceita_grupos && grupo_valido(valor) {
            saida.push(valor.to_owned());
        } else {
            let numero =
                normalizar_destino(valor).map_err(|e| ErroContas::ListaInvalida(Box::new(e)))?;
            saida.push(numero);
        }
    }
    saida.sort();
    saida.dedup();
    Ok(saida)
}

/// `^[1-9][0-9]{9,14}$`.
fn numero_valido(numero: &str) -> bool {
    (10..=15).contains(&numero.len())
        && numero.bytes().all(|b| b.is_ascii_digit())
        && !numero.starts_with('0')
}

/// `^[0-9]+(-[0-9]+)?@g\.us$`.
pub(crate) fn grupo_valido(jid: &str) -> bool {
    let Some(usuario) = jid.strip_suffix("@g.us") else {
        return false;
    };
    let so_digitos = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match usuario.split_once('-') {
        Some((antes, depois)) => so_digitos(antes) && so_digitos(depois),
        None => so_digitos(usuario),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn textos(lista: &[&str]) -> Vec<String> {
        lista.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn automacao_normaliza_as_permitidas() {
        let c = normalizar_automacao(Automacao {
            silenciar_arquivar: true,
            permitidas: textos(&[
                "123456789-10@g.us",
                "+55 (11) 99999-9999",
                "5511999999999@s.whatsapp.net",
            ]),
        })
        .expect("lista válida");
        assert_eq!(
            c.permitidas,
            textos(&["123456789-10@g.us", "5511999999999@s.whatsapp.net"]),
            "lista não normalizada"
        );
        assert!(c.silenciar_arquivar);
        assert!(
            normalizar_automacao(Automacao {
                permitidas: textos(&["abc"]),
                ..Automacao::default()
            })
            .is_err()
        );
    }

    #[test]
    fn arquivar_respeita_as_permitidas() {
        let c = Automacao {
            silenciar_arquivar: true,
            permitidas: textos(&["1@g.us"]),
        };
        assert!(arquivar(&c, "2@g.us"));
        assert!(!arquivar(&c, "1@g.us"));
        assert!(!arquivar(&Automacao::default(), "2@g.us"));
    }

    #[test]
    fn pasta_de_cada_conta() {
        let raiz = Path::new("/dados/zap");
        assert_eq!(pasta(raiz, "").ok(), Some(PathBuf::from("/dados/zap")));
        assert_eq!(
            pasta(raiz, "pessoal").ok(),
            Some(PathBuf::from("/dados/zap"))
        );
        assert_eq!(
            pasta(raiz, "agentes").ok(),
            Some(PathBuf::from("/dados/zap/contas/agentes"))
        );
        assert_eq!(
            pasta(raiz, "conta-2").ok(),
            Some(PathBuf::from("/dados/zap/contas/conta-2"))
        );
        for ruim in ["../x", "a/b", "Loja", "ação", "-x", "x-", ".", "a b"] {
            assert!(pasta(raiz, ruim).is_err(), "aceitou {ruim:?}");
        }
        assert!(pasta(raiz, &"a".repeat(33)).is_err());
    }

    #[test]
    fn conta_do_socket() {
        let conta = |socket: &str| {
            let local = Local::do_socket(Path::new(socket));
            (local.raiz.display().to_string(), local.nome)
        };
        assert_eq!(
            conta("/dados/zap/zap.sock"),
            ("/dados/zap".to_owned(), "pessoal".to_owned())
        );
        assert_eq!(
            conta("/dados/zap/contas/conta-2/zap.sock"),
            ("/dados/zap".to_owned(), "conta-2".to_owned())
        );
        assert_eq!(
            conta("/dados/outras/loja/zap.sock"),
            ("/dados/outras/loja".to_owned(), "pessoal".to_owned())
        );
    }

    #[test]
    fn conta_nova_recebe_o_primeiro_numero_livre() {
        assert_eq!(proxima(&textos(&["pessoal", "agentes"])), "conta-2");
        assert_eq!(proxima(&textos(&["conta-2", "conta-4"])), "conta-3");
    }

    #[test]
    fn cada_conta_tem_a_classe_de_janela_dela() {
        assert_eq!(classe_janela("pessoal"), "zap");
        assert_eq!(classe_janela("agentes"), "zap-agentes");
    }

    #[test]
    fn o_titulo_da_janela_diz_a_conta_mostrada() {
        assert_eq!(titulo_janela("pessoal"), "zap");
        assert_eq!(titulo_janela("agentes"), "zap (agentes)");
    }

    #[test]
    fn destino_normalizado_e_recusado() {
        assert_eq!(
            normalizar_destino(" +55 (62) 9.9999-0000 ").ok(),
            Some("5562999990000@s.whatsapp.net".to_owned())
        );
        assert_eq!(
            normalizar_destino("5562999990000@s.whatsapp.net").ok(),
            Some("5562999990000@s.whatsapp.net".to_owned())
        );
        for ruim in [
            "",
            "0562999990000",
            "123456789",
            "1234567890123456",
            "55a62999990000",
        ] {
            assert!(normalizar_destino(ruim).is_err(), "aceitou {ruim:?}");
        }
    }
}

//! `zap historico`: a consulta somente leitura do histórico de uma conta pelo operador local, em
//! JSON, sem rede nem WhatsApp.

use std::path::PathBuf;

use clap::Parser;

use zap_api::HistoricoMensagens;
use zap_historico::{ErroHistorico, Historico};
use zap_regras::contas::nome_valido;

use crate::cli::{Contexto, ErroCli, ErroDeFlag, analisar, bool_go, pasta_de};
use crate::leitura::abrir_leitura;
use crate::pastas::{caminho_chave, caminhos_conta};

/// Tamanho máximo, em bytes, do texto buscado.
const MAXIMO_BUSCA: usize = 500;

/// `zap historico`.
#[derive(Debug, Parser)]
struct ArgsHistorico {
    /// Pasta base de dados.
    #[arg(long, allow_hyphen_values = true)]
    data: Option<PathBuf>,
    /// Obrigatório: pessoal, agentes ou outra do `zap contas`.
    #[arg(long, default_value = "", allow_hyphen_values = true)]
    conta: String,
    /// JID exato; vazio lista as conversas, inclusive as arquivadas.
    #[arg(long, default_value = "", allow_hyphen_values = true)]
    conversa: String,
    /// ID exato da mensagem ou da enquete.
    #[arg(long, default_value = "", allow_hyphen_values = true)]
    id: String,
    /// Filtra o nome da conversa ou o texto da página.
    #[arg(long, default_value = "", allow_hyphen_values = true)]
    q: String,
    /// Somente as enquetes da página.
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true",
          default_value = "false", value_parser = bool_go)]
    enquetes: bool,
    /// Cursor devolvido pela página anterior.
    #[arg(long, default_value_t = 0, allow_negative_numbers = true)]
    antes: i64,
    /// Mensagens examinadas por página (1..200).
    #[arg(long, default_value_t = 50, allow_negative_numbers = true)]
    limite: i64,
    /// Argumentos soltos, recusados com o uso.
    extras: Vec<String>,
}

/// `zap historico --conta <conta> [--conversa JID] [--id ID] [--enquetes] [--q texto]
/// [--antes seq] [--limite N]`: imprime em JSON as conversas, uma mensagem (`--id`) ou uma página.
///
/// # Errors
///
/// Uso sem a conta, valor fora da faixa, mensagem que não existe e histórico ausente ou ilegível.
pub(crate) fn comando(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let args: ArgsHistorico = analisar("historico", argumentos, ErroDeFlag::Devolver, ctx)?;
    if !args.extras.is_empty() || !nome_valido(&args.conta) {
        return Err(recusa(
            "uso: zap historico --conta <conta> [--conversa JID] [--id ID] [--enquetes] [--q texto] [--antes seq]",
        ));
    }
    if !(1..=200).contains(&args.limite) || args.antes < 0 || args.q.len() > MAXIMO_BUSCA {
        return Err(recusa("limite (1..200), antes ou busca inválidos"));
    }
    if args.conversa.is_empty() && (!args.id.is_empty() || args.antes != 0) {
        return Err(recusa("conversa obrigatória"));
    }
    let caminhos = caminhos_conta(&pasta_de(args.data.clone(), ctx), &args.conta)?;
    let banco = abrir_leitura(&caminhos.historico, &caminho_chave(ctx.ambiente))?;
    let json = if args.conversa.is_empty() {
        let busca = args.q.to_lowercase();
        let mut conversas = banco.listar_conversas(false)?;
        conversas.extend(banco.listar_conversas(true)?);
        conversas.retain(|c| c.nome.to_lowercase().contains(&busca));
        serde_json::to_string(&conversas)?
    } else if args.id.is_empty() {
        serde_json::to_string(&pagina(&banco, args)?)?
    } else {
        match banco.mensagem_por_id(&args.conversa, &args.id) {
            Err(ErroHistorico::NaoEncontrado) => return Err(recusa("mensagem não encontrada")),
            mensagem => serde_json::to_string(&mensagem?)?,
        }
    };
    writeln!(ctx.saida, "{json}")?;
    Ok(())
}

fn recusa(texto: &str) -> ErroCli {
    ErroCli::Mensagem(texto.to_owned())
}

/// Uma página de mensagens filtrada pelo texto e pelas enquetes. O cursor é o da página original,
/// mesmo quando o filtro não encontra nada.
fn pagina(banco: &Historico, args: ArgsHistorico) -> Result<HistoricoMensagens, ErroHistorico> {
    let limite = usize::try_from(args.limite).unwrap_or(1);
    let busca = args.q.to_lowercase();
    let mut mensagens = banco.listar_mensagens(&args.conversa, args.antes, limite)?;
    let antes = mensagens.last().map_or(0, |m| m.seq);
    let fim = mensagens.len() < limite;
    mensagens.retain(|m| {
        let enquete = m.tipo == "enquete" || m.midia.as_ref().is_some_and(|x| x.enquete.is_some());
        (!args.enquetes || enquete) && m.texto.to_lowercase().contains(&busca)
    });
    Ok(HistoricoMensagens {
        mensagens,
        antes,
        fim,
        conta: args.conta,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::testes::{SocketFalso, historico_com, rodar};

    fn texto(caminho: &Path) -> &str {
        caminho.to_str().expect("caminho em UTF-8")
    }

    /// `zap historico` lê o histórico sem o serviço no ar, em modo leitura, e exige a conta.
    #[test]
    fn historico_le_sem_servico_e_exige_a_conta() {
        let (raiz, config) = (
            tempfile::tempdir().expect("pasta"),
            tempfile::tempdir().expect("config"),
        );
        historico_com(
            &raiz.path().join("historico.db"),
            config.path(),
            "grupo@g.us",
            "m1",
            "domingo",
        );
        let ambiente = [("XDG_CONFIG_HOME", texto(config.path()))];
        let r = rodar(
            &[
                "historico",
                "--data",
                texto(raiz.path()),
                "--conta",
                "pessoal",
                "--conversa",
                "grupo@g.us",
            ],
            "",
            &ambiente,
            &SocketFalso::default(),
        );
        assert_eq!(r.codigo, 0, "{r:?}");
        let pagina: serde_json::Value = serde_json::from_str(&r.saida).expect("JSON");
        let mensagens = pagina["mensagens"].as_array().expect("mensagens");
        assert_eq!(
            (mensagens.len(), &mensagens[0]["id"]),
            (1, &serde_json::json!("m1"))
        );

        let r = rodar(
            &["historico", "--data", texto(raiz.path())],
            "",
            &ambiente,
            &SocketFalso::default(),
        );
        assert_eq!(
            (r.codigo, r.erro.as_str()),
            (
                1,
                "erro: uso: zap historico --conta <conta> [--conversa JID] [--id ID] [--enquetes] [--q texto] [--antes seq]\n"
            )
        );
    }

    /// Os valores fora da faixa, o cursor sem conversa e a mensagem que não existe saem com 1.
    #[test]
    fn historico_diz_o_que_esta_errado_no_pedido() {
        let (raiz, config) = (
            tempfile::tempdir().expect("pasta"),
            tempfile::tempdir().expect("config"),
        );
        historico_com(
            &raiz.path().join("historico.db"),
            config.path(),
            "grupo@g.us",
            "m1",
            "domingo",
        );
        let casos: [(&[&str], &str); 4] = [
            (
                &["--limite", "0"],
                "erro: limite (1..200), antes ou busca inválidos\n",
            ),
            (&["--antes", "3"], "erro: conversa obrigatória\n"),
            (&["--id", "m1"], "erro: conversa obrigatória\n"),
            (
                &["--conversa", "grupo@g.us", "--id", "m2"],
                "erro: mensagem não encontrada\n",
            ),
        ];
        for (pedido, esperado) in casos {
            let base = [
                "historico",
                "--data",
                texto(raiz.path()),
                "--conta",
                "pessoal",
            ];
            let r = rodar(
                &[&base, pedido].concat(),
                "",
                &[("XDG_CONFIG_HOME", texto(config.path()))],
                &SocketFalso::default(),
            );
            assert_eq!((r.codigo, r.erro.as_str()), (1, esperado), "{pedido:?}");
        }
    }

    /// `--q` filtra os nomes na lista e os textos na página; o cursor continua o da página.
    #[test]
    fn historico_filtra_conversas_e_mensagens() {
        let (raiz, config) = (
            tempfile::tempdir().expect("pasta"),
            tempfile::tempdir().expect("config"),
        );
        historico_com(
            &raiz.path().join("historico.db"),
            config.path(),
            "grupo@g.us",
            "m1",
            "domingo",
        );
        let ler = |pedido: &[&str]| -> serde_json::Value {
            let base = [
                "historico",
                "--data",
                texto(raiz.path()),
                "--conta",
                "pessoal",
            ];
            let r = rodar(
                &[&base, pedido].concat(),
                "",
                &[("XDG_CONFIG_HOME", texto(config.path()))],
                &SocketFalso::default(),
            );
            assert_eq!(r.codigo, 0, "{r:?}");
            serde_json::from_str(&r.saida).expect("JSON")
        };
        assert_eq!(ler(&[])[0]["jid"], "grupo@g.us");
        assert_eq!(ler(&["--q", "outro nome"]), serde_json::json!([]));
        assert_eq!(
            ler(&["--conversa", "grupo@g.us", "--id", "m1"])["texto"],
            "domingo"
        );
        let pagina = ler(&["--conversa", "grupo@g.us", "--enquetes"]);
        assert_eq!(pagina["mensagens"], serde_json::json!([]));
        assert_eq!(
            (&pagina["antes"], &pagina["fim"], &pagina["conta"]),
            (
                &serde_json::json!(1),
                &serde_json::json!(true),
                &serde_json::json!("pessoal")
            )
        );
        assert_eq!(
            ler(&["--conversa", "grupo@g.us", "--q", "DOMINGO"])["mensagens"][0]["id"],
            "m1"
        );
    }
}

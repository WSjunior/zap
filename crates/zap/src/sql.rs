//! `zap sql`: consulta somente leitura no histórico de uma conta, escolhida por `--conta`.

use std::path::PathBuf;

use clap::Parser;

use crate::cli::{Contexto, ErroCli, ErroDeFlag, analisar, bool_go, pasta_de};
use crate::leitura::abrir_leitura;
use crate::pastas::{caminho_chave, caminhos_conta};
use crate::sql_formato::{formatar_tabela, formatar_tsv};

/// `zap sql`: consulta o histórico em modo leitura; tabelas e exemplos no `zap help`.
#[derive(Debug, Parser)]
struct ArgsSql {
    /// Pasta de dados.
    #[arg(long, allow_hyphen_values = true)]
    data: Option<PathBuf>,
    /// Conta consultada: pessoal, agentes ou outra do `zap contas`.
    #[arg(long, default_value = "pessoal", allow_hyphen_values = true)]
    conta: String,
    /// Saída separada por tabulação.
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true",
          default_value = "false", value_parser = bool_go)]
    tsv: bool,
    /// Máximo de linhas impressas.
    #[arg(long, default_value_t = 1000, allow_negative_numbers = true)]
    limite: i64,
    /// A consulta (vários comandos separados por `;`: vale o resultado do último).
    consulta: Vec<String>,
}

/// `zap sql [--conta pessoal|agentes] [--tsv] [--limite N] "SELECT ..."`.
///
/// # Errors
///
/// Uso sem exatamente uma consulta, conta desconhecida, histórico ausente ou ilegível e o erro
/// do SQLite (inclusive a escrita, recusada pelo modo leitura).
pub(crate) fn comando(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let args: ArgsSql = analisar("sql", argumentos, ErroDeFlag::Sair, ctx)?;
    let [consulta] = args.consulta.as_slice() else {
        return Err(ErroCli::Mensagem(r#"uso: zap sql "SELECT ...""#.to_owned()));
    };
    let chave = caminho_chave(args.data.as_deref(), ctx.ambiente);
    let caminhos = caminhos_conta(&pasta_de(args.data, ctx), &args.conta)?;
    let historico = abrir_leitura(&caminhos.historico, &chave)?;
    // Limite negativo não imprime linha nenhuma.
    let limite = usize::try_from(args.limite).unwrap_or(0);
    let resultado = historico.consultar(consulta, limite)?;
    if args.tsv {
        formatar_tsv(ctx.saida, ctx.erro, &resultado)?;
    } else {
        formatar_tabela(ctx.saida, &resultado)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::testes::{Execucao, SocketFalso, historico_com, rodar};

    struct Ambiente {
        raiz: tempfile::TempDir,
        config: tempfile::TempDir,
    }

    impl Ambiente {
        fn novo() -> Self {
            let ambiente = Self {
                raiz: tempfile::tempdir().expect("pasta"),
                config: tempfile::tempdir().expect("config"),
            };
            historico_com(
                &ambiente.raiz.path().join("historico.db"),
                ambiente.config.path(),
                "a@g.us",
                "m1",
                "oi",
            );
            ambiente
        }

        fn sql(&self, argumentos: &[&str]) -> Execucao {
            let raiz = texto(self.raiz.path());
            let mut todos = vec!["sql", "--data", raiz];
            todos.extend_from_slice(argumentos);
            rodar(
                &todos,
                "",
                &[("XDG_CONFIG_HOME", texto(self.config.path()))],
                &SocketFalso::default(),
            )
        }
    }

    fn texto(caminho: &Path) -> &str {
        caminho.to_str().expect("caminho em UTF-8")
    }

    #[test]
    fn varios_comandos_devolvem_a_tabela_do_ultimo() {
        let a = Ambiente::novo();
        let r = a.sql(&["SELECT 'primeiro'; SELECT id, texto FROM mensagens"]);
        assert_eq!(
            (r.codigo, r.saida.as_str()),
            (0, "id  texto\nm1  oi\n"),
            "{r:?}"
        );
    }

    #[test]
    fn tsv_e_limite_com_o_aviso_de_corte() {
        let a = Ambiente::novo();
        let r = a.sql(&["--tsv", "--limite", "0", "SELECT id, texto FROM mensagens"]);
        assert_eq!((r.codigo, r.saida.as_str()), (0, "id\ttexto\n"), "{r:?}");
        assert_eq!(r.erro, "(resultado truncado em 0 linhas; use --limite)\n");
    }

    #[test]
    fn exige_uma_consulta_so() {
        let a = Ambiente::novo();
        for argumentos in [&[][..], &["SELECT 1", "SELECT 2"]] {
            let r = a.sql(argumentos);
            assert_eq!(
                (r.codigo, r.erro.as_str()),
                (1, "erro: uso: zap sql \"SELECT ...\"\n")
            );
        }
    }

    #[test]
    fn le_a_conta_escolhida_em_modo_leitura() {
        let a = Ambiente::novo();
        let agentes = a
            .raiz
            .path()
            .join("contas")
            .join("agentes")
            .join("historico.db");
        historico_com(&agentes, a.config.path(), "b@g.us", "m9", "dos agentes");
        let r = a.sql(&["--conta", "agentes", "SELECT id FROM mensagens"]);
        assert_eq!(r.saida, "id\nm9\n", "{r:?}");
        let r = a.sql(&["DELETE FROM mensagens"]);
        assert_eq!(r.codigo, 1, "{r:?}");
        let r = a.sql(&["SELECT count(*) FROM mensagens"]);
        assert_eq!(r.saida, "count(*)\n1\n", "a escrita não passou: {r:?}");
    }
}

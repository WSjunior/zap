//! `zap historico`: a consulta somente leitura do histórico de uma conta pelo operador local, em
//! JSON, sem rede nem WhatsApp.

use std::path::PathBuf;

use clap::Parser;

use zap_api::{HistoricoMensagens, MensagemUI};
use zap_historico::{ErroHistorico, Historico};
use zap_regras::contas::nome_valido;

use crate::cli::{Contexto, ErroCli, ErroDeFlag, analisar, bool_go, pasta_de};
use crate::leitura::abrir_leitura;
use crate::pastas::{caminho_chave, caminhos_conta};

/// Tamanho máximo, em bytes, do texto buscado.
const MAXIMO_BUSCA: usize = 500;

/// `zap historico`: conversas e mensagens do histórico em JSON, só leitura e sem conectar.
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
    /// Com o `--id` de uma chamada, inclui as falas da transcrição em `chamada.itens`.
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true",
          default_value = "false", value_parser = bool_go)]
    detalhe: bool,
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

/// `zap historico --conta <conta> [--conversa JID] [--id ID [--detalhe]] [--enquetes] [--q texto]
/// [--antes seq] [--limite N]`: imprime em JSON as conversas, uma mensagem (`--id`) ou uma página.
///
/// # Errors
///
/// Uso sem a conta, valor fora da faixa, mensagem que não existe e histórico ausente ou ilegível.
pub(crate) fn comando(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let args: ArgsHistorico = analisar("historico", argumentos, ErroDeFlag::Devolver, ctx)?;
    if !args.extras.is_empty() || !nome_valido(&args.conta) {
        return Err(recusa(
            "uso: zap historico --conta <conta> [--conversa JID] [--id ID [--detalhe]] [--enquetes] [--q texto] [--antes seq]",
        ));
    }
    if !(1..=200).contains(&args.limite) || args.antes < 0 || args.q.len() > MAXIMO_BUSCA {
        return Err(recusa("limite (1..200), antes ou busca inválidos"));
    }
    if args.conversa.is_empty() && (!args.id.is_empty() || args.antes != 0) {
        return Err(recusa("conversa obrigatória"));
    }
    if args.detalhe && args.id.is_empty() {
        return Err(recusa("--detalhe pede o --id"));
    }
    let caminhos = caminhos_conta(&pasta_de(args.data.clone(), ctx), &args.conta)?;
    let banco = abrir_leitura(&caminhos.historico, &caminho_chave(args.data.as_deref(), ctx.ambiente))?;
    let json = if args.conversa.is_empty() {
        let busca = args.q.to_lowercase();
        let mut conversas = banco.listar_conversas(false)?;
        conversas.extend(banco.listar_conversas(true)?);
        conversas.retain(|c| c.nome.to_lowercase().contains(&busca));
        serde_json::to_string(&conversas)?
    } else if args.id.is_empty() {
        serde_json::to_string(&pagina(&banco, args)?)?
    } else {
        let mensagem = match banco.mensagem_por_id(&args.conversa, &args.id) {
            Err(ErroHistorico::NaoEncontrado) => return Err(recusa("mensagem não encontrada")),
            mensagem => mensagem?,
        };
        if args.detalhe && mensagem.chamada.is_some() {
            detalhe_da_chamada(&banco, &mensagem)?
        } else {
            serde_json::to_string(&mensagem)?
        }
    };
    writeln!(ctx.saida, "{json}")?;
    Ok(())
}

/// A linha da chamada com as falas da transcrição em `chamada.itens`.
fn detalhe_da_chamada(banco: &Historico, mensagem: &MensagemUI) -> Result<String, ErroCli> {
    let mut json = serde_json::to_value(mensagem)?;
    if let Some(chamada) = json.get_mut("chamada").and_then(|c| c.as_object_mut()) {
        let itens = banco.transcricao(&mensagem.id)?;
        chamada.insert("itens".to_owned(), serde_json::to_value(itens)?);
    }
    Ok(json.to_string())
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
                "erro: uso: zap historico --conta <conta> [--conversa JID] [--id ID [--detalhe]] [--enquetes] [--q texto] [--antes seq]\n"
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
        let casos: [(&[&str], &str); 5] = [
            (
                &["--limite", "0"],
                "erro: limite (1..200), antes ou busca inválidos\n",
            ),
            (&["--antes", "3"], "erro: conversa obrigatória\n"),
            (&["--id", "m1"], "erro: conversa obrigatória\n"),
            (
                &["--conversa", "grupo@g.us", "--detalhe"],
                "erro: --detalhe pede o --id\n",
            ),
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

    /// A linha da chamada sai na página com a situação e a duração; `--detalhe` com o `--id`
    /// dela traz as falas da transcrição.
    #[test]
    fn historico_chamada_mostra_a_linha_e_a_transcricao() {
        let (raiz, config) = (
            tempfile::tempdir().expect("pasta"),
            tempfile::tempdir().expect("config"),
        );
        let banco = raiz.path().join("historico.db");
        historico_com(&banco, config.path(), "a@s.whatsapp.net", "m1", "oi");
        let chave = zap_historico::Chave::carregar_ou_criar(
            &config.path().join("zap").join("chave"),
            &banco,
        )
        .expect("chave");
        let historico = zap_historico::Historico::abrir(&banco, &chave).expect("histórico");
        historico
            .gravar_chamada(&zap_historico::RegistroChamada {
                conversa: "a@s.whatsapp.net".to_owned(),
                id: "C1".to_owned(),
                de_mim: false,
                em: 200,
                situacao: zap_historico::SituacaoChamada::Atendida,
                duracao: 42,
                video: false,
            })
            .expect("chamada");
        let fala = zap_api::ItemTranscricao {
            quem: "pessoa".to_owned(),
            texto: "bom dia".to_owned(),
            em_ms: 1500,
        };
        historico
            .gravar_transcricao("C1", std::slice::from_ref(&fala))
            .expect("transcrição");
        drop(historico);
        let ler = |pedido: &[&str]| -> serde_json::Value {
            let base = [
                "historico",
                "--data",
                texto(raiz.path()),
                "--conta",
                "pessoal",
                "--conversa",
                "a@s.whatsapp.net",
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
        let linha = &ler(&[])["mensagens"][0];
        assert_eq!(
            (&linha["tipo"], &linha["texto"], &linha["chamada"]),
            (
                &serde_json::json!("chamada"),
                &serde_json::json!("Chamada de voz"),
                &serde_json::json!({"situacao": "atendida", "duracao": 42, "transcricao": true})
            )
        );
        let detalhe = ler(&["--id", "C1", "--detalhe"]);
        assert_eq!(
            detalhe["chamada"]["itens"],
            serde_json::json!([{"quem": "pessoa", "texto": "bom dia", "em_ms": 1500}])
        );
        assert_eq!(
            ler(&["--id", "C1"])["chamada"].get("itens"),
            None,
            "sem --detalhe, só a linha"
        );
    }
}

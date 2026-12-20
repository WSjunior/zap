//! Os envios pela CLI: `zap send`, `zap avisar` e `zap agentes`. O aviso vai ao dono da conta de
//! agente, lido do `conta.toml` dela.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use clap::Parser;

use zap_api::PedidoEnvio;
use zap_regras::agente::Politica;
use zap_regras::contas::e_principal;
use zap_regras::destino;

use crate::cli::{Contexto, ErroCli, ErroDeFlag, analisar, pasta_de};
use crate::duracao;
use crate::leitura::abrir_leitura;
use crate::mime;
use crate::pastas::{caminho_chave, caminhos_conta};
use crate::texto::{citar, escapar_html, ler_texto};

/// Espera padrão do serviço no socket (logo depois do boot, por exemplo).
const ESPERA_PADRAO: &str = "30s";

/// O maior arquivo de aviso: o limite de mídia do WhatsApp (acima disso o envio falharia depois de
/// subir o arquivo).
const LIMITE_ARQUIVO: u64 = 100 << 20;

/// `zap send`: envia o texto lido da entrada padrão pela conta.
#[derive(Debug, Parser)]
struct ArgsSend {
    /// Pasta de dados.
    #[arg(long, allow_hyphen_values = true)]
    data: Option<PathBuf>,
    /// Conta remetente: pessoal ou outra do `zap contas`.
    #[arg(long, default_value = "pessoal", allow_hyphen_values = true)]
    conta: String,
    /// Destino: JID, número ou nome exato da conversa/contato.
    #[arg(long, default_value = "", allow_hyphen_values = true)]
    to: String,
    /// Quanto aguardar o zap serve aparecer (ex.: logo após o boot).
    #[arg(long, default_value = ESPERA_PADRAO, value_parser = duracao::analisar, allow_hyphen_values = true)]
    espera: Duration,
    /// Só numa conta de agente: imagem, vídeo, áudio ou documento; a entrada padrão vira a legenda
    /// e pode ser vazia.
    #[arg(long, default_value = "", allow_hyphen_values = true)]
    arquivo: String,
}

/// `zap avisar`: envia um aviso ao dono da conta de agente, com o texto da entrada padrão.
#[derive(Debug, Parser)]
struct ArgsAvisar {
    /// Pasta de dados raiz.
    #[arg(long, allow_hyphen_values = true)]
    data: Option<PathBuf>,
    /// A conta de agente que envia; sem ela, a única que houver.
    #[arg(long, allow_hyphen_values = true)]
    conta: Option<String>,
    /// Identificação do agente, projeto ou sessão.
    #[arg(long, default_value = "", allow_hyphen_values = true)]
    agente: String,
    /// Quanto aguardar o serviço da conta de agente.
    #[arg(long, default_value = ESPERA_PADRAO, value_parser = duracao::analisar, allow_hyphen_values = true)]
    espera: Duration,
    /// Imagem, vídeo, áudio ou documento; a entrada padrão vira a legenda e pode ser vazia.
    #[arg(long, default_value = "", allow_hyphen_values = true)]
    arquivo: String,
}

/// A ajuda do `zap agentes`.
const USO_AGENTES: &str = "\
zap agentes status [--conta <nome>] [--data <pasta>]
  Estatísticas de envio da conta de agente, em JSON. --conta: a conta de agente, quando há
  mais de uma. A configuração (dono, autorizados, grupos) fica em zap contas agente <nome>.
";

/// `zap agentes status`: estatísticas de envio da conta de agente, em JSON.
#[derive(Debug, Parser)]
struct ArgsAgentes {
    /// Pasta de dados raiz.
    #[arg(long, allow_hyphen_values = true)]
    data: Option<PathBuf>,
    /// A conta de agente; sem ela, a única que houver.
    #[arg(long, allow_hyphen_values = true)]
    conta: Option<String>,
}

/// `zap send`: por uma conta de pessoa, resolve o destino no histórico e envia o texto; por uma
/// conta de agente, manda o destino como veio, também com arquivo.
///
/// # Errors
///
/// Destino ausente ou não resolvido, texto vazio, arquivo recusado, histórico ilegível e as
/// falhas do envio pelo socket.
pub(crate) fn send(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let args: ArgsSend = analisar("send", argumentos, ErroDeFlag::Sair, ctx)?;
    if args.to.is_empty() {
        return Err(ErroCli::Mensagem("informe --to".to_owned()));
    }
    let chave = caminho_chave(args.data.as_deref(), ctx.ambiente);
    let raiz = pasta_de(args.data, ctx);
    let caminhos = caminhos_conta(&raiz, &args.conta)?;
    if !e_principal(&args.conta) && zap_sock::ler_conta(&raiz, &args.conta)?.is_some() {
        let mut pedido = PedidoEnvio {
            para: args.to,
            tipo: "texto".to_owned(),
            origem: "manual".to_owned(),
            ..PedidoEnvio::default()
        };
        preencher(&mut pedido, &args.arquivo, ctx)?;
        let resposta = ctx.socket.enviar(&caminhos.socket, args.espera, &pedido)?;
        writeln!(ctx.saida, "enviado id={} conta={}", resposta.id, args.conta)?;
        return Ok(());
    }
    if !args.arquivo.is_empty() {
        return Err(ErroCli::Mensagem(
            "--arquivo só vale numa conta de agente".to_owned(),
        ));
    }
    let texto = ler_texto(ctx.entrada)?;
    let conhecidos =
        abrir_leitura(&caminhos.historico, &chave)?.candidatos()?;
    let alvo = destino::resolver(&args.to, &conhecidos)?;
    let pedido = PedidoEnvio {
        para: alvo.jid.clone(),
        texto,
        ..PedidoEnvio::default()
    };
    let resposta = ctx.socket.enviar(&caminhos.socket, args.espera, &pedido)?;
    writeln!(
        ctx.saida,
        "enviado id={} para={} nome={}",
        resposta.id,
        alvo.jid,
        citar(&alvo.nome)
    )?;
    Ok(())
}

/// `zap avisar`: o aviso de um agente ao dono da conta de agente (a de `--conta` ou a única).
///
/// # Errors
///
/// Nenhuma conta de agente, mais de uma sem `--conta`, `--conta` que não é de agente, texto
/// vazio, arquivo recusado e as falhas do envio.
pub(crate) fn avisar(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let args: ArgsAvisar = analisar("avisar", argumentos, ErroDeFlag::Devolver, ctx)?;
    let raiz = pasta_de(args.data, ctx);
    let (conta, politica) = conta_de_agente(&raiz, args.conta.as_deref())?;
    let caminhos = caminhos_conta(&raiz, &conta)?;
    let mut pedido = PedidoEnvio {
        para: politica.dono().to_owned(),
        tipo: "texto".to_owned(),
        origem: "aviso".to_owned(),
        agente: args.agente,
        ..PedidoEnvio::default()
    };
    preencher(&mut pedido, &args.arquivo, ctx)?;
    let resposta = ctx.socket.enviar(&caminhos.socket, args.espera, &pedido)?;
    writeln!(
        ctx.saida,
        "aviso aceito pelo WhatsApp: id={} conta={conta}",
        resposta.id
    )?;
    Ok(())
}

/// A conta de agente pedida (`conta`) ou, sem ela, a única que houver, com a política dela.
///
/// # Errors
///
/// [`ErroCli::Mensagem`] quando não há conta de agente, há mais de uma sem `conta` ou `conta`
/// não é de agente; a falha ao ler o `conta.toml`.
fn conta_de_agente(raiz: &Path, conta: Option<&str>) -> Result<(String, Politica), ErroCli> {
    if let Some(nome) = conta {
        if e_principal(nome) {
            return Err(ErroCli::Mensagem(
                "a conta principal não é conta de agente".to_owned(),
            ));
        }
        let politica = zap_sock::ler_conta(raiz, nome)?;
        return politica.map(|p| (nome.to_owned(), p)).ok_or_else(|| {
            ErroCli::Mensagem(format!(
                "a conta {nome} não é conta de agente: zap contas agente {nome} --dono <número>"
            ))
        });
    }
    let mut contas = zap_sock::contas_de_agente(raiz).map_err(|erro| {
        ErroCli::Mensagem(format!(
            "{erro} (escolha outra conta de agente com --conta)"
        ))
    })?;
    match contas.len() {
        0 => Err(ErroCli::Mensagem(
            "nenhuma conta de agente: zap contas adicionar <nome> --agente --dono <número>"
                .to_owned(),
        )),
        1 => Ok(contas.remove(0)),
        _ => {
            let nomes: Vec<String> = contas.into_iter().map(|(nome, _)| nome).collect();
            Err(ErroCli::Mensagem(format!(
                "há mais de uma conta de agente ({}): use --conta",
                nomes.join(", ")
            )))
        }
    }
}

/// `zap agentes status`: o resumo dos envios da conta de agente. O `zap agentes configurar` de
/// antes responde com o comando que o substitui.
///
/// # Errors
///
/// Subcomando ausente ou desconhecido, conta de agente ausente ou ambígua e as falhas da
/// consulta pelo socket.
pub(crate) fn agentes(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let Some((sub, resto)) = argumentos.split_first() else {
        return Err(ErroCli::Mensagem(
            "use zap agentes status [--conta <conta de agente>]".to_owned(),
        ));
    };
    match sub.as_str() {
        "help" | "-h" | "--help" => {
            ctx.saida.write_all(USO_AGENTES.as_bytes())?;
            Ok(())
        }
        "configurar" => Err(ErroCli::Mensagem(
            "o destino dos avisos é o dono da conta de agente: zap contas agente <nome> --dono \
             <número>"
                .to_owned(),
        )),
        "status" => {
            let args: ArgsAgentes = analisar("agentes status", resto, ErroDeFlag::Devolver, ctx)?;
            let raiz = pasta_de(args.data, ctx);
            let (conta, _) = conta_de_agente(&raiz, args.conta.as_deref())?;
            let caminhos = caminhos_conta(&raiz, &conta)?;
            let resumo = ctx.socket.estatisticas(&caminhos.socket)?;
            writeln!(
                ctx.saida,
                "{}",
                escapar_html(&serde_json::to_string(&resumo)?)
            )?;
            Ok(())
        }
        _ => Err(ErroCli::Mensagem(
            "comando dos agentes desconhecido".to_owned(),
        )),
    }
}

/// O texto da entrada padrão ou, com `arquivo`, o arquivo e a legenda.
fn preencher(
    pedido: &mut PedidoEnvio,
    arquivo: &str,
    ctx: &mut Contexto<'_>,
) -> Result<(), ErroCli> {
    if arquivo.is_empty() {
        pedido.texto = ler_texto(ctx.entrada)?;
        Ok(())
    } else {
        preencher_arquivo(pedido, Path::new(arquivo), ctx.entrada)
    }
}

/// Lê o arquivo do aviso, escolhe o tipo pela extensão (ou pelo conteúdo) e usa a entrada padrão
/// como legenda, que pode ser vazia.
fn preencher_arquivo(
    pedido: &mut PedidoEnvio,
    caminho: &Path,
    entrada: &mut dyn io::Read,
) -> Result<(), ErroCli> {
    let tamanho = fs::metadata(caminho)
        .map_err(|e| erro_arquivo(caminho, &e))?
        .len();
    if tamanho == 0 {
        return Err(ErroCli::Mensagem("arquivo do aviso está vazio".to_owned()));
    }
    if tamanho > LIMITE_ARQUIVO {
        return Err(ErroCli::Mensagem(format!(
            "arquivo do aviso tem {} MB; o limite é {} MB",
            tamanho >> 20,
            LIMITE_ARQUIVO >> 20
        )));
    }
    let dados = fs::read(caminho).map_err(|e| erro_arquivo(caminho, &e))?;
    let mut legenda = String::new();
    entrada.read_to_string(&mut legenda)?;
    let nome = caminho
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tipo_mime = mime::do_arquivo(&nome, &dados);
    pedido.tipo = mime::tipo_de_envio(&tipo_mime).to_owned();
    pedido.arquivo = base64::engine::general_purpose::STANDARD.encode(&dados);
    pedido.mime = tipo_mime;
    pedido.nome = nome;
    pedido.texto = legenda.trim().to_owned();
    Ok(())
}

/// O erro de arquivo do aviso, com o caminho antes do motivo.
fn erro_arquivo(caminho: &Path, erro: &io::Error) -> ErroCli {
    ErroCli::Mensagem(format!("arquivo do aviso: {}: {erro}", caminho.display()))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use base64::Engine as _;

    use zap_historico::{Chave, Historico, Mensagem};
    use zap_regras::agente::Politica;

    use crate::testes::{SocketFalso, rodar};

    const NUMERO: &str = "5511999999999";

    fn pasta() -> tempfile::TempDir {
        tempfile::tempdir().expect("pasta temporária")
    }

    fn texto(caminho: &Path) -> &str {
        caminho.to_str().expect("caminho em UTF-8")
    }

    fn socket_agentes(raiz: &Path) -> std::path::PathBuf {
        socket_da_conta(raiz, "agentes")
    }

    /// Marca `conta` como de agente, com o `numero` como dono.
    fn marcar(raiz: &Path, conta: &str, numero: &str) {
        std::fs::create_dir_all(raiz.join("contas").join(conta)).expect("pasta da conta");
        let politica = Politica::nova(numero, &[], &[]).expect("política");
        zap_sock::gravar_conta(raiz, conta, &politica).expect("conta.toml");
    }

    fn socket_da_conta(raiz: &Path, conta: &str) -> std::path::PathBuf {
        raiz.join("contas").join(conta).join("zap.sock")
    }

    /// `zap send` pela conta dos agentes aceita número que não está nos contatos.
    #[test]
    fn send_pela_conta_dos_agentes_aceita_numero_sem_contato() {
        let raiz = pasta();
        marcar(raiz.path(), "agentes", NUMERO);
        let socket = SocketFalso::default();
        let r = rodar(
            &[
                "send",
                "--data",
                texto(raiz.path()),
                "--conta",
                "agentes",
                "--to",
                NUMERO,
                "--espera",
                "0s",
            ],
            "Aviso",
            &[],
            &socket,
        );
        assert_eq!(
            (r.codigo, r.saida.as_str()),
            (0, "enviado id=TESTE1 conta=agentes\n"),
            "{r:?}"
        );
        let envios = socket.envios.lock().expect("envios");
        let (caminho, pedido) = &envios[0];
        assert_eq!(caminho, &socket_agentes(raiz.path()));
        assert_eq!(
            (
                pedido.para.as_str(),
                pedido.tipo.as_str(),
                pedido.origem.as_str(),
                pedido.texto.as_str()
            ),
            (NUMERO, "texto", "manual", "Aviso")
        );
    }

    #[test]
    fn send_pessoal_resolve_o_destino_no_historico_e_cita_o_nome() {
        let raiz = pasta();
        let config = pasta();
        let banco = raiz.path().join("historico.db");
        let chave = Chave::carregar_ou_criar(&config.path().join("zap").join("chave"), &banco)
            .expect("chave");
        Historico::abrir(&banco, &chave)
            .expect("histórico")
            .salvar_mensagem(&Mensagem {
                conversa: "120363000000000001@g.us".to_owned(),
                id: "m1".to_owned(),
                tipo: "texto".to_owned(),
                texto: "oi".to_owned(),
                em: 100,
                ..Mensagem::default()
            })
            .expect("salvar");
        let socket = SocketFalso::default();
        let r = rodar(
            &[
                "send",
                "--data",
                texto(raiz.path()),
                "--to",
                "120363000000000001@g.us",
            ],
            "Bom dia\n",
            &[("XDG_CONFIG_HOME", texto(config.path()))],
            &socket,
        );
        assert_eq!(
            (r.codigo, r.saida.as_str()),
            (
                0,
                "enviado id=TESTE1 para=120363000000000001@g.us nome=\"\"\n"
            ),
            "{r:?}"
        );
        let envios = socket.envios.lock().expect("envios");
        assert_eq!(envios[0].0, raiz.path().join("zap.sock"));
        assert_eq!(envios[0].1.texto, "Bom dia");
    }

    #[test]
    fn send_pessoal_sem_historico_falha_sem_enviar() {
        let (raiz, config) = (pasta(), pasta());
        let socket = SocketFalso::default();
        let r = rodar(
            &["send", "--data", texto(raiz.path()), "--to", NUMERO],
            "oi",
            &[("XDG_CONFIG_HOME", texto(config.path()))],
            &socket,
        );
        assert_eq!(r.codigo, 1, "{r:?}");
        assert!(r.erro.contains("historico.db"), "{r:?}");
        assert!(socket.envios.lock().expect("envios").is_empty());
        assert!(
            !config.path().join("zap").join("chave").exists(),
            "a leitura não cria a chave"
        );
    }

    #[test]
    fn send_pessoal_recusa_arquivo() {
        let r = rodar(
            &[
                "send",
                "--data",
                "/tmp",
                "--to",
                NUMERO,
                "--arquivo",
                "/tmp/x.png",
            ],
            "",
            &[],
            &SocketFalso::default(),
        );
        assert_eq!(
            (r.codigo, r.erro.as_str()),
            (1, "erro: --arquivo só vale numa conta de agente\n")
        );
    }

    /// Um nome com `..` ou `/` sairia da pasta de dados.
    #[test]
    fn rejeita_nome_de_conta_invalido() {
        let raiz = pasta();
        let r = rodar(
            &[
                "send",
                "--data",
                texto(raiz.path()),
                "--conta",
                "../outra",
                "--to",
                NUMERO,
            ],
            "Aviso",
            &[],
            &SocketFalso::default(),
        );
        assert_eq!(r.codigo, 1, "{r:?}");
        assert!(r.erro.contains("nome de conta inválido"), "{r:?}");
    }

    /// `zap avisar` com arquivo manda o tipo pela extensão, e a legenda é opcional.
    #[test]
    fn avisar_com_arquivo_manda_o_tipo_pela_extensao_e_legenda_opcional() {
        let raiz = pasta();
        marcar(raiz.path(), "agentes", NUMERO);
        let arquivos = pasta();
        let casos = [
            ("demo.mp4", "Vídeo da busca", "video", "video/mp4"),
            ("tela.png", "", "imagem", "image/png"),
            ("relatorio.pdf", "", "documento", "application/pdf"),
            // Sem o codec o WhatsApp recebe o .ogg como áudio que não toca.
            ("aviso.ogg", "", "audio", "audio/ogg; codecs=opus"),
            ("aviso.opus", "", "audio", "audio/ogg; codecs=opus"),
            ("musica.mp3", "", "audio", "audio/mpeg"),
        ];
        for (nome, legenda, tipo, mime) in casos {
            let arquivo = arquivos.path().join(nome);
            let conteudo = format!("conteúdo de {nome}");
            std::fs::write(&arquivo, &conteudo).expect("arquivo");
            let socket = SocketFalso::default();
            let r = rodar(
                &[
                    "avisar",
                    "--data",
                    texto(raiz.path()),
                    "--espera",
                    "0s",
                    "--agente",
                    "teste",
                    "--arquivo",
                    texto(&arquivo),
                ],
                legenda,
                &[],
                &socket,
            );
            assert_eq!(
                (r.codigo, r.saida.as_str()),
                (0, "aviso aceito pelo WhatsApp: id=TESTE1 conta=agentes\n"),
                "{nome}: {r:?}"
            );
            let envios = socket.envios.lock().expect("envios");
            let p = &envios[0].1;
            let dados = base64::engine::general_purpose::STANDARD
                .decode(&p.arquivo)
                .expect("base64");
            assert_eq!(
                (
                    p.tipo.as_str(),
                    p.mime.as_str(),
                    p.nome.as_str(),
                    p.texto.as_str()
                ),
                (tipo, mime, nome, legenda),
                "{nome}"
            );
            assert_eq!(dados, conteudo.as_bytes(), "{nome}");
            assert_eq!(
                (p.origem.as_str(), p.agente.as_str()),
                ("aviso", "teste"),
                "{nome}"
            );
            assert!(!p.para.is_empty(), "{nome}");
        }
    }

    /// `zap avisar` recusa arquivo inexistente ou vazio.
    #[test]
    fn avisar_recusa_arquivo_inexistente_ou_vazio() {
        let raiz = pasta();
        marcar(raiz.path(), "agentes", NUMERO);
        let arquivos = pasta();
        let vazio = arquivos.path().join("vazio.mp4");
        std::fs::write(&vazio, b"").expect("arquivo vazio");
        let inexistente = arquivos.path().join("nao-existe.mp4");
        for (arquivo, esperado) in [
            (&inexistente, "erro: arquivo do aviso: "),
            (&vazio, "erro: arquivo do aviso está vazio\n"),
        ] {
            let socket = SocketFalso::default();
            let r = rodar(
                &[
                    "avisar",
                    "--data",
                    texto(raiz.path()),
                    "--espera",
                    "0s",
                    "--arquivo",
                    texto(arquivo),
                ],
                "",
                &[],
                &socket,
            );
            assert_eq!(r.codigo, 1, "{r:?}");
            assert!(r.erro.starts_with(esperado), "{r:?}");
            assert!(socket.envios.lock().expect("envios").is_empty());
        }
    }

    #[test]
    fn agentes_status_imprime_o_json_com_o_escape_do_go() {
        let raiz = pasta();
        marcar(raiz.path(), "agentes", NUMERO);
        let socket = SocketFalso::default();
        let r = rodar(
            &["agentes", "status", "--data", texto(raiz.path())],
            "",
            &[],
            &socket,
        );
        assert_eq!(r.codigo, 0, "{r:?}");
        assert!(
            r.saida
                .contains(r#""ultimoErro":"\u003cfalha\u003e \u0026 cia""#),
            "{r:?}"
        );
        assert!(
            r.saida.starts_with('{') && r.saida.ends_with("}\n"),
            "{r:?}"
        );
        assert_eq!(
            socket.estatisticas.lock().expect("pedidos")[0],
            socket_agentes(raiz.path())
        );
    }

    #[test]
    fn avisar_vai_ao_dono_pela_conta_de_agente_unica() {
        let raiz = pasta();
        marcar(raiz.path(), "bot", NUMERO);
        std::fs::create_dir_all(raiz.path().join("contas").join("loja")).expect("conta comum");
        let socket = SocketFalso::default();
        let r = rodar(
            &[
                "avisar",
                "--data",
                texto(raiz.path()),
                "--espera",
                "0s",
                "--agente",
                "teste",
            ],
            "Aviso",
            &[],
            &socket,
        );
        assert_eq!(
            (r.codigo, r.saida.as_str()),
            (0, "aviso aceito pelo WhatsApp: id=TESTE1 conta=bot\n"),
            "{r:?}"
        );
        let envios = socket.envios.lock().expect("envios");
        let (caminho, pedido) = &envios[0];
        assert_eq!(caminho, &socket_da_conta(raiz.path(), "bot"));
        assert_eq!(
            (
                pedido.para.as_str(),
                pedido.origem.as_str(),
                pedido.agente.as_str()
            ),
            ("5511999999999@s.whatsapp.net", "aviso", "teste")
        );
    }

    #[test]
    fn avisar_sem_conta_de_agente_ou_com_conta_errada_explica_e_nao_envia() {
        let raiz = pasta();
        std::fs::create_dir_all(raiz.path().join("contas").join("loja")).expect("conta comum");
        let socket = SocketFalso::default();
        let avisar = |extra: &[&str]| {
            let mut argumentos = vec!["avisar", "--data", texto(raiz.path()), "--espera", "0s"];
            argumentos.extend_from_slice(extra);
            rodar(&argumentos, "Aviso", &[], &socket)
        };
        for (extra, trecho) in [
            (&[][..], "zap contas adicionar <nome> --agente --dono"),
            (
                &["--conta", "loja"][..],
                "a conta loja não é conta de agente",
            ),
            (
                &["--conta", "pessoal"][..],
                "a conta principal não é conta de agente",
            ),
        ] {
            let r = avisar(extra);
            assert_eq!(r.codigo, 1, "{extra:?}: {r:?}");
            assert!(r.erro.contains(trecho), "{extra:?}: {r:?}");
        }
        assert!(socket.envios.lock().expect("envios").is_empty());
    }

    #[test]
    fn avisar_com_duas_contas_de_agente_exige_a_conta() {
        let raiz = pasta();
        marcar(raiz.path(), "bot", NUMERO);
        marcar(raiz.path(), "outro", "5511988887777");
        let socket = SocketFalso::default();
        let r = rodar(
            &["avisar", "--data", texto(raiz.path()), "--espera", "0s"],
            "Aviso",
            &[],
            &socket,
        );
        assert_eq!(r.codigo, 1, "{r:?}");
        assert!(r.erro.contains("--conta"), "{r:?}");
        let r = rodar(
            &[
                "avisar",
                "--data",
                texto(raiz.path()),
                "--espera",
                "0s",
                "--conta",
                "outro",
            ],
            "Aviso",
            &[],
            &socket,
        );
        assert_eq!(r.codigo, 0, "{r:?}");
        let envios = socket.envios.lock().expect("envios");
        assert_eq!(envios.len(), 1);
        assert_eq!(envios[0].0, socket_da_conta(raiz.path(), "outro"));
        assert_eq!(envios[0].1.para, "5511988887777@s.whatsapp.net");
    }

    #[test]
    fn avisar_pelo_socket_fora_do_ar_diz_qual_socket() {
        let raiz = pasta();
        marcar(raiz.path(), "bot", NUMERO);
        let fora = SocketFalso {
            fora: true,
            ..SocketFalso::default()
        };
        let r = rodar(
            &["avisar", "--data", texto(raiz.path()), "--espera", "0s"],
            "Aviso",
            &[],
            &fora,
        );
        assert_eq!(r.codigo, 1, "{r:?}");
        assert!(
            r.erro.contains(texto(&socket_da_conta(raiz.path(), "bot"))),
            "{r:?}"
        );
    }

    #[test]
    fn agentes_help_mostra_o_uso_na_saida_padrao_com_codigo_0() {
        for pedido in ["help", "-h", "--help"] {
            let r = rodar(&["agentes", pedido], "", &[], &SocketFalso::default());
            assert_eq!((r.codigo, r.erro.as_str()), (0, ""), "{pedido}");
            assert!(r.saida.contains("zap agentes status"), "{pedido}: {r:?}");
        }
    }

    #[test]
    fn agentes_explica_o_uso_e_aponta_o_configurar_para_zap_contas() {
        let r = rodar(&["agentes"], "", &[], &SocketFalso::default());
        assert_eq!(
            (r.codigo, r.erro.as_str()),
            (
                1,
                "erro: use zap agentes status [--conta <conta de agente>]\n"
            )
        );
        let r = rodar(
            &["agentes", "configurar", "--to", NUMERO],
            "",
            &[],
            &SocketFalso::default(),
        );
        assert_eq!(r.codigo, 1, "{r:?}");
        assert!(
            r.erro.contains("zap contas agente <nome> --dono <número>"),
            "{r:?}"
        );
        let r = rodar(&["agentes", "apagar"], "", &[], &SocketFalso::default());
        assert_eq!(
            (r.codigo, r.erro.as_str()),
            (1, "erro: comando dos agentes desconhecido\n")
        );
    }
}

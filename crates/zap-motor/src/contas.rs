//! Contatos, privacidade, canais e lista de bloqueio no formato do contrato.

use std::collections::HashMap;

use wacore_binary::Jid;
use whatsapp_rust::BlockingError;
use whatsapp_rust::privacy_settings::{PrivacyCategory, PrivacySetting, PrivacyValue};
use whatsapp_rust::{Client, IsOnWhatsAppResult, NewsletterMetadata, UserInfo};

use zap_motor_contrato::{
    CategoriaPrivacidade, ConfiguracaoPrivacidade, ErroMotor, InfoCanal, InfoUsuario,
    ResultadoNumero,
};

use crate::traducao::erro_bloqueio;

/// A lista de bloqueio com cada contato pelo telefone quando o motor conhece o par do `@lid`,
/// senão pelo `@lid`, sem aparelho. A whatsapp-rust só devolve o `jid` do item, então o telefone
/// vem do par `@lid` e telefone que a sessão guardou.
///
/// # Errors
///
/// A consulta falhou (sem conexão, recusa do servidor).
pub(crate) async fn consultar_bloqueio(cliente: &Client) -> Result<Vec<Jid>, ErroMotor> {
    let lista = cliente
        .blocking()
        .get_blocklist()
        .await
        .map_err(erro_bloqueio)?;
    let mut bloqueados = Vec::with_capacity(lista.len());
    for item in lista {
        let jid = item.jid.to_non_ad();
        let telefone = if jid.is_lid() {
            telefone_do_lid(cliente, &jid).await
        } else {
            None
        };
        bloqueados.push(telefone.unwrap_or(jid));
    }
    Ok(bloqueados)
}

/// Bloqueia ou desbloqueia pela `operacao`, buscando o par `@lid` de um telefone que a sessão
/// ainda não conhece.
///
/// O bloqueio leva o `@lid` e o telefone (`vendor/whatsapp-rust/src/features/blocking.rs:49-75`)
/// e falha com `InvalidJid` quando a sessão não tem o par. Aí `buscar_par` pergunta o `@lid` ao
/// servidor (o `get_user_info` grava o par que o servidor devolve) e o bloqueio é tentado mais
/// uma vez. Sem par depois disso, o número não tem WhatsApp.
///
/// # Errors
///
/// [`ErroMotor::NumeroSemWhatsApp`] quando o telefone continua sem par, o erro de `buscar_par`
/// quando a busca falha, e os de [`erro_bloqueio`] nos outros casos.
pub(crate) async fn com_par_lid<Operacao, Bloqueio, Busca, Par>(
    jid: &Jid,
    mut operacao: Operacao,
    buscar_par: Busca,
) -> Result<(), ErroMotor>
where
    Operacao: FnMut() -> Bloqueio,
    Bloqueio: Future<Output = Result<(), BlockingError>>,
    Busca: FnOnce() -> Par,
    Par: Future<Output = Result<(), ErroMotor>>,
{
    match operacao().await {
        Err(BlockingError::InvalidJid(_)) if jid.is_pn() => {
            buscar_par().await?;
            match operacao().await {
                Err(BlockingError::InvalidJid(_)) => Err(ErroMotor::NumeroSemWhatsApp),
                outro => outro.map_err(erro_bloqueio),
            }
        }
        outro => outro.map_err(erro_bloqueio),
    }
}

/// A categoria do contrato no nome do protocolo.
pub(crate) fn categoria_do_motor(categoria: &CategoriaPrivacidade) -> PrivacyCategory {
    match categoria {
        CategoriaPrivacidade::VistoPorUltimo => PrivacyCategory::Last,
        CategoriaPrivacidade::Online => PrivacyCategory::Online,
        CategoriaPrivacidade::Foto => PrivacyCategory::Profile,
        CategoriaPrivacidade::Recado => PrivacyCategory::Status,
        CategoriaPrivacidade::AdicionarEmGrupos => PrivacyCategory::GroupAdd,
        CategoriaPrivacidade::ConfirmacaoLeitura => PrivacyCategory::ReadReceipts,
        CategoriaPrivacidade::Outra(nome) => PrivacyCategory::from(nome.as_str()),
    }
}

/// O valor de privacidade pedido, conferido contra o que a categoria aceita antes de ir à rede.
///
/// # Errors
///
/// [`ErroMotor::PedidoInvalido`] quando a categoria não aceita o valor (`readreceipts` só aceita
/// `all` e `none`, por exemplo).
pub(crate) fn valor_privacidade(
    categoria: &PrivacyCategory,
    valor: &str,
) -> Result<PrivacyValue, ErroMotor> {
    let convertido = PrivacyValue::from(valor);
    if categoria.is_valid_value(&convertido) {
        Ok(convertido)
    } else {
        Err(ErroMotor::PedidoInvalido(format!(
            "a privacidade {} não aceita o valor {valor:?}",
            categoria.as_str()
        )))
    }
}

/// Uma configuração de privacidade lida do servidor.
pub(crate) fn configuracao_privacidade(configuracao: &PrivacySetting) -> ConfiguracaoPrivacidade {
    let categoria = match &configuracao.category {
        PrivacyCategory::Last => CategoriaPrivacidade::VistoPorUltimo,
        PrivacyCategory::Online => CategoriaPrivacidade::Online,
        PrivacyCategory::Profile => CategoriaPrivacidade::Foto,
        PrivacyCategory::Status => CategoriaPrivacidade::Recado,
        PrivacyCategory::GroupAdd => CategoriaPrivacidade::AdicionarEmGrupos,
        PrivacyCategory::ReadReceipts => CategoriaPrivacidade::ConfirmacaoLeitura,
        outra => CategoriaPrivacidade::Outra(outra.as_str().to_owned()),
    };
    ConfiguracaoPrivacidade {
        categoria,
        valor: configuracao.value.as_str().to_owned(),
    }
}

/// Os usuários consultados, na ordem do pedido; os que o servidor devolveu com outro JID (o
/// `@lid` de um telefone pedido) vêm depois, em ordem de JID.
pub(crate) fn info_usuarios(
    pedidos: &[Jid],
    mut respostas: HashMap<Jid, UserInfo>,
) -> Vec<InfoUsuario> {
    let mut usuarios: Vec<InfoUsuario> = pedidos
        .iter()
        .filter_map(|jid| respostas.remove(jid))
        .map(info_usuario)
        .collect();
    let mut restantes: Vec<UserInfo> = respostas.into_values().collect();
    restantes.sort_by_key(|usuario| usuario.jid.to_string());
    usuarios.extend(restantes.into_iter().map(info_usuario));
    usuarios
}

/// A resposta de "este número tem WhatsApp?".
pub(crate) fn resultado_numero(resultado: IsOnWhatsAppResult) -> ResultadoNumero {
    ResultadoNumero {
        jid: resultado.jid,
        telefone: resultado.pn_jid,
        lid: resultado.lid,
        registrado: resultado.is_registered,
    }
}

/// Um canal seguido pela conta.
pub(crate) fn info_canal(canal: NewsletterMetadata) -> InfoCanal {
    InfoCanal {
        jid: canal.jid,
        nome: canal.name,
    }
}

fn info_usuario(usuario: UserInfo) -> InfoUsuario {
    InfoUsuario {
        jid: usuario.jid,
        telefone: usuario.pn_jid,
        lid: usuario.lid,
        recado: usuario.status,
        foto_id: usuario.picture_id,
    }
}

/// O telefone do `@lid` no banco da sessão; falha do banco fica no log e o `@lid` segue.
async fn telefone_do_lid(cliente: &Client, lid: &Jid) -> Option<Jid> {
    match cliente.get_lid_pn_entry(lid).await {
        Ok(par) => par.map(|par| Jid::pn(&*par.phone_number)),
        Err(erro) => {
            log::warn!("lista de bloqueio: sem o telefone do @lid por falha da sessão: {erro}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use wacore_binary::Jid;
    use whatsapp_rust::BlockingError;
    use whatsapp_rust::privacy_settings::{PrivacyCategory, PrivacySetting, PrivacyValue};

    use zap_motor_contrato::{CategoriaPrivacidade, ConfiguracaoPrivacidade, ErroMotor};

    use super::{categoria_do_motor, com_par_lid, configuracao_privacidade, valor_privacidade};

    /// O erro da whatsapp-rust quando a sessão não conhece o par `@lid` e telefone
    /// (`src/features/blocking.rs:55-57`).
    fn sem_par() -> BlockingError {
        BlockingError::InvalidJid("no LID↔PN mapping for provided jid".to_owned())
    }

    /// Respostas do bloqueio, na ordem das tentativas, e quantas vezes cada lado foi chamado.
    struct Bloqueio {
        respostas: Cell<Vec<Result<(), BlockingError>>>,
        tentativas: Cell<usize>,
        buscas: Cell<usize>,
    }

    impl Bloqueio {
        fn com(mut respostas: Vec<Result<(), BlockingError>>) -> Self {
            respostas.reverse();
            Self {
                respostas: Cell::new(respostas),
                tentativas: Cell::new(0),
                buscas: Cell::new(0),
            }
        }

        async fn bloquear(&self, jid: &Jid, busca: Result<(), ErroMotor>) -> Result<(), ErroMotor> {
            com_par_lid(
                jid,
                || {
                    self.tentativas.set(self.tentativas.get() + 1);
                    let mut respostas = self.respostas.take();
                    let resposta = respostas.pop().expect("tentativa a mais");
                    self.respostas.set(respostas);
                    async move { resposta }
                },
                || {
                    self.buscas.set(self.buscas.get() + 1);
                    async move { busca }
                },
            )
            .await
        }
    }

    #[tokio::test]
    async fn telefone_sem_par_busca_o_lid_e_tenta_de_novo() {
        let bloqueio = Bloqueio::com(vec![Err(sem_par()), Ok(())]);

        let resultado = bloqueio.bloquear(&Jid::pn("5562900000001"), Ok(())).await;

        assert_eq!(resultado, Ok(()));
        assert_eq!(bloqueio.buscas.get(), 1);
        assert_eq!(bloqueio.tentativas.get(), 2);
    }

    #[tokio::test]
    async fn telefone_que_continua_sem_par_nao_tem_whatsapp() {
        let bloqueio = Bloqueio::com(vec![Err(sem_par()), Err(sem_par())]);

        let resultado = bloqueio.bloquear(&Jid::pn("5562900000001"), Ok(())).await;

        assert_eq!(resultado, Err(ErroMotor::NumeroSemWhatsApp));
        assert_eq!(bloqueio.buscas.get(), 1);
        assert_eq!(bloqueio.tentativas.get(), 2);
    }

    #[tokio::test]
    async fn busca_do_par_que_falhou_volta_o_erro_dela_sem_nova_tentativa() {
        let bloqueio = Bloqueio::com(vec![Err(sem_par())]);

        let resultado = bloqueio
            .bloquear(&Jid::pn("5562900000001"), Err(ErroMotor::Desconectado))
            .await;

        assert_eq!(resultado, Err(ErroMotor::Desconectado));
        assert_eq!(bloqueio.tentativas.get(), 1);
    }

    #[tokio::test]
    async fn lid_sem_par_nao_busca_pelo_telefone() {
        let bloqueio = Bloqueio::com(vec![Err(sem_par())]);

        let resultado = bloqueio
            .bloquear(&Jid::lid("100000000000001"), Ok(()))
            .await;

        assert!(
            matches!(resultado, Err(ErroMotor::PedidoInvalido(_))),
            "{resultado:?}"
        );
        assert_eq!(bloqueio.buscas.get(), 0);
    }

    #[test]
    fn categorias_do_contrato_vao_com_os_nomes_do_protocolo() {
        let categorias = [
            CategoriaPrivacidade::VistoPorUltimo,
            CategoriaPrivacidade::Online,
            CategoriaPrivacidade::Foto,
            CategoriaPrivacidade::Recado,
            CategoriaPrivacidade::AdicionarEmGrupos,
            CategoriaPrivacidade::ConfirmacaoLeitura,
            CategoriaPrivacidade::Outra("calladd".to_owned()),
        ];

        let nomes: Vec<String> = categorias
            .iter()
            .map(|categoria| categoria_do_motor(categoria).as_str().to_owned())
            .collect();

        assert_eq!(
            nomes,
            [
                "last",
                "online",
                "profile",
                "status",
                "groupadd",
                "readreceipts",
                "calladd"
            ]
        );
    }

    #[test]
    fn configuracao_lida_volta_para_a_categoria_do_contrato() {
        let lida = PrivacySetting {
            category: PrivacyCategory::ReadReceipts,
            value: PrivacyValue::None,
        };
        let desconhecida = PrivacySetting {
            category: PrivacyCategory::DefenseMode,
            value: PrivacyValue::OnStandard,
        };

        assert_eq!(
            [&lida, &desconhecida].map(configuracao_privacidade),
            [
                ConfiguracaoPrivacidade {
                    categoria: CategoriaPrivacidade::ConfirmacaoLeitura,
                    valor: "none".to_owned(),
                },
                ConfiguracaoPrivacidade {
                    categoria: CategoriaPrivacidade::Outra("defense".to_owned()),
                    valor: "on_standard".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn valor_que_a_categoria_nao_aceita_e_recusado_antes_da_rede() {
        let leitura = PrivacyCategory::ReadReceipts;

        assert_eq!(valor_privacidade(&leitura, "none"), Ok(PrivacyValue::None));
        assert!(matches!(
            valor_privacidade(&leitura, "contacts"),
            Err(ErroMotor::PedidoInvalido(_))
        ));
        assert!(matches!(
            valor_privacidade(&PrivacyCategory::Online, "contacts"),
            Err(ErroMotor::PedidoInvalido(_))
        ));
    }
}

//! Grupos: informações, membros, nome, descrição, permissões, saída, criação e convites.

use std::sync::Arc;

use zap_api::{
    ConfigGrupo, CorpoCriarGrupo, CorpoDescricaoGrupo, CorpoMembros, CorpoNomeGrupo, Falhas,
    LinkConvite,
};

use super::Saida;
use crate::servidor::Api;
use crate::servidor::erros::{ok_ou_falha, valor_ou_falha};
use crate::servidor::pedido::Pedido;

/// `GET /api/conversas/{jid}/grupo`: participantes, descrição e permissões.
pub(super) async fn grupo(api: Arc<Api>, pedido: Pedido) -> Saida {
    Ok(valor_ou_falha(
        api.acoes.grupo(pedido.parametro("jid")).await,
    ))
}

/// `POST /api/conversas/{jid}/membros` com `{"acao", "membros"}`: adiciona, remove, promove ou
/// rebaixa e devolve quem o WhatsApp recusou (`{"falhas": []}` sem recusa).
pub(super) async fn membros(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let corpo: CorpoMembros = pedido.json().await?;
    Ok(valor_ou_falha(
        api.acoes
            .alterar_membros(&jid, &corpo.acao, &corpo.membros)
            .await
            .map(|falhas| Falhas { falhas }),
    ))
}

/// `POST /api/conversas/{jid}/grupo/nome` com `{"nome"}`.
pub(super) async fn renomear(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let corpo: CorpoNomeGrupo = pedido.json().await?;
    Ok(ok_ou_falha(
        api.acoes.renomear_grupo(&jid, &corpo.nome).await,
    ))
}

/// `POST /api/conversas/{jid}/grupo/descricao` com `{"descricao"}`.
pub(super) async fn descrever(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let corpo: CorpoDescricaoGrupo = pedido.json().await?;
    Ok(ok_ou_falha(
        api.acoes.descrever_grupo(&jid, &corpo.descricao).await,
    ))
}

/// `POST /api/conversas/{jid}/sair`.
pub(super) async fn sair(api: Arc<Api>, pedido: Pedido) -> Saida {
    Ok(ok_ou_falha(
        api.acoes.sair_do_grupo(pedido.parametro("jid")).await,
    ))
}

/// `POST /api/grupos` com `{"nome", "membros"}`: o grupo novo e quem não entrou.
pub(super) async fn criar(api: Arc<Api>, pedido: Pedido) -> Saida {
    let corpo: CorpoCriarGrupo = pedido.json().await?;
    Ok(valor_ou_falha(
        api.acoes.criar_grupo(&corpo.nome, &corpo.membros).await,
    ))
}

/// `GET /api/convites?link=`: a prévia do grupo do convite.
pub(super) async fn previa_convite(api: Arc<Api>, pedido: Pedido) -> Saida {
    Ok(valor_ou_falha(
        api.acoes.previa_convite(pedido.consulta("link")).await,
    ))
}

/// `POST /api/convites/entrar` com `{"link"}`.
pub(super) async fn entrar_por_link(api: Arc<Api>, pedido: Pedido) -> Saida {
    let corpo: LinkConvite = pedido.json().await?;
    Ok(valor_ou_falha(api.acoes.entrar_por_link(&corpo.link).await))
}

/// `GET /api/conversas/{jid}/convite`: o link de convite do grupo.
pub(super) async fn convite(api: Arc<Api>, pedido: Pedido) -> Saida {
    Ok(valor_ou_falha(
        api.acoes
            .link_convite(pedido.parametro("jid"))
            .await
            .map(|link| LinkConvite { link }),
    ))
}

/// `POST /api/conversas/{jid}/grupo/config`: aplica só as permissões presentes no corpo.
pub(super) async fn configurar(api: Arc<Api>, pedido: Pedido) -> Saida {
    let jid = pedido.parametro("jid").to_owned();
    let config: ConfigGrupo = pedido.json().await?;
    Ok(ok_ou_falha(api.acoes.configurar_grupo(&jid, config).await))
}

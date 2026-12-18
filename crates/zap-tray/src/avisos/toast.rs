//! Notificações do Windows: toasts do WinRT (`Windows.UI.Notifications`) com o AUMID do zap.
//!
//! O conteúdo (XML, tag e chave do clique) é puro e fica no `xml`; aqui ficam só as chamadas ao
//! WinRT. O clique volta pelo evento `Activated` do próprio toast, dentro deste processo: sem
//! ativador COM registrado, um toast clicado depois de o tray sair não faz nada.
//!
//! # AUMID
//!
//! Um app sem pacote só mostra toast com um AUMID registrado em
//! `Software\Classes\AppUserModelId\<AUMID>`, com `DisplayName` e `IconUri` (passo 1 de "Send a
//! local toast notification from other types of unpackaged apps", da Microsoft, removido do
//! Learn em 07/2025; a última versão está no `MicrosoftDocs/windows-dev-docs`, commit `2e559c1`,
//! `hub/apps/design/shell/tiles-and-notifications/send-local-toast-other-apps.md`). A página usa
//! o `HKEY_LOCAL_MACHINE`; o `HKEY_CURRENT_USER` vale igual (é a mesma árvore `Classes`, por
//! usuário) e dispensa administrador, como faz o gpui (`gpui_platform_windows`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    ToastActivatedEventArgs, ToastDismissalReason, ToastDismissedEventArgs, ToastFailedEventArgs,
    ToastNotification, ToastNotificationManager, ToastNotifier,
};
use windows::core::{HSTRING, IInspectable, Interface};

use super::xml::{self, GRUPO};
use super::{Acao, Aviso, ComandoAviso, alvo, alvo_chamada};
use crate::nucleo::Entrada;

/// O AUMID do zap: o nome e o ícone que o Windows mostra nos toasts.
pub(crate) const AUMID: &str = "zapPessoal.zap";
/// O nome do app nos toasts.
const NOME: &str = "zap";
/// A chave do botão "Atualizar" do `zap atualizar --avisar`.
const ACAO_ATUALIZAR: &str = "atualizar";

/// Falha ao mostrar uma notificação do Windows.
#[derive(Debug, thiserror::Error)]
pub enum ErroAviso {
    /// O WinRT recusou o toast (ou ele falhou ao aparecer).
    #[error("o Windows recusou a notificação: {0}")]
    Windows(#[from] windows::core::Error),
}

/// Mostra os toasts do tray e devolve os cliques ao laço.
pub(crate) struct Notificador {
    notificador: ToastNotifier,
    entradas: Sender<Entrada>,
    /// Os toasts mostrados, por alvo: o evento `Activated` só chega enquanto o objeto vive.
    abertos: HashMap<String, ToastNotification>,
}

impl Notificador {
    /// Registra o AUMID com o `icone` e abre o notificador dele.
    pub(crate) fn conectar(icone: &Path, entradas: Sender<Entrada>) -> Result<Self, ErroAviso> {
        registrar_aumid(Some(icone));
        Ok(Self {
            notificador: notificador()?,
            entradas,
            abertos: HashMap::new(),
        })
    }

    /// Atende um comando do laço.
    pub(crate) fn tratar(&mut self, comando: ComandoAviso) {
        match comando {
            ComandoAviso::Notificar(aviso) => {
                if let Err(erro) = self.notificar(&aviso) {
                    log::warn!("notificação falhou: {erro}");
                }
            }
            ComandoAviso::Fechar(conversa) => self.fechar(&conversa),
            ComandoAviso::FecharChamada(id) => self.fechar(&alvo_chamada(&id)),
        }
    }

    /// Mostra o toast do `aviso`; o da mesma conversa (mesma tag e grupo) é substituído.
    fn notificar(&mut self, aviso: &Aviso) -> Result<(), ErroAviso> {
        let toast = criar(&xml::toast(aviso))?;
        let alvo = alvo(&aviso.conversa, aviso.chamada.as_deref());
        toast.SetTag(&HSTRING::from(xml::tag(&alvo)))?;
        toast.SetGroup(&HSTRING::from(GRUPO))?;
        let entradas = self.entradas.clone();
        let conversa = aviso.conversa.clone();
        let chamada = aviso.chamada.clone();
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
            move |_, argumentos| {
                let acao = Acao {
                    conversa: conversa.clone(),
                    chave: xml::chave(&argumentos_do_clique(argumentos.as_ref())).to_owned(),
                    chamada: chamada.clone(),
                };
                // O laço já saiu: o tray está fechando.
                let _ = entradas.send(Entrada::Acao(acao));
                Ok(())
            },
        ))?;
        self.notificador.Show(&toast)?;
        self.abertos.insert(alvo, toast);
        Ok(())
    }

    /// Tira o toast do `alvo` da tela e da central de notificações.
    fn fechar(&mut self, alvo: &str) {
        if let Some(toast) = self.abertos.remove(alvo) {
            // O toast pode já ter saído da tela, então a falha é ignorada.
            let _ = self.notificador.Hide(&toast);
        }
        let removido = ToastNotificationManager::History().and_then(|historico| {
            historico.RemoveGroupedTagWithId(
                &HSTRING::from(xml::tag(alvo)),
                &HSTRING::from(GRUPO),
                &HSTRING::from(AUMID),
            )
        });
        if let Err(erro) = removido {
            log::debug!("toast de {alvo} não removido da central: {erro}");
        }
    }
}

/// Pergunta pelo toast se a versão nova deve ser instalada (o `zap atualizar --avisar`) e espera
/// a resposta. `true` no clique no botão "Atualizar" ou no corpo; `false` quando o usuário
/// dispensa o toast ou a `espera` acaba (aí o toast sai da tela).
///
/// Registra sozinho o AUMID, sem trocar o ícone que o `zap tray` gravou.
///
/// # Errors
///
/// [`ErroAviso::Windows`] quando o WinRT recusa o toast ou ele falha ao aparecer.
pub fn perguntar_atualizacao(
    titulo: &str,
    corpo: &str,
    espera: Duration,
) -> Result<bool, ErroAviso> {
    registrar_aumid(None);
    let notificador = notificador()?;
    let toast = criar(&xml::avulso(
        titulo,
        corpo,
        &[("Atualizar", ACAO_ATUALIZAR)],
    ))?;
    let (resposta, recebe) = mpsc::channel::<Result<bool, ErroAviso>>();
    let clique = resposta.clone();
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
        move |_, _| {
            let _ = clique.send(Ok(true));
            Ok(())
        },
    ))?;
    let dispensa = resposta.clone();
    toast.Dismissed(&TypedEventHandler::<
        ToastNotification,
        ToastDismissedEventArgs,
    >::new(move |_, argumentos| {
        // O `TimedOut` só leva o toast para a central, onde o clique ainda vale.
        let motivo = argumentos
            .as_ref()
            .and_then(|a| a.Reason().ok())
            .unwrap_or(ToastDismissalReason::TimedOut);
        if motivo != ToastDismissalReason::TimedOut {
            let _ = dispensa.send(Ok(false));
        }
        Ok(())
    }))?;
    toast.Failed(
        &TypedEventHandler::<ToastNotification, ToastFailedEventArgs>::new(move |_, argumentos| {
            let erro = argumentos
                .as_ref()
                .and_then(|a| a.ErrorCode().ok())
                .map_or_else(
                    windows::core::Error::empty,
                    windows::core::Error::from_hresult,
                );
            let _ = resposta.send(Err(ErroAviso::Windows(erro)));
            Ok(())
        }),
    )?;
    notificador.Show(&toast)?;
    match recebe.recv_timeout(espera) {
        Ok(resposta) => resposta,
        Err(_) => {
            let _ = notificador.Hide(&toast);
            Ok(false)
        }
    }
}

/// Mostra um toast simples, sem botões, e volta sem esperar.
///
/// Registra sozinho o AUMID, sem trocar o ícone que o `zap tray` gravou.
///
/// # Errors
///
/// [`ErroAviso::Windows`] quando o WinRT recusa o toast.
pub fn informar(titulo: &str, corpo: &str) -> Result<(), ErroAviso> {
    registrar_aumid(None);
    let toast = criar(&xml::avulso(titulo, corpo, &[]))?;
    notificador()?.Show(&toast)?;
    Ok(())
}

/// Registra o AUMID do zap no `HKEY_CURRENT_USER` (veja o topo do módulo). Sem `icone`, deixa o
/// `IconUri` que já estiver lá. A falha só vai ao log: o toast é tentado do mesmo jeito.
fn registrar_aumid(icone: Option<&Path>) {
    let registrado = windows_registry::CURRENT_USER
        .create(format!(r"Software\Classes\AppUserModelId\{AUMID}"))
        .and_then(|chave| {
            chave.set_expand_string("DisplayName", NOME)?;
            if let Some(icone) = icone {
                chave.set_expand_string("IconUri", icone.display().to_string())?;
            }
            Ok(())
        });
    if let Err(erro) = registrado {
        log::warn!(
            "não foi possível registrar o AUMID {AUMID}; os toasts podem não aparecer: {erro}"
        );
    }
}

fn notificador() -> windows::core::Result<ToastNotifier> {
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))
}

/// O toast do `conteudo` XML.
fn criar(conteudo: &str) -> windows::core::Result<ToastNotification> {
    let documento = XmlDocument::new()?;
    documento.LoadXml(&HSTRING::from(conteudo))?;
    ToastNotification::CreateToastNotification(&documento)
}

/// Os argumentos do clique: o `arguments` do botão ou o `launch` do corpo.
fn argumentos_do_clique(argumentos: Option<&IInspectable>) -> String {
    argumentos
        .and_then(|a| a.cast::<ToastActivatedEventArgs>().ok())
        .and_then(|a| a.Arguments().ok())
        .map(|a| a.to_string_lossy())
        .unwrap_or_default()
}

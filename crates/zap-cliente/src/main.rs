//! A janela do zap (GPUI): fala só com a API da conta, pelo socket (ou, no Windows, pela porta
//! local com a chave).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod acoes;
mod api;
mod app;
mod assets;
mod config;
mod datas;
mod eventos;
#[cfg(test)]
mod falso;
mod midia;
mod modelo;
mod processo;
mod rotas;
mod telas;
mod tema;
mod ui;

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};

use zap_regras::contas;

fn main() -> Result<(), api::ErroApi> {
    env_logger::init();
    let socket = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(socket_padrao);
    let conta = contas::Local::do_socket(&socket).nome;
    let titulo = contas::titulo_janela(&conta);
    let sessao = Arc::new(api::Sessao::abrir(socket)?);
    gpui_platform::application()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            if let Err(e) = cx.text_system().add_fonts(assets::fontes()) {
                log::warn!("fontes: {e}");
            }
            cx.bind_keys(ui::campo::atalhos());
            cx.bind_keys(app::atalhos());
            let bounds = Bounds::centered(None, size(px(1400.), px(900.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(760.), px(520.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some(titulo.into()),
                        ..Default::default()
                    }),
                    app_id: Some(contas::classe_janela(&conta)),
                    ..Default::default()
                },
                move |window, cx| {
                    let zap = cx.new(|cx| app::Zap::new(sessao, window, cx));
                    // Abre uma conversa já na partida (provas de tela e o "abrir" da bandeja).
                    if let Ok(jid) = std::env::var("ZAP_ABRIR") {
                        zap.update(cx, |z, cx| z.abrir(jid, cx));
                    }
                    zap
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    Ok(())
}

/// Socket da conta pessoal na pasta de dados do `zap` (`$XDG_DATA_HOME/zap`, ou
/// `~/.local/share/zap`; no Windows, `%LOCALAPPDATA%\zap`).
fn socket_padrao() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_default()
        .join("zap")
        .join(zap_regras::contas::ARQUIVO_SOCKET)
}

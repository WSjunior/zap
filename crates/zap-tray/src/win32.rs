//! As chamadas Win32 do tray no Windows, todas `unsafe` na crate `windows`, juntas aqui: a fila
//! de mensagens da thread da bandeja, a procura da janela do `zap-cliente` e o foco dela.
//!
//! Cada função expõe uma interface segura; o resto do crate continua sem `unsafe`.

#![allow(unsafe_code)]

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_MOUSE, SendInput};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, DispatchMessageW, EnumWindows, GetClassNameW,
    GetForegroundWindow, GetMessageW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, MSG,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SW_RESTORE, SW_SHOW, SetForegroundWindow,
    SetTimer, ShowWindow, TranslateMessage, WM_APP,
};
use windows::core::{BOOL, PWSTR};

/// A mensagem que acorda a thread da bandeja para ler os comandos do laço.
const WM_ACORDAR: u32 = WM_APP + 1;

/// O ID da thread que chama.
pub(crate) fn id_da_thread() -> u32 {
    // SAFETY: sem argumentos nem efeitos; só lê o ID da thread atual.
    unsafe { GetCurrentThreadId() }
}

/// Cria a fila de mensagens da thread atual, para o [`acordar`] de outra thread não se perder
/// antes do primeiro [`esperar_mensagem`].
pub(crate) fn preparar_fila() {
    let mut mensagem = MSG::default();
    // SAFETY: `mensagem` é um MSG válido e vivo durante a chamada; o PM_NOREMOVE só espia a
    // fila, e o efeito que interessa é o Windows criar a fila da thread.
    unsafe {
        let _ = PeekMessageW(&raw mut mensagem, None, 0, 0, PM_NOREMOVE);
    }
}

/// Liga um relógio da thread atual que manda uma mensagem a cada `milissegundos`: dentro do laço
/// modal do menu aberto, as mensagens da thread se perdem, e o relógio garante a próxima volta.
pub(crate) fn ligar_relogio(milissegundos: u32) {
    // SAFETY: sem janela nem função de retorno, o relógio só põe WM_TIMER na fila desta thread.
    let id = unsafe { SetTimer(None, 0, milissegundos, None) };
    if id == 0 {
        log::warn!("não foi possível ligar o relógio da bandeja");
    }
}

/// Acorda a thread `thread` (presa no [`esperar_mensagem`]). Diz se a mensagem entrou na fila.
pub(crate) fn acordar(thread: u32) -> bool {
    // SAFETY: só põe uma mensagem sem ponteiros (WPARAM e LPARAM zerados) na fila da thread; uma
    // thread que já saiu faz a chamada falhar, sem efeito.
    unsafe { PostThreadMessageW(thread, WM_ACORDAR, WPARAM(0), LPARAM(0)).is_ok() }
}

/// Espera a próxima mensagem da thread atual e a entrega à janela dela (a do ícone na bandeja).
/// Volta `false` no `WM_QUIT` ou em erro: a thread deve parar.
pub(crate) fn esperar_mensagem() -> bool {
    let mut mensagem = MSG::default();
    // SAFETY: `mensagem` é um MSG válido e vivo; o GetMessageW o preenche e o TranslateMessage e
    // o DispatchMessageW só leem o que ele preencheu, na mesma thread que criou as janelas.
    unsafe {
        let resultado = GetMessageW(&raw mut mensagem, None, 0, 0).0;
        if resultado <= 0 {
            return false;
        }
        let _ = TranslateMessage(&raw const mensagem);
        DispatchMessageW(&raw const mensagem);
    }
    true
}

/// Uma janela de primeiro nível aberta.
#[derive(Debug, Clone)]
pub(crate) struct JanelaAberta {
    /// O `HWND` como número, que vira o endereço da janela.
    pub(crate) hwnd: isize,
    pub(crate) classe: String,
    pub(crate) titulo: String,
    /// O caminho do executável do processo dono, quando o Windows deixa ler.
    pub(crate) programa: Option<OsString>,
}

/// As janelas de primeiro nível da sessão, com classe, título e programa.
pub(crate) fn janelas_abertas() -> Vec<JanelaAberta> {
    let mut hwnds: Vec<HWND> = Vec::new();
    // SAFETY: o LPARAM leva o endereço de `hwnds`, que vive até o EnumWindows voltar; o
    // `juntar_janela` é chamado só durante o EnumWindows, na mesma thread.
    let _ = unsafe { EnumWindows(Some(juntar_janela), LPARAM(&raw mut hwnds as isize)) };
    hwnds
        .into_iter()
        .map(|hwnd| JanelaAberta {
            hwnd: hwnd.0 as isize,
            classe: classe_de(hwnd),
            titulo: titulo_de(hwnd),
            programa: programa_de(hwnd),
        })
        .collect()
}

/// O retorno do EnumWindows: junta cada janela no `Vec<HWND>` do LPARAM.
unsafe extern "system" fn juntar_janela(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: o LPARAM é o `&mut Vec<HWND>` do `janelas_abertas`, vivo e sem outro empréstimo
    // enquanto o EnumWindows roda.
    let hwnds = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    hwnds.push(hwnd);
    BOOL(1)
}

fn classe_de(hwnd: HWND) -> String {
    let mut texto = [0u16; 256];
    // SAFETY: o buffer é nosso e o tamanho vai junto (a fatia); o HWND pode ter fechado, e aí a
    // chamada só devolve 0.
    let tamanho = unsafe { GetClassNameW(hwnd, &mut texto) };
    String::from_utf16_lossy(&texto[..usize::try_from(tamanho).unwrap_or(0)])
}

fn titulo_de(hwnd: HWND) -> String {
    let mut texto = [0u16; 512];
    // SAFETY: como no `classe_de`: buffer nosso com o tamanho na fatia.
    let tamanho = unsafe { GetWindowTextW(hwnd, &mut texto) };
    String::from_utf16_lossy(&texto[..usize::try_from(tamanho).unwrap_or(0)])
}

fn programa_de(hwnd: HWND) -> Option<OsString> {
    let mut pid = 0u32;
    // SAFETY: `pid` é nosso e vivo durante a chamada.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
    if pid == 0 {
        return None;
    }
    // SAFETY: só pede a leitura limitada do processo; o HANDLE é fechado logo abaixo.
    let processo = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut caminho = [0u16; 1024];
    let mut tamanho = u32::try_from(caminho.len()).unwrap_or(0);
    // SAFETY: o buffer é nosso, com o tamanho em `tamanho`, que a chamada troca pelo usado; o
    // HANDLE é o aberto acima e é fechado depois, uma vez só.
    let lido = unsafe {
        let lido = QueryFullProcessImageNameW(
            processo,
            PROCESS_NAME_WIN32,
            PWSTR(caminho.as_mut_ptr()),
            &raw mut tamanho,
        );
        let _ = CloseHandle(processo);
        lido
    };
    lido.ok()?;
    let usado = usize::try_from(tamanho).unwrap_or(0).min(caminho.len());
    Some(OsString::from_wide(&caminho[..usado]))
}

/// Traz a janela `hwnd` para frente, restaurando-a se estiver minimizada. Diz se ela ficou em
/// primeiro plano.
///
/// O Windows só deixa trocar a janela da frente o processo que recebeu a última entrada do
/// usuário (o clique no ícone, sim; o botão de um toast, nem sempre). Os contornos, na ordem:
/// uma entrada vazia de mouse pelo `SendInput`, que faz deste processo o da última entrada (o
/// que o PowerToys faz), e o `AttachThreadInput` com a thread da janela da frente.
pub(crate) fn focar(hwnd: isize) -> bool {
    let janela = HWND(hwnd as *mut core::ffi::c_void);
    // SAFETY: um HWND que fechou nesse meio-tempo só faz as chamadas falharem; nenhuma recebe
    // ponteiro nosso.
    unsafe {
        if IsIconic(janela).as_bool() {
            let _ = ShowWindow(janela, SW_RESTORE);
        } else {
            let _ = ShowWindow(janela, SW_SHOW);
        }
        if SetForegroundWindow(janela).as_bool() && GetForegroundWindow() == janela {
            return true;
        }
    }
    let entrada = INPUT {
        r#type: INPUT_MOUSE,
        ..INPUT::default()
    };
    // SAFETY: a fatia tem um INPUT válido (movimento zero) e o tamanho é o da estrutura.
    unsafe {
        let _ = SendInput(&[entrada], i32::try_from(size_of::<INPUT>()).unwrap_or(0));
        if SetForegroundWindow(janela).as_bool() && GetForegroundWindow() == janela {
            return true;
        }
    }
    // SAFETY: liga a entrada desta thread à da janela da frente só durante a troca e desliga em
    // seguida; com a da frente já sendo desta thread (ou nenhuma), não liga nada.
    unsafe {
        let frente = GetForegroundWindow();
        let thread_da_frente = GetWindowThreadProcessId(frente, None);
        let esta = GetCurrentThreadId();
        let ligada = thread_da_frente != 0
            && thread_da_frente != esta
            && AttachThreadInput(esta, thread_da_frente, true).as_bool();
        let _ = BringWindowToTop(janela);
        let _ = SetForegroundWindow(janela);
        if ligada {
            let _ = AttachThreadInput(esta, thread_da_frente, false);
        }
        GetForegroundWindow() == janela
    }
}

/// Deixa o processo `pid` trazer a própria janela para frente (o `zap-cliente` recém-aberto).
pub(crate) fn permitir_foco(pid: u32) {
    // SAFETY: só repassa ao processo `pid` a permissão de foco que este processo tiver; sem ela,
    // a chamada falha sem efeito.
    let _ = unsafe { AllowSetForegroundWindow(pid) };
}

//! Espera de tarefas do tokio que repassa o pânico a quem espera, como se o trabalho rodasse na
//! própria tarefa.

use tokio::task::JoinHandle;

/// Espera a tarefa, repassando o pânico dela.
pub(crate) async fn aguardar<T>(tarefa: JoinHandle<T>) -> T {
    match tarefa.await {
        Ok(valor) => valor,
        Err(erro) => std::panic::resume_unwind(erro.into_panic()),
    }
}

/// Roda `f` no pool de bloqueio do tokio e devolve o resultado; `None` quando a tarefa foi
/// cancelada com o runtime encerrando. Um pânico dentro de `f` continua na tarefa que chamou.
pub(crate) async fn bloqueio<T, F>(f: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(valor) => Some(valor),
        Err(erro) => match erro.try_into_panic() {
            Ok(panico) => std::panic::resume_unwind(panico),
            Err(_) => None,
        },
    }
}

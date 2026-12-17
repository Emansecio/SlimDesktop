//! Impede a suspensão ociosa do sistema enquanto há trabalho em andamento, com janela de
//! tolerância de 60 segundos após o término para evitar liga/desliga entre turnos consecutivos.

use std::time::{Duration, Instant};

/// Tempo de espera após o fim do trabalho antes de liberar o bloqueio de suspensão.
const GRACE: Duration = Duration::from_secs(60);

trait AwakeBackend {
    fn acquire(&mut self) -> bool;
    fn release(&mut self);
}

#[derive(Default)]
struct AwakeCore<B: AwakeBackend> {
    backend: B,
    holding: bool,
    release_at: Option<Instant>,
}

impl<B: AwakeBackend> AwakeCore<B> {
    fn new(backend: B) -> Self {
        Self {
            backend,
            holding: false,
            release_at: None,
        }
    }

    fn update(&mut self, enabled: bool, busy: bool, now: Instant) -> Option<Duration> {
        if !enabled {
            self.release_now();
            return None;
        }
        if busy {
            self.release_at = None;
            if !self.holding {
                self.holding = self.backend.acquire();
            }
            return None;
        }
        if !self.holding {
            self.release_at = None;
            return None;
        }
        let deadline = *self.release_at.get_or_insert_with(|| now + GRACE);
        if now >= deadline {
            self.release_now();
            None
        } else {
            Some(deadline.saturating_duration_since(now))
        }
    }

    fn release_now(&mut self) {
        self.release_at = None;
        if self.holding {
            self.backend.release();
            self.holding = false;
        }
    }
}

impl<B: AwakeBackend> Drop for AwakeCore<B> {
    fn drop(&mut self) {
        self.release_now();
    }
}

/// Guarda de energia do processo: mantém o sistema acordado (a tela ainda pode apagar) enquanto
/// o agente ou comandos trabalham, liberando imediatamente ao cair ou ao desativar a opção.
#[derive(Default)]
pub struct AwakeGuard {
    inner: AwakeCore<sys::OsBackend>,
}

impl AwakeGuard {
    pub fn new() -> Self {
        Self {
            inner: AwakeCore::new(sys::OsBackend::default()),
        }
    }

    /// Atualiza o estado conforme a preferência e a atividade atual. Retorna `Some(restante)`
    /// durante a janela de tolerância antes de liberar; caso contrário, `None`.
    pub fn update(&mut self, enabled: bool, busy: bool, now: Instant) -> Option<Duration> {
        self.inner.update(enabled, busy, now)
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use std::process::{Child, Command, Stdio};

    #[derive(Default)]
    pub(super) struct OsBackend {
        child: Option<Child>,
    }

    impl super::AwakeBackend for OsBackend {
        fn acquire(&mut self) -> bool {
            if self.child.is_some() {
                return true;
            }
            let pid = std::process::id().to_string();
            // `-i` evita só o sono ocioso do sistema (a tela pode apagar); `-w` encerra junto com o processo.
            self.child = Command::new("/usr/bin/caffeinate")
                .args(["-i", "-w", &pid])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok();
            self.child.is_some()
        }

        fn release(&mut self) {
            if let Some(mut child) = self.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

#[cfg(windows)]
mod sys {
    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetThreadExecutionState(es_flags: u32) -> u32;
    }

    #[derive(Default)]
    pub(super) struct OsBackend {
        active: bool,
    }

    impl super::AwakeBackend for OsBackend {
        fn acquire(&mut self) -> bool {
            if !self.active {
                // SAFETY: chamada direta à API Win32 sem ponteiros; ajusta apenas a flag de energia da thread.
                let prev = unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
                self.active = prev != 0;
            }
            self.active
        }

        fn release(&mut self) {
            if self.active {
                // SAFETY: restaura o estado padrão de energia da thread atual.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
                self.active = false;
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod sys {
    #[derive(Default)]
    pub(super) struct OsBackend;

    impl super::AwakeBackend for OsBackend {
        fn acquire(&mut self) -> bool {
            true
        }

        fn release(&mut self) {}
    }
}

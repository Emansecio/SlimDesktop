//! Impede a suspensão ociosa do sistema enquanto há trabalho em andamento, com janela de
//! tolerância de 60 segundos após o término para evitar liga/desliga entre turnos consecutivos.

use std::time::{Duration, Instant};

/// Tempo de espera após o fim do trabalho antes de liberar o bloqueio de suspensão.
pub const GRACE: Duration = Duration::from_secs(60);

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

    #[cfg(test)]
    fn is_holding(&self) -> bool {
        self.holding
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct Counts {
        acquires: Rc<Cell<usize>>,
        releases: Rc<Cell<usize>>,
    }

    struct FakeBackend {
        counts: Counts,
    }

    impl AwakeBackend for FakeBackend {
        fn acquire(&mut self) -> bool {
            self.counts.acquires.set(self.counts.acquires.get() + 1);
            true
        }

        fn release(&mut self) {
            self.counts.releases.set(self.counts.releases.get() + 1);
        }
    }

    fn fake_guard() -> (AwakeCore<FakeBackend>, Counts) {
        let counts = Counts::default();
        let guard = AwakeCore::new(FakeBackend {
            counts: counts.clone(),
        });
        (guard, counts)
    }

    #[test]
    fn acquires_on_busy_and_holds_during_grace_then_releases() {
        let (mut guard, counts) = fake_guard();
        let t0 = Instant::now();

        assert_eq!(guard.update(true, false, t0), None);
        assert!(!guard.is_holding());

        assert_eq!(guard.update(true, true, t0), None);
        assert!(guard.is_holding());
        assert_eq!(counts.acquires.get(), 1);

        // Permanece ocupado sem adquirir duas vezes.
        assert_eq!(guard.update(true, true, t0 + Duration::from_secs(5)), None);
        assert_eq!(counts.acquires.get(), 1);

        // Trabalho terminou: entra na janela de tolerância de 60s.
        let t_idle = t0 + Duration::from_secs(10);
        assert_eq!(guard.update(true, false, t_idle), Some(GRACE));
        assert!(guard.is_holding());
        assert_eq!(counts.releases.get(), 0);

        // Ainda dentro da tolerância após 40s.
        assert_eq!(
            guard.update(true, false, t_idle + Duration::from_secs(40)),
            Some(Duration::from_secs(20))
        );
        assert!(guard.is_holding());

        // Ao completar 60s, libera imediatamente.
        assert_eq!(guard.update(true, false, t_idle + GRACE), None);
        assert!(!guard.is_holding());
        assert_eq!(counts.releases.get(), 1);

        // Chamadas ociosas seguintes não liberam de novo.
        assert_eq!(
            guard.update(true, false, t_idle + GRACE + Duration::from_secs(5)),
            None
        );
        assert_eq!(counts.releases.get(), 1);
    }

    #[test]
    fn becoming_busy_again_cancels_grace_without_reacquiring() {
        let (mut guard, counts) = fake_guard();
        let t0 = Instant::now();

        guard.update(true, true, t0);
        assert_eq!(
            guard.update(true, false, t0 + Duration::from_secs(1)),
            Some(GRACE)
        );
        assert_eq!(guard.update(true, true, t0 + Duration::from_secs(30)), None);
        assert!(guard.is_holding());
        assert_eq!(counts.acquires.get(), 1);
        assert_eq!(counts.releases.get(), 0);

        // Nova ociosidade reinicia a janela cheia de 60s.
        let t2 = t0 + Duration::from_secs(50);
        assert_eq!(guard.update(true, false, t2), Some(GRACE));
        assert_eq!(
            guard.update(true, false, t2 + Duration::from_secs(59)),
            Some(Duration::from_secs(1))
        );
        assert!(guard.is_holding());
        assert_eq!(guard.update(true, false, t2 + GRACE), None);
        assert!(!guard.is_holding());
        assert_eq!(counts.releases.get(), 1);
    }

    #[test]
    fn disabling_releases_immediately_whether_busy_or_in_grace() {
        let (mut guard, counts) = fake_guard();
        let t0 = Instant::now();

        guard.update(true, true, t0);
        assert_eq!(guard.update(false, true, t0 + Duration::from_secs(2)), None);
        assert!(!guard.is_holding());
        assert_eq!(counts.releases.get(), 1);

        guard.update(true, true, t0 + Duration::from_secs(3));
        assert_eq!(
            guard.update(true, false, t0 + Duration::from_secs(4)),
            Some(GRACE)
        );
        assert_eq!(
            guard.update(false, false, t0 + Duration::from_secs(10)),
            None
        );
        assert!(!guard.is_holding());
        assert_eq!(counts.acquires.get(), 2);
        assert_eq!(counts.releases.get(), 2);
    }

    #[test]
    fn drop_releases_only_when_holding() {
        let (guard_idle, counts_idle) = fake_guard();
        drop(guard_idle);
        assert_eq!(counts_idle.releases.get(), 0);

        let (mut guard_busy, counts_busy) = fake_guard();
        guard_busy.update(true, true, Instant::now());
        assert!(guard_busy.is_holding());
        drop(guard_busy);
        assert_eq!(counts_busy.releases.get(), 1);
    }
}

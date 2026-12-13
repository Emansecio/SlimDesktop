use super::*;

#[derive(Default)]
pub(super) struct DoneSignal {
    mu: Mutex<bool>,
    cv: Condvar,
}

impl DoneSignal {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub(super) fn mark_done(&self) {
        let mut done = lock(&self.mu);
        if !*done {
            *done = true;
            self.cv.notify_all();
        }
    }

    pub(super) fn is_done(&self) -> bool {
        *lock(&self.mu)
    }

    pub(super) fn wait_timeout(&self, max: Duration) -> bool {
        let until = Instant::now() + max;
        let mut done = lock(&self.mu);
        while !*done {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let (guard, res) = self
                .cv
                .wait_timeout(done, left)
                .unwrap_or_else(|p| p.into_inner());
            done = guard;
            if res.timed_out() && !*done && Instant::now() >= until {
                return false;
            }
        }
        true
    }
}

pub(super) enum Ctl {
    Cancel,
    Shutdown,
    /// A pessoa respondeu a um pedido (id do pedido).
    Reply(String, Reply),
    /// Mensagem para a execução em curso: o Slim entrega na próxima pausa entre turnos.
    Steer(String),
    /// "Tentar de novo" com a conexão pausada.
    Retry,
}

/// O que a interface pode pedir a uma execução nativa.
pub struct Control {
    pub(super) tx: Option<Sender<Ctl>>,
    pub(super) done: Arc<DoneSignal>,
    pub(super) wake: Arc<Mutex<Option<WakeSignal>>>,
}

impl Control {
    pub(super) fn new(
        tx: Sender<Ctl>,
        done: Arc<DoneSignal>,
        wake: Arc<Mutex<Option<WakeSignal>>>,
    ) -> Self {
        Control {
            tx: Some(tx),
            done,
            wake,
        }
    }

    #[cfg(test)]
    fn dummy(tx: Sender<Ctl>) -> Self {
        Self::new(tx, DoneSignal::new(), Arc::new(Mutex::new(None)))
    }

    fn notify_wake(&self) {
        if let Some(wake) = lock(&self.wake).as_ref() {
            wake.notify();
        }
    }

    fn send_ctl(&self, msg: Ctl) -> bool {
        let ok = self.tx.as_ref().is_some_and(|tx| tx.send(msg).is_ok());
        if ok {
            self.notify_wake();
        }
        ok
    }

    /// Interrompe a execução em curso (o Slim fecha o turno e guarda a sessão).
    pub fn cancel(&self) {
        let _ = self.send_ctl(Ctl::Cancel);
    }

    /// Ao fechar o app ou apagar a conversa: interrompe e desliga o motor.
    pub fn shutdown(&self) {
        let _ = self.send_ctl(Ctl::Shutdown);
    }

    /// Entrega a resposta da pessoa a um pedido em aberto.
    pub fn reply(&self, id: &str, reply: Reply) -> bool {
        !self.is_done() && self.send_ctl(Ctl::Reply(id.to_string(), reply))
    }

    /// Manda uma mensagem para a execução em curso sem esperar ela acabar.
    pub fn steer(&self, text: String) -> bool {
        !self.is_done() && self.send_ctl(Ctl::Steer(text))
    }

    /// Pede ao Slim para tentar de novo a conexão pausada.
    pub fn retry(&self) -> bool {
        !self.is_done() && self.send_ctl(Ctl::Retry)
    }

    pub fn is_done(&self) -> bool {
        self.done.is_done()
    }

    pub(crate) fn wait_done(&self, max: Duration) -> bool {
        self.done.wait_timeout(max)
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        drop(self.tx.take());
        self.notify_wake();
    }
}

pub(super) fn route(f: impl FnOnce() + Send + 'static) -> bool {
    if std::thread::Builder::new()
        .name("slim-desktop-motor".into())
        .spawn(f)
        .is_err()
    {
        // A closure caiu sem rodar: a execução já recebeu o erro e o fim.
        crate::agent::wake();
        return false;
    }
    true
}

pub(super) enum Peek<T> {
    Empty,
    Item(T),
    Closed,
}

impl<T> Peek<T> {
    pub(super) fn probe(&mut self, rx: &Receiver<T>) -> bool {
        if !matches!(self, Peek::Empty) {
            return true;
        }
        match rx.try_recv() {
            Ok(v) => {
                *self = Peek::Item(v);
                true
            }
            Err(TryRecvError::Disconnected) => {
                *self = Peek::Closed;
                true
            }
            Err(TryRecvError::Empty) => false,
        }
    }

    pub(super) fn next(&mut self, rx: &Receiver<T>) -> Result<T, TryRecvError> {
        match std::mem::replace(self, Peek::Empty) {
            Peek::Item(v) => Ok(v),
            Peek::Closed => Err(TryRecvError::Disconnected),
            Peek::Empty => rx.try_recv(),
        }
    }
}

/// Quem recebe os eventos de uma mensagem. Ao cair, garante o fim (`Exited`) e marca a execução
/// como acabada, aconteça o que acontecer no caminho.
pub(super) struct Sub {
    pub(super) tx: Sender<AgentEvent>,
    pub(super) ctl: Receiver<Ctl>,
    pub(super) peek_ctl: Peek<Ctl>,
    pub(super) done: Arc<DoneSignal>,
    pub(super) wake: Arc<Mutex<Option<WakeSignal>>>,
    /// Execução que o motor começou sozinho: se o app não a quiser, só deixa de encaminhar.
    pub(super) adopted: bool,
    pub(super) finished: bool,
}

impl Sub {
    pub(super) fn attach_wake(&self, wake: &WakeSignal) {
        *lock(&self.wake) = Some(wake.clone());
        wake.notify();
    }

    pub(super) fn say(&self, ev: AgentEvent) -> bool {
        self.tx.send(ev).is_ok()
    }

    pub(super) fn finish(mut self, code: Option<i32>) {
        let _ = self.tx.send(AgentEvent::Exited {
            code,
            stderr_tail: String::new(),
        });
        self.finished = true;
        crate::agent::wake();
    }
}

impl Drop for Sub {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.tx.send(AgentEvent::Error(
                "O motor do Slim parou sem concluir a resposta.".into(),
            ));
            let _ = self.tx.send(AgentEvent::Exited {
                code: Some(0),
                stderr_tail: String::new(),
            });
            crate::agent::wake();
        }
        self.done.mark_done();
    }
}

pub(super) fn pair() -> (RunHandle, Sub) {
    let (tx, rx) = channel();
    let (ctl_tx, ctl_rx) = channel();
    let done = DoneSignal::new();
    let wake = Arc::new(Mutex::new(None));
    (
        RunHandle::new(rx, Control::new(ctl_tx, done.clone(), wake.clone())),
        Sub {
            tx,
            ctl: ctl_rx,
            peek_ctl: Peek::Empty,
            done,
            wake,
            adopted: false,
            finished: false,
        },
    )
}

/// Para os testes da tela: um motor aberto (sem Slim) com `jobs` comandos em segundo plano
/// rodando, até a guarda cair.
#[cfg(test)]
pub(crate) struct FakeJobs(u64);

#[cfg(test)]
impl FakeJobs {
    pub(crate) fn new(jobs: usize) -> Self {
        let id = u64::MAX - 2000 - NEXT_HOST.fetch_add(1, Ordering::Relaxed);
        let mut pool = lock(&POOL);
        pool.insert(
            id,
            HostEntry {
                tx: Some(channel().0),
                cwd: PathBuf::from("/teste-jobs-falsos"),
                jobs,
                ..HostEntry::default()
            },
        );
        recount_jobs(&pool);
        FakeJobs(id)
    }
}

#[cfg(test)]
impl Drop for FakeJobs {
    fn drop(&mut self) {
        let mut pool = lock(&POOL);
        pool.remove(&self.0);
        recount_jobs(&pool);
    }
}

/// Para os testes da tela: uma execução cujos eventos o próprio teste manda.
#[cfg(test)]
pub(crate) fn scripted_run() -> (RunHandle, Sender<AgentEvent>) {
    let (tx, rx) = channel();
    let (ctl, _) = channel();
    (RunHandle::new(rx, Control::dummy(ctl)), tx)
}

/// Para os testes da tela: como `scripted_run`, guardando as mensagens em trânsito que a tela
/// mandou para a execução.
#[cfg(test)]
pub(crate) fn scripted_run_with_steers() -> (RunHandle, Sender<AgentEvent>, impl Fn() -> Vec<String>)
{
    let (tx, rx) = channel();
    let (ctl, ctl_rx) = channel();
    let steers = move || {
        ctl_rx
            .try_iter()
            .filter_map(|c| if let Ctl::Steer(t) = c { Some(t) } else { None })
            .collect()
    };
    (RunHandle::new(rx, Control::dummy(ctl)), tx, steers)
}

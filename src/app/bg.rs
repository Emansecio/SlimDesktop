//! Canais de trabalho em segundo plano (`BgSlot` e `BgQueue`) com `ctx.request_repaint()` automático.

use eframe::egui;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

/// Tarefa única em segundo plano (`Option<Receiver<T>>`) que acorda a janela quando termina.
pub(super) struct BgSlot<T> {
    rx: Option<Receiver<T>>,
}

impl<T> Default for BgSlot<T> {
    fn default() -> Self {
        Self { rx: None }
    }
}

impl<T: Send + 'static> BgSlot<T> {
    pub fn is_busy(&self) -> bool {
        self.rx.is_some()
    }

    pub fn clear(&mut self) {
        self.rx = None;
    }

    pub fn spawn(&mut self, ctx: &egui::Context, f: impl FnOnce() -> T + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
        self.rx = Some(rx);
    }

    /// Devolve `None` enquanto roda, `Some(Some(v))` ao concluir e `Some(None)` se desconectou.
    pub fn poll_raw(&mut self) -> Option<Option<T>> {
        let rx = self.rx.as_ref()?;
        match rx.try_recv() {
            Ok(v) => {
                self.rx = None;
                Some(Some(v))
            }
            Err(TryRecvError::Disconnected) => {
                self.rx = None;
                Some(None)
            }
            Err(TryRecvError::Empty) => None,
        }
    }

    pub fn poll(&mut self) -> Option<T> {
        self.poll_raw().flatten()
    }
}

/// Canal reutilizável (`Sender` sob demanda + dreno completo por quadro).
pub(super) struct BgQueue<T> {
    tx: Option<Sender<T>>,
    rx: Option<Receiver<T>>,
}

impl<T> Default for BgQueue<T> {
    fn default() -> Self {
        Self { tx: None, rx: None }
    }
}

impl<T> BgQueue<T> {
    pub fn sender(&mut self) -> Sender<T> {
        if self.tx.is_none() {
            let (tx, rx) = mpsc::channel();
            self.tx = Some(tx);
            self.rx = Some(rx);
        }
        self.tx
            .as_ref()
            .expect("canal BgQueue inicializado")
            .clone()
    }

    pub fn drain(&self) -> Vec<T> {
        let Some(rx) = &self.rx else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            out.push(msg);
        }
        out
    }
}

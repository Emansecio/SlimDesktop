//! Vigia de agente parado. Segue as regras do vigia nativo (`reason-hang-recovery`):
//! - confere uma vez por segundo (`ReasonHangRecovery.main`, timer de 1,0 s em 0x100010b5c);
//! - avisa a partir de 30 s parado (`RecoveryState.stillHung`, 0x100001c98), só com a pessoa
//!   olhando para o app (`Attention.watching`, 0x100004498);
//! - "Esperar" adia o aviso por 120 s (`RecoveryState.deferPrompt`, 0x100001cdc);
//! - um salto de relógio acima de 10 s (computador dormiu) não conta como parado
//!   (`RecoveryState.health`, 0x100001b24);
//! - o aviso some sozinho quando o sinal volta (abortModal no timer, 0x100005880).
//!
//! Aqui o "sinal" é qualquer saída do agente, em vez das batidas do processo da interface.
//! Quando quem trabalha é outro (o agente espera subagentes), o sinal é o avanço deles: `observe`.

const TICK_S: f64 = 1.0;
pub const PROMPT_S: f64 = 30.0;
const POSTPONE_S: f64 = 120.0;
pub const SLEEP_GAP_S: f64 = 10.0;

#[derive(Clone, Debug)]
pub struct Watch {
    started: f64,
    last_beat: f64,
    last_tick: f64,
    postpone_until: f64,
    prompt: bool,
    /// Última marca de avanço vista em `observe`.
    mark: Option<u64>,
}

impl Watch {
    pub fn new(now: f64) -> Self {
        Self {
            started: now,
            last_beat: now,
            last_tick: now,
            postpone_until: f64::NEG_INFINITY,
            prompt: false,
            mark: None,
        }
    }

    /// O agente mandou algo: está vivo.
    pub fn beat(&mut self, now: f64) {
        self.last_beat = now;
        self.prompt = false;
    }

    /// Sinal indireto: o agente está calado porque espera o trabalho de outros. `mark` resume o
    /// estado deles e só conta como vida quando muda (parados, o silêncio segue contando).
    pub fn observe(&mut self, now: f64, mark: u64) {
        if self.mark != Some(mark) {
            self.mark = Some(mark);
            self.beat(now);
        }
    }

    /// A próxima chamada de `tick` vai agir (passou `TICK_S` desde a última conferência).
    pub fn due(&self, now: f64) -> bool {
        now - self.last_tick >= TICK_S
    }

    /// Segundos desde o início do turno atual (nunca negativo).
    pub fn elapsed(&self, now: f64) -> f64 {
        (now - self.started).max(0.0)
    }

    /// Segundos sem nada do agente (nunca negativo).
    pub fn stall(&self, now: f64) -> f64 {
        (now - self.last_beat).max(0.0)
    }

    /// Segundos sem nada do agente, descontando um eventual salto de relógio acima de
    /// `SLEEP_GAP_S` antes de `tick` rodar.
    pub fn stall_compensated(&self, now: f64) -> f64 {
        let gap = now - self.last_tick;
        let last_beat = if gap > SLEEP_GAP_S {
            (self.last_beat + gap).min(now)
        } else {
            self.last_beat
        };
        (now - last_beat).max(0.0)
    }

    pub fn prompt_open(&self) -> bool {
        self.prompt
    }

    /// Uma conferência do relógio com o limite padrão (`PROMPT_S`).
    /// Só age a cada `TICK_S`; devolve true quando o aviso abriu ou fechou.
    pub fn tick(&mut self, now: f64, watching: bool) -> bool {
        self.tick_with_threshold(now, watching, PROMPT_S)
    }

    /// Uma conferência do relógio com limite adaptado à fase atual (`threshold_s`, mínimo `PROMPT_S`).
    /// Só age a cada `TICK_S`; devolve true quando o aviso abriu ou fechou.
    pub fn tick_with_threshold(&mut self, now: f64, watching: bool, threshold_s: f64) -> bool {
        let gap = now - self.last_tick;
        if gap < TICK_S {
            return false;
        }
        if gap > SLEEP_GAP_S {
            // O relógio pulou (o computador dormiu ou o app ficou parado): esse tempo não conta.
            self.last_beat = (self.last_beat + gap).min(now);
        }
        self.last_tick = now;
        let threshold = threshold_s.max(PROMPT_S);
        let before = self.prompt;
        let stall = self.stall(now);
        if self.prompt {
            if stall < threshold {
                self.prompt = false;
            }
        } else if stall >= threshold && now >= self.postpone_until && watching {
            self.prompt = true;
        }
        before != self.prompt
    }

    /// "Esperar": fecha o aviso e só volta a avisar depois de `POSTPONE_S`.
    pub fn defer(&mut self, now: f64) {
        self.postpone_until = now + POSTPONE_S;
        self.prompt = false;
    }

    /// Adia o aviso por pelo menos `seconds` (por exemplo, durante o intervalo de um retry agendado).
    pub fn defer_for(&mut self, now: f64, seconds: f64) {
        self.postpone_until = self.postpone_until.max(now + seconds.max(0.0));
        self.prompt = false;
    }
}

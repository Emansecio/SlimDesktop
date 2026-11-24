//! Vigia de agente parado. Segue as regras do vigia nativo do original
//! (`reason-hang-recovery`, Swift), lidas do código de máquina; endereços em MECHANICS.md:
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

pub const TICK_S: f64 = 1.0;
pub const PROMPT_S: f64 = 30.0;
pub const POSTPONE_S: f64 = 120.0;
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

    pub fn prompt_open(&self) -> bool {
        self.prompt
    }

    /// Uma conferência do relógio. Só age a cada `TICK_S`; devolve true quando o aviso abriu ou fechou.
    pub fn tick(&mut self, now: f64, watching: bool) -> bool {
        let gap = now - self.last_tick;
        if gap < TICK_S {
            return false;
        }
        if gap > SLEEP_GAP_S {
            // O relógio pulou (o computador dormiu ou o app ficou parado): esse tempo não conta.
            self.last_beat = (self.last_beat + gap).min(now);
        }
        self.last_tick = now;
        let before = self.prompt;
        let stall = self.stall(now);
        if self.prompt {
            if stall < PROMPT_S {
                self.prompt = false;
            }
        } else if stall >= PROMPT_S && now >= self.postpone_until && watching {
            self.prompt = true;
        }
        before != self.prompt
    }

    /// "Esperar": fecha o aviso e só volta a avisar depois de `POSTPONE_S`.
    pub fn defer(&mut self, now: f64) {
        self.postpone_until = now + POSTPONE_S;
        self.prompt = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(w: &mut Watch, from: f64, to: f64, watching: bool) {
        let mut t = from;
        while t <= to {
            w.tick(t, watching);
            t += 1.0;
        }
    }

    #[test]
    fn prompts_after_thirty_seconds_only_when_watching() {
        let mut w = Watch::new(0.0);
        run(&mut w, 1.0, 29.0, true);
        assert!(!w.prompt_open());
        assert_eq!(w.stall(29.0), 29.0);
        run(&mut w, 30.0, 40.0, false);
        assert!(!w.prompt_open(), "sem a pessoa olhando não avisa");
        assert!(w.tick(41.0, true));
        assert!(w.prompt_open());
    }

    #[test]
    fn progress_of_others_counts_only_when_the_mark_changes() {
        let mut w = Watch::new(0.0);
        // Avançando a cada segundo: nunca avisa, por mais que o agente esteja calado.
        for t in 1..=60 {
            w.observe(t as f64, t);
            w.tick(t as f64, true);
        }
        assert!(!w.prompt_open() && w.stall(60.0) == 0.0);
        // A marca parou de mudar: 30 s depois, avisa.
        for t in 61..=89 {
            w.observe(t as f64, 60);
            w.tick(t as f64, true);
        }
        assert!(!w.prompt_open());
        w.observe(90.0, 60);
        assert!(w.tick(90.0, true) && w.prompt_open());
        // Voltou a avançar: o aviso some.
        w.observe(90.5, 61);
        assert!(!w.prompt_open());
    }

    #[test]
    fn due_follows_the_one_second_tick() {
        let mut w = Watch::new(0.0);
        assert!(!w.due(0.5) && w.due(1.0));
        w.tick(1.0, true);
        assert!(!w.due(1.9) && w.due(2.0));
    }

    #[test]
    fn output_closes_the_prompt() {
        let mut w = Watch::new(0.0);
        run(&mut w, 1.0, 31.0, true);
        assert!(w.prompt_open());
        w.beat(31.5);
        assert!(!w.prompt_open());
    }

    #[test]
    fn wait_postpones_for_two_minutes() {
        let mut w = Watch::new(0.0);
        run(&mut w, 1.0, 30.0, true);
        assert!(w.prompt_open());
        w.defer(30.0);
        run(&mut w, 31.0, 149.0, true);
        assert!(!w.prompt_open());
        run(&mut w, 150.0, 150.0, true);
        assert!(w.prompt_open());
    }

    #[test]
    fn clock_jump_is_not_counted() {
        let mut w = Watch::new(0.0);
        w.tick(1.0, true);
        // Dormiu 10 min: ao acordar não está "parado há 10 min".
        w.tick(601.0, true);
        assert!(!w.prompt_open());
        assert!(w.stall(601.0) < 1.0 + f64::EPSILON);
        // Um atraso de 9 s ainda conta.
        let mut v = Watch::new(0.0);
        v.tick(9.0, true);
        assert!((v.stall(9.0) - 9.0).abs() < 1e-9);
    }

    #[test]
    fn works_with_any_clock_origin() {
        let mut w = Watch::new(-100.0);
        run(&mut w, -99.0, -70.0, true);
        assert!(w.prompt_open());
    }

    #[test]
    fn ticks_faster_than_a_second_are_ignored() {
        let mut w = Watch::new(0.0);
        assert!(!w.tick(0.5, true));
        assert_eq!(w.last_tick, 0.0);
    }
}

//! Campainhas: quem está esperando no quadro e quando acordá-lo. Lógica pura (sem arquivo nem
//! sessão): o motor do app (fase 2) chama `turn_ended` quando um turno acaba, `on_entries` quando
//! chegam linhas novas e `take_rings` para saber a quem mandar o aviso.

use super::board::{Entry, Kind};
use super::roster::{Member, Roster};
use std::collections::{BTreeMap, HashMap};

/// Reacordes seguidos sem o agente ler o quadro antes de ele ser dado como travado.
pub const REARM_MAX: u8 = 3;

/// Um aviso para um agente, juntando tudo o que o chamou desde que ele dormiu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ring {
    pub first: u64,
    pub last: u64,
    pub count: usize,
    /// Autores, na ordem em que apareceram, sem repetir.
    pub from: Vec<String>,
    /// `true` quando ao menos uma entrada mencionou o agente diretamente (ou é brief dele).
    pub direct: bool,
}

impl Ring {
    pub(super) fn add(ring: &mut Option<Ring>, e: &Entry, direct: bool) {
        let r = ring.get_or_insert_with(|| Ring {
            first: e.n,
            last: e.n,
            count: 0,
            from: Vec::new(),
            direct: false,
        });
        r.first = r.first.min(e.n);
        r.last = r.last.max(e.n);
        r.count += 1;
        r.direct |= direct;
        if !r.from.contains(&e.from) {
            r.from.push(e.from.clone());
        }
    }

    pub fn merge(&mut self, other: Ring) {
        self.first = self.first.min(other.first);
        self.last = self.last.max(other.last);
        self.count = self.count.saturating_add(other.count);
        self.direct |= other.direct;
        for who in other.from {
            if !self.from.contains(&who) {
                self.from.push(who);
            }
        }
    }

    /// A primeira linha da mensagem que acorda o agente (em inglês, como as respostas das
    /// ferramentas): quantos posts o chamam e de quem.
    pub fn header(&self) -> String {
        let range = if self.first == self.last {
            format!("#{}", self.first)
        } else {
            format!("#{}–#{}", self.first, self.last)
        };
        let who = super::mentions::format_members(self.from.iter().map(String::as_str));
        let msgs = crate::fmt::plural(self.count, "new message", "new messages");
        format!("Board: {msgs} for you ({range}) from {who}.")
    }

    /// O aviso sozinho, quando os posts não vão junto.
    pub fn text(&self) -> String {
        format!(
            "{} Read {} with board_read.",
            self.header(),
            if self.count == 1 { "it" } else { "them" }
        )
    }
}

/// O post chama este agente: não é dele, é post ou aviso, e o menciona (ou ele ouve tudo).
/// Pausado por cota, só a menção direta o chama (e o registro já o tirou da pausa). Entre dois
/// que ouvem tudo (monitor e narrador), só a menção: senão um acordaria o outro sem fim. Num brief,
/// só o dono é chamado: os colegas citados ("avise @check quando acabar") são referência.
pub fn is_direct_call(e: &Entry, m: &Member) -> bool {
    e.mentions_member(&m.spec.name)
        && e.brief_for
            .as_deref()
            .is_none_or(|owner| owner == m.spec.name)
}

pub fn calls_on(e: &Entry, m: &Member, roster: &Roster) -> bool {
    if e.from == m.spec.name || m.paused || !matches!(e.kind, Kind::Post | Kind::Note) {
        return false;
    }
    if is_direct_call(e, m) {
        return true;
    }
    // Narrador só acompanha `Kind::Post` passivamente (ignora `Kind::Note` internos do app).
    e.kind == Kind::Post
        && m.spec.role.hears_everything()
        && !roster
            .get(&e.from)
            .is_some_and(|a| a.spec.role.hears_everything())
}

/// Como terminou o turno de um agente.
#[derive(Debug, PartialEq, Eq)]
pub enum TurnEnd {
    /// Dorme até alguém chamá-lo.
    Parked,
    /// Foi chamado enquanto trabalhava e ainda não leu: acorda de novo na hora.
    Ring(Ring),
    /// Reacordado `REARM_MAX` vezes sem ler o quadro: dorme e é dado como travado.
    Stuck,
    /// Removido: não dorme nem acorda mais.
    Gone,
}

#[derive(Debug, Default)]
pub struct Wake {
    /// Quem dorme, e a partir de qual linha um post pode acordá-lo.
    parked: HashMap<String, u64>,
    /// Avisos juntados desde o último `take_rings`.
    pending: BTreeMap<String, Ring>,
    /// Reacordes seguidos e o cursor de leitura de quando o último aconteceu.
    rearms: HashMap<String, (u8, u64)>,
}

impl Wake {
    #[cfg(test)]
    pub fn is_parked(&self, name: &str) -> bool {
        self.parked.contains_key(name)
    }

    /// Põe para dormir sem olhar o que ele deixou de ler (pausado por cota, swarm parado).
    pub fn park(&mut self, name: &str, since: u64) {
        self.parked.insert(name.to_string(), since);
        self.rearms.remove(name);
    }

    /// Põe para dormir preservando uma campainha pendente quando a entrega foi recusada/adiada.
    pub fn park_with_ring(&mut self, name: &str, since: u64, ring: Option<Ring>) {
        self.parked.insert(name.to_string(), since);
        self.rearms.remove(name);
        if let Some(r) = ring {
            self.pending
                .entry(name.to_string())
                .and_modify(|existing| {
                    existing.first = existing.first.min(r.first);
                    existing.last = existing.last.max(r.last);
                    existing.count += r.count;
                    existing.direct |= r.direct;
                    for author in &r.from {
                        if !existing.from.contains(author) {
                            existing.from.push(author.clone());
                        }
                    }
                })
                .or_insert(r);
        }
    }

    /// O agente começou a trabalhar por outro motivo (uma mensagem sua, por exemplo).
    pub fn unpark(&mut self, name: &str) {
        self.parked.remove(name);
        self.pending.remove(name);
    }

    /// O app entregou posts inline junto do aviso (`cursors::mark_read`): acompanha o avanço
    /// do cursor para que o próximo `turn_ended` não confunda entrega passiva com leitura ativa.
    pub fn on_push_delivered(&mut self, name: &str, delivered: u64) {
        if let Some((_, at)) = self.rearms.get_mut(name) {
            *at = (*at).max(delivered);
        }
    }

    /// O turno acabou. `last_read`: até onde ele leu; `head`: última linha do quadro; `recent`:
    /// linhas a partir de depois de `last_read` (as anteriores são ignoradas).
    pub fn turn_ended(
        &mut self,
        m: &Member,
        roster: &Roster,
        last_read: u64,
        head: u64,
        recent: &[Entry],
    ) -> TurnEnd {
        let name = &m.spec.name;
        if m.removed {
            self.parked.remove(name);
            self.pending.remove(name);
            self.rearms.remove(name);
            return TurnEnd::Gone;
        }
        let mut ring = None;
        for e in recent
            .iter()
            .filter(|e| e.n > last_read && e.n <= head && calls_on(e, m, roster))
        {
            Ring::add(&mut ring, e, is_direct_call(e, m));
        }
        let Some(ring) = ring else {
            self.rearms.remove(name);
            self.parked.insert(name.clone(), head);
            return TurnEnd::Parked;
        };
        // Leu algo desde o último reacorde OU publicou no quadro durante o turno: a conta recomeça.
        let posted_since_read = recent
            .iter()
            .any(|e| e.n > last_read && e.n <= head && e.from == *name && e.kind == Kind::Post);
        let count = match self.rearms.get(name) {
            Some((c, at)) if *at == last_read && !posted_since_read => c + 1,
            _ => 1,
        };
        if count > REARM_MAX {
            self.rearms.remove(name);
            self.parked.insert(name.clone(), head);
            return TurnEnd::Stuck;
        }
        self.rearms.insert(name.clone(), (count, last_read));
        TurnEnd::Ring(ring)
    }

    /// Linhas novas no quadro: junta um aviso para cada agente dormindo que elas chamam. Passar a
    /// mesma linha duas vezes não conta duas vezes.
    pub fn on_entries(&mut self, entries: &[Entry], roster: &Roster) {
        let Some(top) = entries.iter().map(|e| e.n).max() else {
            return;
        };
        for (name, since) in self.parked.iter_mut() {
            let Some(m) = roster.get(name).filter(|m| !m.removed) else {
                continue;
            };
            let mut ring = self.pending.remove(name);
            for e in entries
                .iter()
                .filter(|e| e.n > *since && calls_on(e, m, roster))
            {
                Ring::add(&mut ring, e, is_direct_call(e, m));
            }
            if let Some(r) = ring {
                self.pending.insert(name.clone(), r);
            }
            *since = (*since).max(top);
        }
        // Removidos não dormem mais.
        self.parked
            .retain(|name, _| roster.get(name).is_some_and(|m| !m.removed));
        self.pending
            .retain(|name, _| roster.get(name).is_some_and(|m| !m.removed));
    }

    /// Os avisos a mandar agora; quem os recebe deixa de dormir.
    pub fn take_rings(&mut self) -> Vec<(String, Ring)> {
        let rings: Vec<(String, Ring)> = std::mem::take(&mut self.pending).into_iter().collect();
        for (name, _) in &rings {
            self.parked.remove(name);
        }
        rings
    }

    /// `true` quando há ao menos uma campainha pendente cujo destinatário satisfaça `can_deliver`.
    pub fn has_deliverable_pending_ring(&self, mut can_deliver: impl FnMut(&str) -> bool) -> bool {
        self.pending.keys().any(|name| can_deliver(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_deliverable_pending_ring_respects_predicate() {
        let mut wake = Wake::default();
        let ring = Ring {
            first: 3,
            last: 3,
            count: 1,
            from: vec!["coordinator".into()],
            direct: true,
        };
        wake.park_with_ring("worker", 2, Some(ring));
        assert!(!wake.has_deliverable_pending_ring(|_| false));
        assert!(wake.has_deliverable_pending_ring(|name| name == "worker"));
    }
}

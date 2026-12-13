//! Chaves `egui::Id` compartilhadas entre módulos/funções da interface (evita literais duplicados).

use eframe::egui::Id;

pub(super) fn composer() -> Id {
    Id::unique("composer")
}

pub(super) fn composer_menu() -> Id {
    Id::unique("menu-do-campo")
}

pub(super) fn dialog() -> Id {
    Id::unique("dialog")
}

pub(super) fn dialog_exit() -> Id {
    Id::unique("dialog-exit")
}

pub(super) fn jump_to_end(sid: u64) -> Id {
    Id::unique(("ir-para-o-fim", sid))
}

pub(super) fn diff_wrap_rows(lang: &str) -> Id {
    Id::unique(("diff-wrap-rows", lang))
}

pub(super) fn swarm_tabs() -> Id {
    Id::unique("swarm-tabs")
}

pub(super) fn swarm_node(swarm_id: &str, name: &str) -> Id {
    Id::unique(("swarm-node", swarm_id, name))
}

pub(super) fn find_highlight() -> Id {
    Id::unique("busca-conversa-ativa")
}

pub(super) fn caret_sink() -> Id {
    Id::unique("caret-pos-stream")
}

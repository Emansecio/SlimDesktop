use super::*;

#[test]
fn saver_writes_the_newest_state_and_reports_failures() {
    let dir = std::env::temp_dir().join(format!("slim-desktop-saver-{}", store::now_ms()));
    let path = dir.join("state.json");
    let saver = Saver::start(path.clone(), HashMap::new());
    for k in 0..20 {
        saver.write(format!("{{\"v\":{k}}}").into_bytes()).unwrap();
    }
    assert_eq!(saver.finish(), Some(Ok(())));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{\"v\":19}",
        "o último sempre chega ao disco"
    );
    // Um arquivo no lugar da pasta: a gravação falha e o erro volta para a tela.
    let blocked = dir.join("arquivo");
    std::fs::write(&blocked, "x").unwrap();
    let saver = Saver::start(blocked.join("state.json"), HashMap::new());
    saver.write(b"{}".to_vec()).unwrap();
    assert!(matches!(saver.finish(), Some(Err(_))));
    let _ = std::fs::remove_dir_all(dir);
}

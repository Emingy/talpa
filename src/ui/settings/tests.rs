use crate::config::Config;
use eframe::egui;

#[test]
fn renders_settings_and_preserves_values() {
    let ctx = egui::Context::default();
    let config = Config::default();
    let mut fields = serde_json::to_value(&config).unwrap();
    let output = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| super::utils::draw(ui, "", &mut fields, ""));
    });
    assert!(!output.shapes.is_empty());
    assert_eq!(serde_json::to_value(config).unwrap(), fields);
}

#[test]
fn invalid_edit_keeps_saved_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yml");
    let mut cfg = Config {
        kill_switch: true,
        ..Default::default()
    };
    cfg.tun.static_routes.push("192.168.*".into());
    cfg.save(&path).unwrap();
    cfg.kill_switch = false;
    cfg.ssh.max_tunnels = 0;
    assert!(cfg.save(&path).is_err());
    let saved = Config::read_from(&path).unwrap();
    assert!(saved.kill_switch);
    assert_eq!(saved.tun.static_routes, ["192.168.*"]);
}

#[test]
fn merges_tray_switches_into_local_draft() {
    use super::{types::Editor, utils::synchronize};
    use serde_json::json;
    let mut editor = Editor::default();
    let mut cfg =
        json!({"kill_switch":false,"profiles":[{"name":"dev","enabled":false,"target":"old"}]});
    synchronize(&mut editor, cfg.clone(), vec![]);
    editor.fields["profiles"][0]["target"] = json!("mine");
    cfg["kill_switch"] = json!(true);
    cfg["profiles"][0]["enabled"] = json!(true);
    synchronize(&mut editor, cfg, vec!["example.org".into()]);
    assert_eq!(editor.fields["kill_switch"], true);
    assert_eq!(editor.fields["profiles"][0]["target"], "mine");
    assert_eq!(editor.fields["profiles"][0]["enabled"], true);
    assert_eq!(editor.disabled, ["example.org"]);
    assert!(editor.alternative.is_none());
}

#[test]
fn preserves_both_versions_on_conflict() {
    use super::{types::Editor, utils::synchronize};
    use serde_json::json;
    let mut editor = Editor::default();
    synchronize(&mut editor, json!({"port":1080,"mtu":1500}), vec![]);
    editor.fields = json!({"port":1081,"mtu":1400});
    synchronize(&mut editor, json!({"port":1082,"mtu":1500}), vec![]);
    assert_eq!(editor.fields, json!({"port":1081,"mtu":1400}));
    assert_eq!(editor.alternative, Some(json!({"port":1082,"mtu":1400})));
}

#[test]
fn rejected_save_preserves_the_draft() {
    use super::{Message, types::Editor, utils::receive};
    let (tx, rx) = std::sync::mpsc::channel();
    let fields = serde_json::json!({"port":1083});
    let mut editor = Editor {
        fields: fields.clone(),
        inbox: Some(rx),
        saving: true,
        ..Default::default()
    };
    tx.send(Message::Rejected("conflict".into())).unwrap();
    receive(&mut editor, &egui::Context::default());
    assert_eq!(editor.fields, fields);
    assert_eq!(editor.error, "conflict");
    assert!(!editor.saving);
}

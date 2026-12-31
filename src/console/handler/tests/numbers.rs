use super::{harness, ServerCommand};
use crate::{network::codec::Writes, state::administration::Administration};

#[tokio::test]
async fn numeric_settings_and_admission_caps_survive_invalid_edits_and_restart() {
    let (handler, _rx) = harness("numeric-settings");
    let mut bytes = Vec::new();
    let edits = [
        ("playerlimit ７", 7),
        ("playerlimit 0", 7),
        ("playerlimit -4", 7),
        ("playerlimit 2147483648", 7),
        ("playerlimit +2١47483647", i32::MAX),
        ("playerlimit off", 0),
        ("playerlimit 𝟜", 0),
        ("playerlimit ٢۵", 25),
        ("config port ７２۳४", 7234),
        ("config socketInputPort ٦۸４９", 6849),
        ("config snapshotInterval -２１４７４８３６４８", i32::MIN),
        ("config snapshotInterval 2147483648", i32::MIN),
        ("config snapshotInterval 200", 200),
        ("config roundExtraTime ०३", 3),
        ("config messageRateLimit +４", 4),
        ("config autosaveAmount ०７", 7),
        ("config maxLogLength １２３４５", 12345),
    ];
    bytes.write_b(edits.len() as u8).unwrap();
    for (command, expected) in edits {
        let parsed = ServerCommand::parse(command).unwrap();
        assert!(!handler.handle_command(parsed).await);
        let key = if command.starts_with("config ") {
            command.split(' ').nth(1).unwrap()
        } else {
            "maxPlayers"
        };
        let actual = handler
            .config_entries()
            .find(|(name, _)| *name == key)
            .unwrap()
            .1;
        assert_eq!(actual, expected.to_string(), "{command}");
        bytes.write_utf(command).unwrap();
        bytes.write_i(actual.parse().unwrap()).unwrap();
    }
    let (mut restored, _) = harness("numeric-restart");
    let path = handler.admin.file_path();
    restored.admin = Administration::with_file(path.clone());
    assert!(handler.config_entries().eq(restored.config_entries()));
    std::fs::remove_file(path).unwrap();
    if let Some(dir) = std::env::var_os("OXIDE_HOSTING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("numbers.bin"), bytes).unwrap();
    }
}

use super::*;
use crate::{network::codec::Writes, state::administration::Administration};

fn fresh() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("oxide-logs-{:016x}", rand::random::<u64>()));
    fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn log_rotation_uses_byte_lengths_and_reopens_the_first_available_file() {
    let admin = OperatorSettings::default();
    let folder = fresh();
    let mut files = Files {
        directory: folder.clone(),
        current: None,
    };
    let mut data = Vec::new();
    data.write_bool(admin.logging).unwrap();
    data.write_i(admin.max_log_length).unwrap();
    data.write_bool(admin.debug).unwrap();
    data.write_bool(admin.socket_input).unwrap();
    data.write_utf(&admin.socket_input_address).unwrap();
    data.write_i(admin.socket_input_port.into()).unwrap();
    let steps = [
        (5, "äö", false, 0),   // exactly 5 bytes with the LF
        (5, "X", false, 0),    // open at equality
        (5, "abcd", false, 1), // close with end stamp
        (5, "abc", true, 2),   // skip file 1 at equality
        (4, "ñ", false, 2),
        (6, "x", false, 1), // file 1 can accept entries again
        (5, "aaa", false, 3),
        (1, "q", true, 4),
        (5, "abcde", true, 3),
        (5, "q", false, 4),
    ];
    data.write_b(steps.len() as u8).unwrap();
    for (limit, text, restart, slot) in steps {
        if restart {
            files.current = None;
        }
        files.append(limit, text).unwrap();
        let name = format!("log-{slot}.txt");
        assert!(fs::read_to_string(folder.join(&name))
            .unwrap()
            .ends_with(&format!("{text}\n")));
        data.write_i(limit as i32).unwrap();
        data.write_utf(text).unwrap();
        data.write_bool(restart).unwrap();
        data.write_utf(&name).unwrap();
    }
    drop(files);
    let count = fs::read_dir(&folder).unwrap().count();
    assert_eq!(count, 5);
    data.write_b(count as u8).unwrap();
    for i in 0..count {
        let content = fs::read_to_string(folder.join(format!("log-{i}.txt"))).unwrap();
        let (values, ended) = content
            .split_once("[End of log file. Date: ")
            .map_or((content.as_str(), false), |(before, _)| (before, true));
        data.write_utf(values).unwrap();
        data.write_bool(ended).unwrap();
    }
    if let Some(dest) = std::env::var_os("OXIDE_HOSTING_FIXTURES") {
        fs::write(PathBuf::from(dest).join("journal.bin"), data).unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn operator_output_follows_the_live_policy_and_drains_on_stop() {
    let folder = fresh();
    let path = folder.join("admin.json");
    let logs = folder.join("logs");
    let admin = Administration::with_file(path.clone());
    let journal = Journal::start(admin.operator_settings(), logs.clone()).unwrap();
    let mut client = journal.mirror.live.subscribe();
    output::write_line("first reply".to_owned());
    assert!(client.try_recv().unwrap().ends_with("first reply"));
    admin.set_hosting("logging", "off").unwrap();
    journal.mirror.record("socket only");
    assert_eq!(client.try_recv().unwrap().as_ref(), "socket only");
    admin.set_hosting("logging", "default").unwrap();
    journal.mirror.record("last entry");
    assert_eq!(client.try_recv().unwrap().as_ref(), "last entry");
    drop(journal);
    let contents = fs::read_to_string(logs.join("log-0.txt")).unwrap();
    assert!(contents.contains("first reply") && contents.ends_with("last entry\n"));
    assert!(!contents.contains("socket only"));

    let options = admin.operator_settings();
    assert_eq!(*options.borrow(), OperatorSettings::default());
    for (name, bad) in [
        ("socketInputAddress", "0.0.0.0"),
        ("socketInputAddress", "::"),
        ("socketInputAddress", "10.0.0.1"),
        ("socketInputAddress", "example.invalid"),
        ("socketInputPort", "65536"),
        ("maxLogLength", "0"),
        ("maxLogLength", "-10"),
    ] {
        assert!(admin.set_hosting(name, bad).is_err());
        assert_eq!(*options.borrow(), OperatorSettings::default());
    }
    for (name, value) in [
        ("socketInputAddress", "::1"),
        ("socketInputPort", "7028"),
        ("socketInput", "true"),
        ("maxLogLength", "10"),
        ("debug", "on"),
    ] {
        admin.set_hosting(name, value).unwrap();
    }
    let restored = Administration::with_file(path);
    let settings = restored.operator_settings();
    assert_eq!(*options.borrow(), *settings.borrow());
    assert_eq!(
        settings.borrow().endpoint().unwrap().to_string(),
        "[::1]:7028"
    );
    for name in [
        "socketInputAddress",
        "socketInputPort",
        "socketInput",
        "maxLogLength",
        "debug",
    ] {
        restored.set_hosting(name, "default").unwrap();
    }
    assert_eq!(*settings.borrow(), OperatorSettings::default());
    fs::remove_dir_all(folder).unwrap();
}

#[cfg(unix)]
#[test]
fn a_link_cannot_redirect_the_server_journal() {
    let root = fresh();
    let outside = root.join("other");
    fs::write(&outside, "hello").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("log-0.txt")).unwrap();
    assert!(Files::select(&root, 5_000).is_err());
    assert_eq!(fs::read_to_string(outside).unwrap(), "hello");
    fs::remove_dir_all(root).unwrap();
}

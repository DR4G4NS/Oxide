use super::*;
use std::sync::atomic::Ordering;

fn roster(size: usize) -> Vec<Voter> {
    let names = [
        "Iris",
        "Bob",
        "Ash",
        "Warden",
        "Two Words",
        "Enemy",
        "Sibling",
        "Lee",
    ];
    (0..size)
        .map(|i| Voter {
            id: 400 + i as i32,
            uuid: format!("device-{i}"),
            ip: format!("10.0.0.{}", if i == 6 { 1 } else { i + 1 }),
            name: names[i].into(),
            team: if i == 5 { 2 } else { 1 },
            admin: i == 3,
        })
        .collect()
}

fn put(data: &mut Vec<u8>, value: i32) {
    data.extend(value.to_be_bytes());
}

fn text(data: &mut Vec<u8>, value: &str) {
    put(data, value.len() as i32);
    data.extend(value.as_bytes());
}

#[derive(Default)]
struct Trace {
    data: Vec<u8>,
    counts: [usize; 6],
}

impl Trace {
    fn scenario(&mut self, size: usize, commands: &[(usize, &str)]) {
        self.counts[0] += 1;
        let admin = Administration::with_file(
            std::env::temp_dir().join(format!("oxide-votes-{}.json", std::process::id())),
        );
        let mut players = roster(size);
        put(&mut self.data, size as i32);
        for p in &players {
            put(&mut self.data, p.id);
            text(&mut self.data, &p.uuid);
            text(&mut self.data, &p.ip);
            text(&mut self.data, &p.name);
            put(&mut self.data, p.team.into());
            put(&mut self.data, i32::from(p.admin));
        }
        let mut now = Instant::now();
        put(&mut self.data, commands.len() as i32);
        for &(index, command) in commands {
            put(&mut self.data, index as i32);
            text(&mut self.data, command);
            let events = match command {
                "disable" | "enable" => {
                    admin
                        .votekick_enabled
                        .store(command == "enable", Ordering::Relaxed);
                    vec![]
                }
                "leave" => {
                    players.pop();
                    vec![]
                }
                "expire" => {
                    assert!(!admin.vote_due(now + ROUND - Duration::from_millis(1)));
                    now += ROUND;
                    assert!(admin.vote_due(now));
                    self.counts[5] += 1;
                    admin.expire_vote(now, players.len())
                }
                _ => {
                    let (verb, args) = command.split_once(' ').unwrap_or((command, ""));
                    self.counts[1] += 1;
                    admin.vote_command(now, &players, players[index].id, verb == "/votekick", args)
                }
            };
            put(&mut self.data, events.len() as i32);
            for event in events {
                let (kind, value) = match event {
                    Notice::Reply(msg) => (0, msg),
                    Notice::Announce(msg) => (1, msg),
                    Notice::Kick(uuid) => (2, format!("{uuid} vote {}", KICK_DURATION.as_millis())),
                };
                self.counts[kind + 2] += 1;
                put(&mut self.data, kind as i32);
                text(&mut self.data, &value);
            }
            put(&mut self.data, i32::from(admin.vote_status().is_some()));
        }
        assert!(admin.vote_status().is_none());
    }
}

#[test]
fn client_votes_match_command_feedback_and_results_through_timeout() {
    let mut t = Trace::default();
    t.scenario(2, &[(0, "/votekick Bob invalid"), (1, "/vote y")]);
    t.scenario(
        3,
        &[
            (0, "disable"),
            (0, "/votekick Bob disabled"),
            (0, "enable"),
            (0, "/votekick"),
            (0, "/votekick Bob"),
            (0, "/votekick Unknown absent"),
            (0, "/votekick #400 myself"),
            (0, "/votekick bOB ruined the power grid"),
            (2, "/votekick Iris another"),
            (1, "/vote y"),
            (0, "/vote yes"),
            (2, "/vote c"),
            (2, "/vote maybe"),
            (2, "/vote no"),
            (2, "/vote n"),
            (2, "/vote YES"),
            (0, "/vote yes"),
        ],
    );
    t.scenario(
        4,
        &[
            (0, "/votekick Warden admin"),
            (0, "/votekick #401 blocked"),
            (3, "/vote C"),
            (0, "/votekick Bob retry"),
            (1, "/votekick #402 first"),
            (0, "expire"),
        ],
    );
    t.scenario(
        5,
        &[(0, "/votekick #404 grief"), (1, "/vote yes"), (0, "expire")],
    );
    t.scenario(
        5,
        &[
            (0, "/votekick Bob grief"),
            (2, "/vote yes"),
            (0, "leave"),
            (0, "expire"),
        ],
    );
    t.scenario(
        6,
        &[
            (0, "/votekick"),
            (0, "/votekick #405 not friendly"),
            (4, "/votekick bob repeated grief"),
            (5, "/vote yes"),
            (4, "/vote n"),
            (4, "/vote N"),
            (4, "/vote Y"),
            (0, "/vote yes"),
            (2, "/vote y"),
        ],
    );
    t.scenario(
        8,
        &[
            (0, "/votekick #401 blocks"),
            (6, "/vote yes"),
            (6, "/vote no"),
            (6, "/vote y"),
            (7, "/vote yes"),
            (2, "/vote y"),
        ],
    );
    for count in 3..=8 {
        for choice in ["y", "Y", "yes", "YES", "n", "N", "no", "NO", "other"] {
            let cmd = format!("/vote {choice}");
            let mut actions = vec![(0, "/votekick Bob reason"), (2, &cmd)];
            if count > 4 || !choice.to_ascii_lowercase().starts_with('y') {
                actions.push((0, "expire"));
            }
            t.scenario(count, &actions);
        }
    }
    t.scenario(
        4,
        &[
            (0, "/votekick #𝟜01 unknown"),
            (0, "/votekick #2147483648 overflow"),
            (0, "/votekick #-2147483648 sentinel"),
            (0, "/votekick #+٤０१ grief"),
            (0, "expire"),
        ],
    );
    t.scenario(4, &[(1, "/votekick ırİs grief"), (1, "expire")]);
    assert_eq!(t.counts, [63, 154, 30, 249, 12, 51]);
    if let Some(path) = std::env::var_os("OXIDE_VOTE_FIXTURES") {
        let mut bytes = vec![];
        put(&mut bytes, t.counts[0] as i32);
        bytes.extend(t.data);
        std::fs::write(std::path::Path::new(&path).join("votes.bin"), bytes).unwrap();
    }
}

#[test]
fn vote_window_is_atomic_across_shared_devices_and_parallel_commands() {
    let path = std::env::temp_dir().join(format!("oxide-atomic-vote-{}.json", std::process::id()));
    let admin = Administration::with_file(path.clone());
    let now = Instant::now();
    let players = roster(8);
    assert!(admin.votekick_enabled());
    admin.set_votekick_enabled(false);
    assert!(!Administration::with_file(path.clone()).votekick_enabled());
    admin.set_votekick_enabled(true);
    let _ = std::fs::remove_file(path);
    let start = |now| admin.vote_command(now, &players, 400, true, "Bob reason");
    assert_eq!(start(now).len(), 2);
    let events = std::thread::scope(|scope| {
        (0..24)
            .map(|i| {
                let admin = &admin;
                let players = &players;
                scope.spawn(move || {
                    admin.vote_command(now, players, if i % 2 == 0 { 402 } else { 404 }, false, "y")
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Notice::Kick(_)))
            .count(),
        1
    );
    assert!(!admin.vote_due(now + ROUND));
    assert!(
        matches!(&start(now + COOLDOWN - Duration::from_millis(1))[0], Notice::Reply(s) if s.contains("5 minutes"))
    );
    assert_eq!(start(now + COOLDOWN).len(), 2);
    assert!(matches!(
        &admin.vote_command(now + COOLDOWN + ROUND, &players, 402, false, "yes")[..],
        [Notice::Announce(_), Notice::Reply(_)]
    ));
}

//! Live votes are serialized per server. The deadline and the initiator's
//! cooldown use wall time independently of simulation speed and map changes.
use super::Administration;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub(crate) const KICK_DURATION: Duration = Duration::from_secs(3600);
const ROUND: Duration = Duration::from_secs(30);
const COOLDOWN: Duration = Duration::from_secs(300);

#[derive(Clone, Debug)]
pub(crate) struct Voter {
    pub id: i32,
    pub uuid: String,
    pub ip: String,
    pub name: String,
    pub team: u8,
    pub admin: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    Reply(String),
    Announce(String),
    Kick(String),
}

#[derive(Debug)]
struct Round {
    target: Voter,
    deadline: Instant,
    ballots: HashMap<String, i32>,
    score: i32,
}

#[derive(Default, Debug)]
pub(crate) struct Votes {
    current: Option<Round>,
    cooldowns: HashMap<String, Instant>,
}

impl Administration {
    pub fn votekick_enabled(&self) -> bool {
        self.votekick_enabled.load(super::Ordering::Relaxed)
    }

    pub fn set_votekick_enabled(&self, enabled: bool) {
        self.votekick_enabled
            .store(enabled, super::Ordering::Relaxed);
        self.persist_quiet();
    }

    pub(crate) fn vote_due(&self, now: Instant) -> bool {
        self.votes.lock().due(now)
    }

    pub(crate) fn expire_vote(&self, now: Instant, count: usize) -> Vec<Notice> {
        let mut votes = self.votes.lock();
        if votes.due(now) {
            votes.finish(count)
        } else {
            Vec::new()
        }
    }

    pub(crate) fn vote_command(
        &self,
        now: Instant,
        players: &[Voter],
        id: i32,
        start: bool,
        args: &str,
    ) -> Vec<Notice> {
        let Some(actor) = players.iter().find(|p| p.id == id) else {
            return Vec::new();
        };
        let mut votes = self.votes.lock();
        let mut output = if votes.due(now) {
            votes.finish(players.len())
        } else {
            Vec::new()
        };
        let action = if start {
            votes.start(now, players, actor, args, self.votekick_enabled())
        } else {
            votes.cast(players, actor, args)
        };
        match action {
            Ok(events) => output.extend(events),
            Err(text) => output.push(Notice::Reply(text)),
        }
        output
    }

    #[cfg(test)]
    pub(crate) fn vote_status(&self) -> Option<(String, i32)> {
        self.votes
            .lock()
            .current
            .as_ref()
            .map(|r| (r.target.name.clone(), r.score))
    }
}

type Result = std::result::Result<Vec<Notice>, String>;

fn threshold(count: usize) -> i32 {
    if count > 4 {
        3
    } else {
        2
    }
}

impl Votes {
    fn due(&self, now: Instant) -> bool {
        self.current.as_ref().is_some_and(|r| now >= r.deadline)
    }

    fn start(
        &mut self,
        now: Instant,
        players: &[Voter],
        actor: &Voter,
        args: &str,
        enabled: bool,
    ) -> Result {
        if !enabled {
            return Err("[scarlet]Vote-kick is disabled on this server.".into());
        }
        if players.len() < 3 {
            return Err("[scarlet]At least 3 players are needed to start a votekick.".into());
        }
        if self.current.is_some() {
            return Err("[scarlet]A vote is already in progress.".into());
        }
        if args.is_empty() {
            use std::fmt::Write;
            let mut list = "[orange]Players to kick: \n".to_owned();
            for p in players.iter().filter(|p| p.id != actor.id && !p.admin) {
                let _ = writeln!(list, "[lightgray] {}[accent] (#{})", p.name, p.id);
            }
            return Err(list);
        }
        let Some((key, reason)) = args.split_once(' ').filter(|(_, r)| !r.trim().is_empty()) else {
            return Err("[orange]You need a valid reason to kick the player. Add a reason after the player name.".into());
        };
        let id = key
            .strip_prefix('#')
            .and_then(crate::engine::arc_number::index);
        let target = players
            .iter()
            .find(|p| match id {
                Some(id) => p.id == id,
                None => crate::engine::arc_text::same_name(&p.name, key),
            })
            .ok_or_else(|| format!("[scarlet]No player [orange]'{key}'[scarlet] found."))?;
        if target.uuid == actor.uuid {
            return Err("[scarlet]You can't vote to kick yourself.".into());
        }
        if target.admin {
            return Err("[scarlet]Did you really expect to be able to kick an admin?".into());
        }
        if target.team != actor.team {
            return Err("[scarlet]Only players on your team can be kicked.".into());
        }
        self.cooldowns.retain(|_, deadline| now < *deadline);
        if self.cooldowns.contains_key(&actor.uuid) {
            return Err("[scarlet]You must wait 5 minutes between votekicks.".into());
        }
        self.cooldowns.insert(actor.uuid.clone(), now + COOLDOWN);
        let mut round = Round {
            target: target.clone(),
            deadline: now + ROUND,
            ballots: HashMap::new(),
            score: 0,
        };
        let first = round.record(actor, 1, players.len());
        self.current = Some(round);
        Ok(vec![
            first,
            Notice::Announce(format!("[lightgray]Reason:[orange] {reason}[lightgray].")),
        ])
    }

    fn cast(&mut self, players: &[Voter], actor: &Voter, args: &str) -> Result {
        let Some(round) = &mut self.current else {
            return Err("[scarlet]Nobody is being voted on.".into());
        };
        let choice = args.to_ascii_lowercase();
        let sign = match choice.as_str() {
            "c" if actor.admin => {
                self.current = None;
                return Ok(vec![Notice::Announce(format!(
                    "[lightgray]Vote canceled by admin[orange] {}[lightgray].",
                    actor.name
                ))]);
            }
            "y" | "yes" => 1,
            "n" | "no" => -1,
            _ => 0,
        };
        if [&actor.uuid, &actor.ip]
            .iter()
            .any(|&key| round.ballots.get(key) == Some(&sign))
        {
            return Err(format!("[scarlet]You've already voted {choice}. Sit down."));
        }
        let target = players
            .iter()
            .find(|p| p.uuid == round.target.uuid)
            .unwrap_or(&round.target);
        if target.uuid == actor.uuid {
            return Err("[scarlet]You can't vote on your own trial.".into());
        }
        if target.team != actor.team {
            return Err("[scarlet]You can't vote for other teams.".into());
        }
        if sign == 0 {
            return Err("[scarlet]Vote either 'y' (yes) or 'n' (no).".into());
        }
        let mut events = vec![round.record(actor, sign, players.len())];
        if round.score >= threshold(players.len()) {
            events.extend(self.finish(players.len()));
        }
        Ok(events)
    }

    fn finish(&mut self, count: usize) -> Vec<Notice> {
        let Some(round) = self.current.take() else {
            return Vec::new();
        };
        let name = round.target.name;
        if round.score >= threshold(count) {
            vec![
                Notice::Announce(format!("[orange]Vote passed.[scarlet] {name}[orange] will be banned from the server for {} minutes.", KICK_DURATION.as_secs() / 60)),
                Notice::Kick(round.target.uuid),
            ]
        } else {
            vec![Notice::Announce(format!(
                "[lightgray]Vote failed. Not enough votes to kick[orange] {name}[lightgray]."
            ))]
        }
    }
}

impl Round {
    fn record(&mut self, voter: &Voter, sign: i32, count: usize) -> Notice {
        // A connection sharing either key changes the existing ballot.
        let previous = self
            .ballots
            .get(&voter.uuid)
            .or_else(|| self.ballots.get(&voter.ip))
            .copied()
            .unwrap_or_default();
        self.score += sign - previous;
        self.ballots.insert(voter.uuid.clone(), sign);
        self.ballots.insert(voter.ip.clone(), sign);
        Notice::Announce(format!("[lightgray]{}[lightgray] has voted on kicking[orange] {}[lightgray].[accent] ({}/{})\n[lightgray]Type[orange] /vote <y/n>[] to agree.",
            voter.name, self.target.name, self.score, threshold(count)))
    }
}

#[cfg(test)]
mod tests;

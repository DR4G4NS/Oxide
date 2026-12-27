//! Compile-time compatibility target. Must match `compat/current.toml`.

/// Both official revisions send and discover build 160. The revision is
/// local to the client and never appears in ConnectPacket or LAN replies.
pub const CURRENT_PROTOCOL_BUILD: i32 = 160;

/// Human-readable Mindustry release targeted by this tree.
pub const CURRENT_BUILD_NAME: &str = "160.9";

/// A world shares one set of simulation rules. The patch level cannot
/// be negotiated per session because both clients transmit build 160.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, clap::ValueEnum)]
pub enum SimulationVersion {
    #[default]
    #[value(name = "160.9")]
    Current,
    #[value(name = "160.5")]
    Previous,
}

impl SimulationVersion {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Current => CURRENT_BUILD_NAME,
            Self::Previous => "160.5",
        }
    }
}

/// Official git tag for the current target.
pub const CURRENT_SOURCE_TAG: &str = "v160.9";

/// `git rev-parse v160.9^{commit}`
pub const CURRENT_SOURCE_COMMIT: &str = "160c049424cf6f5e78b7876b3be70c1ae336b544";

/// SHA-256 of the official desktop JAR recorded in `compat/current.toml`.
pub const CURRENT_JAR_SHA256: &str =
    "6ba1e7d9464d212eba7b1aa1808a1812b9924c0be766faa4a54a2f1511fb31a1";

/// Official `SaveIO.getVersion()` writer for the current target (Save13).
pub const CURRENT_SAVE_VERSION: i32 = 13;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compile_time_target_matches_current_toml() {
        let (toml, previous) = include_str!("../compat/current.toml")
            .split_once("[previous]")
            .expect("pin the previous client separately from the current target");
        assert!(previous.starts_with("\nbuild = \"160.5\""));
        for build in [CURRENT_BUILD_NAME, "160.5"] {
            assert_eq!(
                build.split_once('.').unwrap().0.parse::<i32>().unwrap(),
                CURRENT_PROTOCOL_BUILD
            );
        }
        assert!(
            toml.contains(&format!("build = \"{CURRENT_BUILD_NAME}\"")),
            "compat/current.toml build must be {CURRENT_BUILD_NAME}"
        );
        assert!(toml.contains(&format!("source_tag = \"{CURRENT_SOURCE_TAG}\"")));
        assert!(toml.contains(&format!("source_commit = \"{CURRENT_SOURCE_COMMIT}\"")));
        assert!(toml.contains(&format!("jar_sha256 = \"{CURRENT_JAR_SHA256}\"")));
    }
}

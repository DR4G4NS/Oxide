//! Read built-in maps and sectors from an operator's local installation.
//! Entry names come from the vanilla content registry, never from a client
//! or checkpoint. No extracted copies or Java runtime are required.
use crate::{compat_target::SimulationVersion, game::campaign::Preset};
use std::{
    fs::File,
    io::{self, Error, ErrorKind, Read},
    path::{Path, PathBuf},
};
use zip::ZipArchive;

#[derive(Clone, Debug)]
pub struct CampaignArchive {
    path: PathBuf,
    version: SimulationVersion,
    pub(super) defaults: std::sync::Arc<[(String, String)]>,
}

fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidData, text.into())
}

fn read_entry(jar: &mut ZipArchive<File>, name: &str, limit: u64) -> io::Result<Vec<u8>> {
    let file = jar.by_name(name)?;
    if file.size() > limit {
        return Err(invalid(format!("oversized campaign entry {name}")));
    }
    let mut data = Vec::new();
    file.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(invalid(format!("oversized campaign entry {name}")));
    }
    Ok(data)
}

impl CampaignArchive {
    pub fn open(path: &Path, version: SimulationVersion) -> io::Result<Self> {
        let mut archive = Self {
            path: path.to_owned(),
            version,
            defaults: Default::default(),
        };
        let mut jar = archive.checked()?;
        let mut defaults = Vec::new();
        for &stem in super::map_catalog::BUILTIN {
            let name = format!("maps/default/{stem}.msav");
            if jar.index_for_name(&name).is_some() {
                let data = read_entry(&mut jar, &name, 16 * 1024 * 1024)?;
                let title = super::SaveIO::map_title(data.as_slice())?;
                defaults.push((stem.to_owned(), title));
            }
        }
        archive.defaults = defaults.into();
        Ok(archive)
    }

    fn checked(&self) -> io::Result<ZipArchive<File>> {
        let file = File::open(&self.path)?;
        if file.metadata()?.len() > 256 * 1024 * 1024 {
            return Err(invalid("oversized campaign archive"));
        }
        let mut jar = ZipArchive::new(file)?;
        let metadata = read_entry(&mut jar, "version.properties", 16 * 1024)?;
        let build = std::str::from_utf8(&metadata)
            .ok()
            .and_then(|s| s.lines().find_map(|line| line.strip_prefix("build=")));
        if build != Some(self.version.name()) {
            return Err(invalid(format!(
                "campaign maps require build {}",
                self.version.name()
            )));
        }
        Ok(jar)
    }

    pub(super) fn builtin(&self, key: &str) -> io::Result<Vec<u8>> {
        if !self.defaults.iter().any(|(stem, _)| stem == key) {
            return Err(invalid("unregistered multiplayer map"));
        }
        read_entry(
            &mut self.checked()?,
            &format!("maps/default/{key}.msav"),
            16 * 1024 * 1024,
        )
    }

    pub(crate) fn designs(&self) -> io::Result<super::base_parts::BaseParts> {
        super::base_parts::BaseParts::from_archive(self.checked()?)
    }

    pub(crate) fn read(&self, preset: &Preset) -> io::Result<Vec<u8>> {
        read_entry(
            &mut self.checked()?,
            &format!("maps/{}.msav", preset.map_path()),
            16 * 1024 * 1024,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    #[test]
    fn check_build_on_open_and_on_each_launch() {
        let dir = PathBuf::from(format!("target/campaign-archive-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("local.zip");
        let preset = crate::game::campaign::preset("serpulo-27").unwrap();
        assert_eq!(preset.map_path(), "serpulo/hidden/27");
        let write = |build: &str| {
            let mut jar = zip::ZipWriter::new(File::create(&path).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            jar.start_file("version.properties", options).unwrap();
            write!(jar, "number=8\r\nbuild={build}\r\n").unwrap();
            jar.start_file("maps/serpulo/hidden/27.msav", options)
                .unwrap();
            jar.write_all(&[1, 2, 3]).unwrap();
            jar.finish().unwrap();
        };
        write(SimulationVersion::Current.name());
        assert!(CampaignArchive::open(&path, SimulationVersion::Previous).is_err());
        let jar = CampaignArchive::open(&path, SimulationVersion::Current).unwrap();
        assert_eq!(jar.read(preset).unwrap(), vec![1, 2, 3]);
        assert!(jar
            .read(crate::game::campaign::preset("erekir-10").unwrap())
            .is_err());
        write(SimulationVersion::Previous.name());
        assert!(jar.read(preset).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}

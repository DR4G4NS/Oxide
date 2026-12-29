//! Fan out tracing events and command replies without file or socket IO
//! in a game update. One writer owns the log rotation and drains on exit.
use super::output;
use crate::state::{administration::OperatorSettings, timestamp::log_time};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread,
    time::SystemTime,
};
use tokio::sync::{broadcast, watch};

struct Files {
    directory: PathBuf,
    current: Option<File>,
}

impl Files {
    fn select(directory: &std::path::Path, limit: u64) -> io::Result<File> {
        fs::create_dir_all(directory)?;
        if !fs::symlink_metadata(directory)?.is_dir() {
            return Err(io::Error::other("invalid log directory"));
        }
        for index in 0..=u32::MAX {
            let path = directory.join(format!("log-{index}.txt"));
            let mut open = OpenOptions::new();
            open.append(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                open.mode(0o600);
            }
            match fs::symlink_metadata(&path) {
                Ok(metadata) if !metadata.is_file() => {
                    return Err(io::Error::other("invalid log file"))
                }
                Ok(metadata) if metadata.len() >= limit => continue,
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    open.create_new(true);
                }
                Err(e) => return Err(e),
            }
            return open.open(path);
        }
        Err(io::Error::other("no available log slot"))
    }

    fn append(&mut self, limit: u64, line: &str) -> io::Result<()> {
        if limit == 0 {
            return Err(io::Error::other("invalid log length"));
        }
        // A fresh search skips files *at* the limit. An open log still
        // receives one more entry at equality, and rotates on the next.
        if let Some(file) = &mut self.current {
            if file.metadata()?.len() > limit {
                writeln!(
                    file,
                    "[End of log file. Date: {}]",
                    log_time(SystemTime::now())
                )?;
                self.current = None;
            }
        }
        let file = match &mut self.current {
            Some(file) => file,
            slot => slot.insert(Self::select(&self.directory, limit)?),
        };
        writeln!(file, "{line}")
    }
}

type Entry = Option<(u64, Arc<str>)>;

#[derive(Clone)]
pub struct Mirror {
    settings: watch::Receiver<OperatorSettings>,
    queue: mpsc::SyncSender<Entry>,
    missed: Arc<AtomicU64>,
    pub(super) live: broadcast::Sender<Arc<str>>,
}

impl Mirror {
    fn record(&self, line: &str) {
        let limit = {
            let config = self.settings.borrow();
            config
                .logging
                .then_some(config.max_log_length.max(1) as u64)
        };
        if limit.is_none() && self.live.receiver_count() == 0 {
            return;
        }
        let line: Arc<str> = Arc::from(line.trim_end_matches(['\r', '\n']));
        if self.live.receiver_count() != 0 {
            let _ = self.live.send(line.clone());
        }
        if let Some(limit) = limit {
            if self.queue.try_send(Some((limit, line))).is_err() {
                self.missed.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

pub struct Event<'a> {
    mirror: &'a Mirror,
    bytes: Vec<u8>,
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Mirror {
    type Writer = Event<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        Event {
            mirror: self,
            bytes: Vec::new(),
        }
    }
}

impl Write for Event<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Event<'_> {
    fn drop(&mut self) {
        if !self.bytes.is_empty() {
            self.mirror.record(&String::from_utf8_lossy(&self.bytes));
        }
    }
}

pub struct Journal {
    pub mirror: Mirror,
    worker: Option<thread::JoinHandle<()>>,
}

impl Journal {
    pub fn start(
        settings: watch::Receiver<OperatorSettings>,
        directory: PathBuf,
    ) -> io::Result<Self> {
        let (queue, pending) = mpsc::sync_channel::<Entry>(2048);
        let mirror = Mirror {
            settings,
            queue,
            live: broadcast::channel(512).0,
            missed: Arc::default(),
        };
        let worker = thread::Builder::new()
            .name("oxide-logs".to_owned())
            .spawn(move || {
                let mut files = Files {
                    directory,
                    current: None,
                };
                let mut reported = false;
                while let Ok(Some((limit, line))) = pending.recv() {
                    match files.append(limit, &line) {
                        Ok(()) => reported = false,
                        Err(error) => {
                            files.current = None;
                            if !reported {
                                eprintln!("Could not append operator log: {error}");
                                reported = true;
                            }
                        }
                    }
                }
            })?;
        let console = mirror.clone();
        output::mirror_lines(Some(Arc::new(move |text| {
            console.record(&format!("[{}] [I] {text}", log_time(SystemTime::now())));
        })));
        Ok(Self {
            mirror,
            worker: Some(worker),
        })
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        output::mirror_lines(None);
        let _ = self.mirror.queue.send(None);
        if let Some(worker) = self.worker.take() {
            if worker.join().is_err() {
                eprintln!("Operator log writer failed");
            }
        }
        let missed = self.mirror.missed.load(Ordering::Relaxed);
        if missed != 0 {
            eprintln!("Operator log queue overflowed, {missed} entries omitted");
        }
    }
}

#[cfg(test)]
mod tests;

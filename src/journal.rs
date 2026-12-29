//! One writer per run. Each line is a BLAKE3 chain digest, a tab, a JSON
//! record and a newline. Hash the original bytes, independent of schema changes.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::{File, OpenOptions, TryLockError},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_RECORD: usize = 8 << 20;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record<E> {
    pub seq: usize,
    pub at_ms: u64,
    pub event: E,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// A concurrent fork can briefly inherit an open file description before
// exec closes it. Explicit unlock prevents a stale lock on the next open.
pub(crate) struct WriterLock(File);

impl WriterLock {
    pub(crate) fn acquire(file: File) -> Result<Self> {
        file.try_lock()?;
        Ok(Self(file))
    }
}

impl Drop for WriterLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub struct Journal<E> {
    file: WriterLock,
    records: Vec<Record<E>>,
    last: blake3::Hash,
    poisoned: bool,
}

fn chain(last: blake3::Hash, bytes: &[u8]) -> blake3::Hash {
    blake3::Hasher::new()
        .update(last.as_bytes())
        .update(bytes)
        .finalize()
}

struct History<E> {
    records: Vec<Record<E>>,
    last: blake3::Hash,
    committed: u64,
}

fn read_history<E: DeserializeOwned>(file: &File) -> Result<History<E>> {
    let mut history = History {
        records: vec![],
        last: blake3::hash(b"flash log v1"),
        committed: 0,
    };
    read_tail(file, &mut history)?;
    Ok(history)
}

fn read_tail<E: DeserializeOwned>(file: &File, history: &mut History<E>) -> Result<()> {
    let mut reader = BufReader::new(file);
    let mut line = vec![];
    loop {
        line.clear();
        let n = reader
            .by_ref()
            .take((MAX_RECORD + 67) as u64)
            .read_until(b'\n', &mut line)?;
        ensure!(n <= MAX_RECORD + 66, "journal record exceeds 8 MiB");
        if n == 0 || line.last() != Some(&b'\n') {
            break;
        }
        line.pop();
        let seq = history.records.len() + 1;
        ensure!(
            line.len() <= MAX_RECORD + 65 && line.get(64) == Some(&b'\t'),
            "malformed journal record {seq}"
        );
        let json = &line[65..];
        let hash = chain(history.last, json);
        ensure!(
            hash.to_hex().as_bytes() == &line[..64],
            "checksum mismatch in journal record {seq}"
        );
        let record: Record<E> =
            serde_json::from_slice(json).with_context(|| format!("decode journal record {seq}"))?;
        ensure!(record.seq == seq, "out-of-order journal record {seq}");
        history.records.push(record);
        history.last = hash;
        history.committed += n as u64;
    }
    Ok(())
}

/// An incremental reader keeps a verified prefix. Each refresh starts
/// immediately after its last complete record, including after a torn write.
pub struct Reader<E> {
    file: File,
    history: History<E>,
}

impl<E: DeserializeOwned> Reader<E> {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let history = read_history(&file)?;
        Ok(Self { file, history })
    }

    pub fn records(&self) -> &[Record<E>] {
        &self.history.records
    }

    /// True means a writer may still append records. Probe before reading
    /// the last bytes so a writer's final record cannot slip past the reader.
    pub fn refresh(&mut self) -> Result<bool> {
        let active = match self.file.try_lock_shared() {
            Ok(()) => {
                self.file.unlock()?;
                false
            }
            Err(TryLockError::WouldBlock) => true,
            Err(TryLockError::Error(err)) => return Err(err.into()),
        };
        let size = self.file.metadata()?.len();
        ensure!(
            size >= self.history.committed,
            "journal lost committed records"
        );
        if size > self.history.committed {
            self.file.seek(SeekFrom::Start(self.history.committed))?;
            read_tail(&self.file, &mut self.history)?;
        }
        Ok(active)
    }
}

impl<E: DeserializeOwned + Serialize> Journal<E> {
    /// Create a new file exclusively or open an existing one. A writer
    /// repairs only an incomplete last line, never a bad committed record.
    pub fn open(path: &Path, create: bool) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .append(true)
            .create_new(create)
            .mode(0o600)
            .open(path)?;
        let lock = WriterLock::acquire(file).context("run is already active")?;
        let file = &lock.0;
        let History {
            records,
            last,
            committed,
        } = read_history(file)?;
        if file.metadata()?.len() != committed {
            file.set_len(committed)?;
            file.sync_all()?;
        }
        if create && let Some(parent) = path.parent() {
            File::open(parent)?.sync_all()?;
        }
        Ok(Self {
            file: lock,
            records,
            last,
            poisoned: false,
        })
    }

    pub fn read(path: &Path) -> Result<Vec<Record<E>>> {
        Ok(read_history(&File::open(path)?)?.records)
    }

    pub fn records(&self) -> &[Record<E>] {
        &self.records
    }

    pub fn append(&mut self, event: E) -> Result<&Record<E>> {
        ensure!(!self.poisoned, "reopen journal after an I/O failure");
        let record = Record {
            seq: self.records.len() + 1,
            at_ms: now_ms(),
            event,
        };
        let json = serde_json::to_string(&record)?;
        ensure!(json.len() <= MAX_RECORD, "journal event exceeds 8 MiB");
        let hash = chain(self.last, json.as_bytes());
        let line = format!("{hash}\t{json}\n");
        self.poisoned = true;
        self.file.0.write_all(line.as_bytes())?;
        self.file.0.sync_data()?;
        self.poisoned = false;
        self.last = hash;
        self.records.push(record);
        Ok(self.records.last().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    type Log = Journal<String>;

    #[test]
    fn follow_reads_each_complete_record_once_and_detects_writer_exit() -> Result<()> {
        let tmp = tempdir()?;
        let path = tmp.path().join("log");
        let mut log = Log::open(&path, true)?;
        log.append("first".into())?;
        let mut reader = Reader::<String>::open(&path)?;
        assert!(reader.refresh()?);
        assert!(reader.refresh()?);
        assert_eq!(reader.records().len(), 1);
        log.append("second".into())?;
        drop(log);
        File::options()
            .append(true)
            .open(&path)?
            .write_all(b"torn")?;
        assert!(!reader.refresh()?);
        assert_eq!(reader.records()[1].event, "second");
        let mut log = Log::open(&path, false)?;
        assert!(reader.refresh()?);
        log.append("after recovery".into())?;
        drop(log);
        assert!(!reader.refresh()?);
        assert_eq!(reader.records().len(), 3);
        assert_eq!(reader.records()[2].event, "after recovery");
        File::options()
            .append(true)
            .open(&path)?
            .write_all(b"damage\n")?;
        assert!(reader.refresh().is_err());
        Ok(())
    }

    #[test]
    fn closing_a_writer_releases_the_lock_even_with_a_duplicate_fd() -> Result<()> {
        let tmp = tempdir()?;
        let path = tmp.path().join("log");
        let log = Log::open(&path, true)?;
        let _duplicate = log.file.0.try_clone()?;
        drop(log);
        Log::open(&path, false)?;
        Ok(())
    }

    #[test]
    fn readers_ignore_a_torn_tail_and_one_writer_repairs_it() -> Result<()> {
        let tmp = tempdir()?;
        let path = tmp.path().join("history");
        let mut journal = Log::open(&path, true)?;
        assert!(Log::open(&path, false).is_err());
        journal.append("first\nline".into())?;
        assert_eq!(Log::read(&path)?[0].event, "first\nline");
        drop(journal);
        File::options()
            .append(true)
            .open(&path)?
            .write_all(b"torn \xe4")?;
        assert_eq!(Log::read(&path)?.len(), 1);
        assert!(fs::read(&path)?.ends_with(b"\xe4"));
        let mut journal = Log::open(&path, false)?;
        assert_eq!(journal.append("next".into())?.seq, 2);
        assert_eq!(Log::read(&path)?[1].event, "next");
        Ok(())
    }

    #[test]
    fn reject_damage_and_spliced_records_without_rewriting() -> Result<()> {
        let tmp = tempdir()?;
        let path = tmp.path().join("history");
        let mut log = Log::open(&path, true)?;
        log.append("one".into())?;
        log.append("two".into())?;
        drop(log);
        let original = fs::read_to_string(&path)?;
        let (_, tail) = original.split_once('\n').unwrap();
        for damaged in [
            original.replace("one", "two"),
            tail.to_owned(),
            format!("{original}{tail}"),
            format!("{original}bad\n"),
        ] {
            fs::write(&path, &damaged)?;
            assert!(Log::open(&path, false).is_err());
            assert_eq!(fs::read_to_string(&path)?, damaged);
        }
        Ok(())
    }
}

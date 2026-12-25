use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::Path;

use anyhow::{Context, bail};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use rusqlite::{Connection, OpenFlags};

use crate::db;

pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    tokio::task::spawn_blocking(work).await?
}

pub(super) fn has_saved(database: &Path) -> rusqlite::Result<bool> {
    db::connect(database)?.query_row("SELECT EXISTS (SELECT 1 FROM change)", [], |row| row.get(0))
}

pub(super) fn vacuum_into(database: &Path, to: &Path) -> anyhow::Result<()> {
    let partial = to.with_extension("partial");
    remove(&partial)?;
    let name = partial.to_str().context("the data folder is not UTF-8")?;
    db::connect(database)?
        .execute("VACUUM INTO ?1", [name])
        .with_context(|| format!("copy {}", database.display()))?;
    settle(&partial, to)
}

// A file gets its name only when all of it is on disk.
pub(super) fn settle(partial: &Path, to: &Path) -> anyhow::Result<()> {
    File::open(partial)?.sync_all()?;
    std::fs::rename(partial, to).with_context(|| format!("write {}", to.display()))?;
    if let Some(folder) = to.parent() {
        File::open(folder)?.sync_all()?;
    }
    Ok(())
}

pub(crate) fn remove(path: &Path) -> anyhow::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("remove {}", path.display()))
        }
        _ => Ok(()),
    }
}

pub(super) fn pack(from: &Path, to: &Path) -> anyhow::Result<()> {
    let mut packed = GzEncoder::new(BufWriter::new(File::create(to)?), Compression::fast());
    std::io::copy(&mut File::open(from)?, &mut packed)?;
    packed.finish()?.flush()?;
    Ok(())
}

// Gzip ends with a checksum and a length, so a copy that was cut short does not unpack.
pub(super) fn unpack(from: &Path, to: &Path) -> anyhow::Result<()> {
    let mut packed = GzDecoder::new(BufReader::new(File::open(from)?));
    let mut file = File::create(to)?;
    std::io::copy(&mut packed, &mut file)?;
    file.sync_all()?;
    Ok(())
}

pub(super) fn checked_line_count(path: &Path) -> anyhow::Result<i64> {
    let copy = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let found: String = copy.query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))?;
    if found != "ok" {
        bail!("it is damaged: {found}");
    }
    Ok(copy.query_row("SELECT count(*) FROM line", [], |row| row.get(0))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_packed_comes_out_the_same_and_a_cut_copy_does_not() {
        let folder = tempfile::tempdir().unwrap();
        let [plain, packed, out] = ["a", "b", "c"].map(|name| folder.path().join(name));
        let text = "kept ".repeat(10_000);
        std::fs::write(&plain, &text).unwrap();
        pack(&plain, &packed).unwrap();
        unpack(&packed, &out).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), text);
        let whole = std::fs::read(&packed).unwrap();
        std::fs::write(&packed, &whole[..whole.len() - 4]).unwrap();
        assert!(unpack(&packed, &out).is_err());
    }
}

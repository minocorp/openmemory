use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use futures_util::TryStreamExt;
use object_store::aws::{AmazonS3Builder, AmazonS3ConfigKey};
use object_store::local::LocalFileSystem;
use object_store::prefix::PrefixStore;
use object_store::{
    ClientOptions, ObjectStore, ObjectStoreExt, PutPayload, RetryConfig, WriteMultipart,
};

use crate::config::Config;
use crate::copies::{FOLDER, day_of, days_here, expired, files};
use crate::{db, disk};

pub(super) const LATEST: &str = "latest.db.gz";
pub(super) const PACKED: &str = ".db.gz";
const IDENTITY: &str = "owner";
const PART: usize = 8 << 20;

#[derive(Debug)]
pub(crate) struct Place {
    pub(super) name: String,
    kind: Kind,
}

#[derive(Debug)]
enum Kind {
    Folder(PathBuf),
    Bucket(Arc<dyn ObjectStore>),
}

#[derive(Debug)]
pub(super) struct Kept {
    pub(super) name: String,
    pub(super) seconds: i64,
}

impl Place {
    pub(crate) fn configured(config: &Config) -> anyhow::Result<Option<Self>> {
        let Some(name) = config.setting("OPENMEMORY_COPIES") else {
            return Ok(None);
        };
        let kind = match name.strip_prefix("s3://") {
            Some(address) => Kind::Bucket(bucket(config, address)?),
            None if Path::new(&name).is_absolute() => Kind::Folder(PathBuf::from(&name)),
            None => {
                bail!("OPENMEMORY_COPIES must be the full path of a folder or s3://bucket/prefix")
            }
        };
        Ok(Some(Self { name, kind }))
    }

    fn store(&self) -> anyhow::Result<Arc<dyn ObjectStore>> {
        match &self.kind {
            Kind::Bucket(store) => Ok(Arc::clone(store)),
            Kind::Folder(folder) => {
                // Only the last step is made: a drive that is not there must not be filled in.
                if !folder.is_dir() {
                    std::fs::create_dir(folder)
                        .with_context(|| format!("create {}", folder.display()))?;
                }
                sweep(folder)?;
                let store = LocalFileSystem::new_with_prefix(folder)?.with_fsync(true);
                Ok(Arc::new(store))
            }
        }
    }

    pub(super) async fn list(&self) -> anyhow::Result<Vec<Kept>> {
        let found = self.store()?.list_with_delimiter(None).await?;
        Ok(found
            .objects
            .into_iter()
            .filter_map(|object| {
                Some(Kept {
                    name: object.location.filename()?.to_owned(),
                    seconds: object.last_modified.timestamp(),
                })
            })
            .collect())
    }

    pub(super) async fn fetch(&self, name: &str, to: &Path) -> anyhow::Result<()> {
        let mut parts = self.store()?.get(&name.into()).await?.into_stream();
        let mut file = File::create(to)?;
        while let Some(part) = parts.try_next().await? {
            file.write_all(&part)?;
        }
        Ok(())
    }

    // Both places hold the same days, and `latest` is the memory as it is now.
    pub(super) async fn send(&self, data: &Path, database: &Path) -> anyhow::Result<()> {
        if !files::has_saved(database)? {
            return Ok(());
        }
        let store = self.store()?;
        self.claim(&*store, database).await?;
        let kept = self.list().await?;
        for old in &kept {
            if day_of(&old.name, PACKED).is_some_and(expired) {
                store.delete(&old.name.as_str().into()).await?;
            }
        }
        let folder = data.join(FOLDER);
        for (day, path) in days_here(data) {
            let name = format!("{day}{PACKED}");
            if !expired(day) && !kept.iter().any(|kept| kept.name == name) {
                put_packed(&*store, &folder, path, &name).await?;
            }
        }
        let now = folder.join("latest.db");
        let (from, to) = (database.to_owned(), now.clone());
        files::blocking(move || files::vacuum_into(&from, &to)).await?;
        let sent = put_packed(&*store, &folder, now.clone(), LATEST).await;
        disk::remove(&now)?;
        sent
    }

    // From now on only this memory sends here: the machine it was brought back from must not.
    pub(super) async fn take_over(&self, identity: &str) -> anyhow::Result<()> {
        let store = self.store()?;
        store
            .put(&IDENTITY.into(), identity.to_owned().into())
            .await
            .with_context(|| format!("write to {}", self.name))?;
        Ok(())
    }

    // A new, empty machine pointed at the same place must not write over what it could restore.
    async fn claim(&self, store: &dyn ObjectStore, database: &Path) -> anyhow::Result<()> {
        let ours: String =
            db::connect(database)?.query_row("SELECT id FROM identity", [], |row| row.get(0))?;
        match store.get(&IDENTITY.into()).await {
            Ok(found) => {
                if found.bytes().await? != ours.as_bytes() {
                    bail!(
                        "{} holds the copies of another memory: run `openmemory restore` to bring \
                         that one here, or name an empty place",
                        self.name
                    );
                }
            }
            Err(object_store::Error::NotFound { .. }) => {
                store.put(&IDENTITY.into(), ours.into()).await?;
            }
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }
}

fn bucket(config: &Config, address: &str) -> anyhow::Result<Arc<dyn ObjectStore>> {
    let (bucket, prefix) = address.split_once('/').unwrap_or((address, ""));
    let client = ClientOptions::new().with_timeout(Duration::from_secs(120));
    let retry = RetryConfig {
        max_retries: 2,
        retry_timeout: Duration::from_secs(10),
        ..RetryConfig::default()
    };
    let mut builder = AmazonS3Builder::new()
        .with_client_options(client)
        .with_retry(retry)
        .with_bucket_name(bucket);
    for (name, value) in config.settings_starting("AWS_") {
        if let Ok(key) = name.to_ascii_lowercase().parse::<AmazonS3ConfigKey>() {
            builder = builder.with_config(key, value);
        }
    }
    let store = builder
        .build()
        .with_context(|| format!("set up s3://{address}"))?;
    Ok(Arc::new(PrefixStore::new(store, prefix)))
}

// What a killed process left half written would otherwise stay for ever.
fn sweep(folder: &Path) -> anyhow::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let staged = name.to_str().and_then(|name| name.split_once(".gz#"));
        if staged.is_some() {
            disk::remove(&entry.path())?;
        }
    }
    Ok(())
}

async fn put_packed(
    store: &dyn ObjectStore,
    folder: &Path,
    from: PathBuf,
    name: &str,
) -> anyhow::Result<()> {
    let packed = folder.join(format!("{name}.partial"));
    let to = packed.clone();
    files::blocking(move || files::pack(&from, &to)).await?;
    let sent = put(store, &packed, name).await;
    disk::remove(&packed)?;
    sent
}

// Either all of the file arrives under the name or what was there stays.
async fn put(store: &dyn ObjectStore, from: &Path, name: &str) -> anyhow::Result<()> {
    let mut file = File::open(from)?;
    let name = name.into();
    let first = part(&mut file)?;
    if first.len() < PART {
        store.put(&name, PutPayload::from(first)).await?;
        return Ok(());
    }
    let mut upload = WriteMultipart::new_with_chunk_size(store.put_multipart(&name).await?, PART);
    let mut next = first;
    while !next.is_empty() {
        if let Err(error) = upload.wait_for_capacity(2).await {
            upload.abort().await?;
            return Err(error.into());
        }
        upload.write(&next);
        next = part(&mut file)?;
    }
    upload.finish().await?;
    Ok(())
}

fn part(file: &mut File) -> std::io::Result<Vec<u8>> {
    let mut part = Vec::new();
    file.take(PART as u64).read_to_end(&mut part)?;
    Ok(part)
}

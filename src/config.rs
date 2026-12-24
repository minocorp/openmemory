use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use url::{Host, Url};

use crate::access::limits::Proxy;

pub(crate) const FILE: &str = "openmemory.env";
pub(crate) const LISTEN: &str = "127.0.0.1:6366";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("no home folder: set OPENMEMORY_DATA to a folder")]
    NoHome,
    #[error("OPENMEMORY_LISTEN must be an address and a port, like 127.0.0.1:6366")]
    Listen,
    #[error(
        "OPENMEMORY_PUBLIC_URL must be an https address, or http for localhost, without a path"
    )]
    PublicUrl,
    #[error("OPENMEMORY_TRUSTED_PROXIES must be addresses or ranges, like 172.16.0.0/12")]
    TrustedProxies,
}

#[derive(Clone)]
pub struct Config {
    pub(crate) data: PathBuf,
    pub(crate) listen: SocketAddr,
    pub(crate) public_url: PublicUrl,
    pub(crate) trusted_proxies: Vec<Proxy>,
    file: HashMap<String, String>,
}

impl Config {
    pub fn load() -> Result<Self, ConfigError> {
        let data = match std::env::var_os("OPENMEMORY_DATA") {
            Some(data) => PathBuf::from(data),
            None => std::env::home_dir()
                .ok_or(ConfigError::NoHome)?
                .join(".openmemory"),
        };
        Self::in_folder(&data)
    }

    pub fn in_folder(data: &Path) -> Result<Self, ConfigError> {
        let file = std::fs::read_to_string(data.join(FILE))
            .map_or_else(|_| HashMap::new(), |text| read(&text));
        let listen: SocketAddr = setting(&file, "OPENMEMORY_LISTEN")
            .unwrap_or_else(|| LISTEN.to_owned())
            .parse()
            .map_err(|_| ConfigError::Listen)?;
        let public_url = setting(&file, "OPENMEMORY_PUBLIC_URL")
            .unwrap_or_else(|| format!("http://localhost:{}", listen.port()));
        let trusted_proxies = setting(&file, "OPENMEMORY_TRUSTED_PROXIES")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(Proxy::parse)
            .collect::<Option<_>>()
            .ok_or(ConfigError::TrustedProxies)?;
        Ok(Self {
            data: data.to_owned(),
            listen,
            public_url: PublicUrl::parse(&public_url).ok_or(ConfigError::PublicUrl)?,
            trusted_proxies,
            file,
        })
    }

    pub(crate) fn setting(&self, name: &str) -> Option<String> {
        setting(&self.file, name)
    }

    pub(crate) fn settings_starting(&self, prefix: &str) -> HashMap<String, String> {
        let mut found = self.file.clone();
        found.extend(std::env::vars_os().filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?))
        }));
        found.retain(|name, value| name.starts_with(prefix) && !value.is_empty());
        found
    }

    pub(crate) fn database(&self) -> PathBuf {
        self.data.join("memory.db")
    }
}

impl std::fmt::Debug for Config {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Config")
            .field("data", &self.data)
            .field("listen", &self.listen)
            .field("public_url", &self.public_url)
            .finish_non_exhaustive()
    }
}

fn setting(file: &HashMap<String, String>, name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .or_else(|| file.get(name).cloned())
        .filter(|value| !value.is_empty())
}

fn read(text: &str) -> HashMap<String, String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| {
            let value = value.trim().trim_matches(['"', '\'']);
            (name.trim().to_owned(), value.to_owned())
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PublicUrl {
    origin: String,
    host: String,
    local: bool,
}

impl PublicUrl {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let url = Url::parse(text).ok()?;
        let local = is_loopback(&url);
        let bare = url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none();
        let safe = url.scheme() == "https" || (url.scheme() == "http" && local);
        (bare && safe).then(|| Self {
            origin: url.as_str().trim_end_matches('/').to_owned(),
            host: url.host_str().unwrap_or_default().to_owned(),
            local,
        })
    }

    pub(crate) fn origin(&self) -> &str {
        &self.origin
    }

    pub(crate) fn host(&self) -> &str {
        &self.host
    }

    pub(crate) fn is_https(&self) -> bool {
        self.origin.starts_with("https:")
    }

    // Only this machine can reach it.
    pub(crate) fn is_local(&self) -> bool {
        self.local
    }

    pub(crate) fn join(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }
}

pub(crate) fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(domain)) => domain == "localhost",
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_public_address_is_an_origin_over_https_or_this_machine() {
        assert!(PublicUrl::parse("https://memory.example.com").is_some());
        assert!(PublicUrl::parse("http://localhost:6366").is_some_and(|url| url.is_local()));
        for wrong in [
            "http://memory.example.com",
            "https://memory.example.com/path",
            "https://user@memory.example.com",
            "memory.example.com",
        ] {
            assert_eq!(PublicUrl::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_settings_file_is_names_and_values() {
        let read = read("# where copies go\nOPENMEMORY_COPIES = s3://bucket/memory\n\nX=\"a=b\"\n");
        assert_eq!(read["OPENMEMORY_COPIES"], "s3://bucket/memory");
        assert_eq!(read["X"], "a=b");
    }
}

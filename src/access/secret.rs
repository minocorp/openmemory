use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

#[derive(Clone)]
pub(crate) struct Secret(String);

impl Secret {
    pub(crate) fn new() -> Self {
        Self(URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>()))
    }

    pub(crate) fn given(text: &str) -> Self {
        Self(text.to_owned())
    }

    // Without the key, whoever once saw a refresh token could work out all that follow it.
    pub(crate) fn successor(&self, key: &str) -> Self {
        let digest = Sha256::new()
            .chain_update("openmemory refresh")
            .chain_update(key)
            .chain_update(&self.0)
            .finalize();
        Self(URL_SAFE_NO_PAD.encode(digest))
    }

    pub(crate) fn hash(&self) -> String {
        URL_SAFE_NO_PAD.encode(Sha256::digest(self.0.as_bytes()))
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("[redacted]")
    }
}

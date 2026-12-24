pub(crate) mod browsers;
pub(crate) mod connections;
pub(crate) mod people;
pub(crate) mod secret;

pub(crate) fn remove_expired(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    browsers::remove_expired(db)
}

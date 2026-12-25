mod common;

use common::{Memory, Outcome};
use jiff::tz::TimeZone;
use openmemory::{App, Config};

#[tokio::test]
async fn a_server_that_runs_in_utc_says_so() -> Outcome {
    let memory = Memory::new()?;
    memory.mino.told("Acme", "fee", "1").await?;
    let here = TimeZone::system().to_offset(jiff::Timestamp::now());
    let unset = std::env::var_os("TZ").is_none() && here.seconds() == 0;
    assert_eq!(memory.mino.get("/").await?.says("data-utc"), unset);
    assert!(!memory.another("dana")?.get("/").await?.says("data-utc"));

    std::fs::write(memory.folder.path().join("openmemory.env"), "TZ=UTC\n")?;
    let chosen = App::open(Config::in_folder(memory.folder.path())?)?;
    assert!(!memory.on(&chosen).get("/").await?.says("data-utc"));
    Ok(())
}

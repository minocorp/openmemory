use openmemory_api::LintReport;
use reqwest::Method;

use crate::cli::LintArgs;
use crate::context::Context;
use crate::render;

pub(super) async fn run(args: &LintArgs, context: &Context) -> anyhow::Result<()> {
    let client = context.client().await?;
    let mut query: Vec<(&str, &str)> = Vec::new();
    if let Some(since) = args.since.as_deref() {
        query.push(("since", since));
    }
    if let Some(folder) = args.folder.as_deref() {
        query.push(("folder", folder));
    }
    let report: LintReport = client
        .json(|| client.builder(Method::GET, "/api/lint").query(&query))
        .await?;
    if context.output.is_json() {
        return context.output.json(&report);
    }
    print!("{}", render::lint(&report, context.output));
    Ok(())
}

use rmcp::ErrorData;
use rmcp::model::{
    GetPromptRequestParams, GetPromptResponse, GetPromptResult, ListPromptsResult, Prompt,
    PromptArgument, PromptMessage, Role,
};

const DREAM_PROMPT_NAME: &str = "dream";

pub(super) fn list() -> ListPromptsResult {
    let prompt = Prompt::new(
        DREAM_PROMPT_NAME,
        Some(
            "Consolidate recent memory changes: sync current truth with timeline entries, digest uncited files, fix broken links and update `start`.",
        ),
        Some(vec![
            PromptArgument::new("folder")
                .with_description("Optional folder path to limit consolidation to.")
                .with_required(false),
            PromptArgument::new("since")
                .with_description("Optional ISO date (YYYY-MM-DD); defaults to the last dream.")
                .with_required(false),
        ]),
    );
    ListPromptsResult::with_all_items(vec![prompt])
}

pub(super) fn get(request: &GetPromptRequestParams) -> Result<GetPromptResponse, ErrorData> {
    if request.name != DREAM_PROMPT_NAME {
        return Err(ErrorData::invalid_params("unknown prompt", None));
    }
    let folder = argument(request, "folder");
    let since = argument(request, "since");
    let mut lint_args = Vec::new();
    if let Some(folder) = folder {
        lint_args.push(format!("`folder`: `{folder}`"));
    }
    if let Some(since) = since {
        lint_args.push(format!("`since`: `{since}`"));
    }
    let lint_call = if lint_args.is_empty() {
        "`lint` with `{}`".to_owned()
    } else {
        format!("`lint` with {}", lint_args.join(", "))
    };
    let text = format!(
        "Run a memory consolidation pass (dream) on this notebook:\n\
         \n\
         1. Orient: read `start` and call {lint_call}. Do not scan every page.\n\
         2. Gather: read only the pages and files flagged in `stale_bodies`, `uncited_files`, `broken_links`, `orphan_pages` and `unindexed_folders`.\n\
         3. Consolidate: pass `task: \"dream YYYY-MM-DD\"` (using today's ISO date) on every `write` or `move` so all edits form one revertible change group.\n\
            - Safe to apply directly: promote already-recorded timeline facts into current truth and frontmatter fields, create or update pages from uncited files with citations, add missing `[[links]]`, and update `start`'s folder map.\n\
            - Never apply silently: contradictions between pages or sources, page deletions, or unsupported changes. Flag those for the owner instead.\n\
            - Never alter existing `## Timeline` lines.\n\
         4. Report: list the change group number (so the owner can revert everything at once), summarize what changed, and list any contradictions or questions that need a human decision."
    );
    Ok(GetPromptResponse::from(
        GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)]).with_description(
            "Consolidate recent memory changes using `lint` and a single revertible `dream` change group.",
        ),
    ))
}

fn argument<'a>(request: &'a GetPromptRequestParams, key: &str) -> Option<&'a str> {
    request
        .arguments
        .as_ref()
        .and_then(|args| args.get(key))
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
}

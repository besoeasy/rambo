//! Built-in agent tools: coding, git, and Linux system inspection.

use rambo_agent::Tool;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub mod bash;
pub mod filelock;
pub mod edit_match;
pub mod fs_tools;
pub mod git;
pub mod lsp_tool;
pub mod repo_map;
pub mod system;
pub mod todo;
pub mod util;
pub mod web;

pub fn coding_tools() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(fs_tools::ReadTool),
        Arc::new(fs_tools::WriteTool),
        Arc::new(fs_tools::EditTool),
        Arc::new(bash::BashTool),
        Arc::new(fs_tools::GrepTool),
        Arc::new(fs_tools::GlobTool),
        Arc::new(fs_tools::LsTool),
    ]
}

pub fn git_tools() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(git::GitStatusTool),
        Arc::new(git::GitDiffTool),
        Arc::new(git::GitLogTool),
    ]
}

pub fn system_tools() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(system::SystemInfoTool),
        Arc::new(system::ProcessesTool),
        Arc::new(system::JournalTool),
        Arc::new(system::ServicesTool),
        Arc::new(system::NetworkTool),
        Arc::new(system::ListToolsTool),
        Arc::new(system::InstallTool),
        Arc::new(todo::TodoWriteTool),
        Arc::new(todo::TodoReadTool),
        Arc::new(lsp_tool::LspDiagnosticsTool),
        Arc::new(lsp_tool::LspDefinitionTool),
        Arc::new(lsp_tool::LspReferencesTool),
        Arc::new(lsp_tool::LspHoverTool),
        Arc::new(lsp_tool::LspSymbolsTool),
        Arc::new(repo_map::RepoMapTool),
    ]
}

pub fn web_tools() -> Vec<Arc<dyn Tool>> {
    vec![Arc::new(web::WebFetchTool), Arc::new(web::WebSearchTool)]
}

pub fn default_tools() -> Vec<Arc<dyn Tool>> {
    let mut v = coding_tools();
    v.extend(git_tools());
    v.extend(system_tools());
    v.extend(web_tools());
    v
}

pub fn resolve(cwd: &Path, p: &str) -> PathBuf {
    let path = Path::new(p);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    }
}

#[cfg(test)]
mod tests;

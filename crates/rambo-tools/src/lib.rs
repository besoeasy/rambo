//! Built-in agent tools: coding, git, and Linux system inspection.

use rambo_agent::Tool;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub mod bash;
pub mod code_mode;
pub mod filelock;
pub mod patch;
pub mod question;
pub mod edit_match;
pub mod fs_tools;
pub mod git;
pub mod lsp_tool;
pub mod repo_map;
pub mod screenshot;
pub mod system;
pub mod task;
pub mod terminal;
pub mod todo;
pub mod util;
pub mod web;

pub fn coding_tools() -> Vec<Arc<dyn Tool>> {
    coding_tools_with_terminal(Arc::new(terminal::TerminalManager::new()))
}

pub fn coding_tools_with_terminal(manager: Arc<terminal::TerminalManager>) -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(fs_tools::ReadTool),
        Arc::new(fs_tools::WriteTool),
        Arc::new(fs_tools::EditTool),
        Arc::new(patch::PatchTool),
        Arc::new(bash::BashTool),
        Arc::new(terminal::TerminalTool::with_manager(manager)),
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
        Arc::new(git::GitShowTool),
        Arc::new(git::GitBlameTool),
        Arc::new(git::GitCommitTool),
        Arc::new(git::GitBranchTool),
        Arc::new(git::GitFetchTool),
        Arc::new(git::GitPullTool),
        Arc::new(git::GitPushTool),
        Arc::new(git::GitStashTool),
        Arc::new(git::GitRestoreTool),
        Arc::new(git::GitWorktreeListTool),
        Arc::new(git::GitWorktreeCreateTool),
        Arc::new(git::GitWorktreeRemoveTool),
        Arc::new(git::PrCreateTool),
        Arc::new(git::PrReviewTool),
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
        Arc::new(screenshot::ScreenshotTool),
        Arc::new(todo::TodoWriteTool),
        Arc::new(todo::TodoReadTool),
        Arc::new(question::QuestionTool),
        Arc::new(lsp_tool::LspDiagnosticsTool),
        Arc::new(lsp_tool::LspDefinitionTool),
        Arc::new(lsp_tool::LspReferencesTool),
        Arc::new(lsp_tool::LspHoverTool),
        Arc::new(lsp_tool::LspSymbolsTool),
        Arc::new(lsp_tool::LspRenameTool),
        Arc::new(lsp_tool::LspCodeActionsTool),
        Arc::new(lsp_tool::LspCallHierarchyTool),
        Arc::new(lsp_tool::LspWorkspaceDiagnosticsTool),
        Arc::new(repo_map::RepoMapTool),
    ]
}

pub fn web_tools() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(web::WebFetchTool),
        Arc::new(web::WebDownloadTool),
        Arc::new(web::HttpRequestTool),
        Arc::new(web::WebSearchTool),
    ]
}

pub fn default_tools() -> Vec<Arc<dyn Tool>> {
    default_tools_with_terminal(Arc::new(terminal::TerminalManager::new()))
}

pub fn default_tools_with_terminal(manager: Arc<terminal::TerminalManager>) -> Vec<Arc<dyn Tool>> {
    let mut v = coding_tools_with_terminal(manager);
    v.extend(git_tools());
    v.extend(system_tools());
    v.extend(web_tools());
    let base = v.clone();
    v.push(Arc::new(code_mode::ExecuteTool::new(base)));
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

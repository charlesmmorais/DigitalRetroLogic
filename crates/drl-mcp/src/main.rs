//! Runs the DigitalRetroLogic MCP server over stdio.
//!
//! ```text
//! drl-mcp [--project NAME|DIR] [--projects-dir DIR]
//! ```
//!
//! `--project` (or the `DRL_PROJECT` variable) sets the project used when a
//! tool call names none. Projects live in the same folder the app uses.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "drl-mcp - MCP server for DigitalRetroLogic (stdio)

USAGE:
  drl-mcp [--project NAME|DIR] [--projects-dir DIR]

  --project       Project used when a tool call names none (also: DRL_PROJECT)
  --projects-dir  Folder holding the projects (default: the app's folder)
";

#[tokio::main]
async fn main() -> ExitCode {
    // Logs go to stderr: on stdio, stdout carries MCP messages only.
    flymcprust::logging::init();

    let mut project = std::env::var("DRL_PROJECT").ok().filter(|p| !p.is_empty());
    let mut projects_dir = drl_format::project::default_projects_dir();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--project" => project = args.next(),
            "--projects-dir" => match args.next() {
                Some(d) => projects_dir = PathBuf::from(d),
                None => {
                    eprintln!("--projects-dir needs a folder");
                    return ExitCode::FAILURE;
                }
            },
            "-h" | "--help" => {
                eprint!("{HELP}");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown argument `{other}`\n\n{HELP}");
                return ExitCode::FAILURE;
            }
        }
    }

    let ws = drl_mcp::Workspace::new(projects_dir, project.as_deref());
    let server = match drl_mcp::server(ws) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("invalid server configuration: {e:?}");
            return ExitCode::FAILURE;
        }
    };
    match server.serve_stdio().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("server stopped with an error: {e}");
            ExitCode::FAILURE
        }
    }
}

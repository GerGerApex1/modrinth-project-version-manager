mod api;
mod auth;
mod cli;
mod interactive;
mod models;

use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;
use console::style;

use crate::cli::{AuthCommands, Cli, Commands, VersionCommands};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            if interactive::is_prompt_canceled(&err) || interactive::is_prompt_interrupted(&err) {
                eprintln!("\n{}", style("Operation canceled.").dim());
                return ExitCode::from(130);
            }
            eprintln!("{} {err:#}", style("Error:").red().bold());
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        None => interactive::run_interactive_root(),
        Some(Commands::Auth { command }) => match command {
            None => interactive::run_auth_menu(),
            Some(AuthCommands::Login { token }) => {
                let _ = auth::login(token)?;
                Ok(())
            }
            Some(AuthCommands::Status) => auth::status(),
            Some(AuthCommands::Logout { yes }) => {
                let _ = auth::logout(yes)?;
                Ok(())
            }
        },
        Some(Commands::Versions { command }) => match command {
            None => interactive::run_interactive_root(),
            Some(VersionCommands::List {
                project,
                version_type,
                loader,
                game_version,
            }) => {
                let client = interactive::build_client_optional_auth()?;
                interactive::handle_versions_list(
                    &client,
                    project,
                    version_type,
                    loader,
                    game_version,
                )
            }
            Some(VersionCommands::Update {
                version_id,
                project,
                name,
                version_number,
                version_type,
                featured,
                yes,
            }) => {
                let (client, _) = interactive::build_authenticated_client()?;
                interactive::handle_versions_update(
                    &client,
                    version_id,
                    project,
                    name,
                    version_number,
                    version_type,
                    featured,
                    yes,
                )
            }
            Some(VersionCommands::Delete {
                version_ids,
                project,
                yes,
            }) => {
                let (client, _) = interactive::build_authenticated_client()?;
                interactive::handle_versions_delete(&client, project, version_ids, yes)
            }
            Some(VersionCommands::Prune {
                project,
                keep,
                version_types,
                dry_run,
                yes,
            }) => {
                let client = if dry_run {
                    interactive::build_client_optional_auth()?
                } else {
                    interactive::build_authenticated_client()?.0
                };
                interactive::handle_versions_prune(
                    &client,
                    project,
                    keep,
                    version_types,
                    dry_run,
                    yes,
                )
            }
        },
    }
}

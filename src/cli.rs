use clap::{Parser, Subcommand};

use crate::models::VersionType;

#[derive(Debug, Parser)]
#[command(
    name = "mr-cli",
    version,
    about = "Lightweight, fast, interactive CLI for managing and deleting Modrinth project versions",
    long_about = "Manage, inspect, edit, prune, and delete Modrinth project versions via Modrinth API v2.\n\n\
                  Run `mr-cli` with no arguments to launch the full interactive terminal UI,\n\
                  or pass subcommands and flags for direct scripting and automation."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Authenticate with Modrinth Personal Access Tokens (`mrp_...`)
    Auth {
        #[command(subcommand)]
        command: Option<AuthCommands>,
    },
    /// List, inspect, update, delete, and prune project versions
    Versions {
        #[command(subcommand)]
        command: Option<VersionCommands>,
    },
}

#[derive(Debug, Subcommand)]
pub enum AuthCommands {
    /// Log in and store a Modrinth Personal Access Token (`mrp_...`)
    Login {
        /// Personal Access Token (`mrp_...`); prompts with masked input if omitted
        #[arg(short, long, value_name = "PAT")]
        token: Option<String>,
    },
    /// Display the currently authenticated Modrinth user and token validity
    Status,
    /// Remove the locally stored Modrinth credentials file
    Logout {
        /// Skip the interactive confirmation prompt
        #[arg(short, long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum VersionCommands {
    /// List versions of a Modrinth project with optional filters
    List {
        /// Project slug or ID (opens interactive project picker if omitted)
        #[arg(short, long, value_name = "SLUG_OR_ID")]
        project: Option<String>,

        /// Filter by release channel (`release`, `beta`, `alpha`)
        #[arg(short = 't', long = "type", value_enum, value_name = "TYPE")]
        version_type: Option<VersionType>,

        /// Filter by mod loader (e.g., `fabric`, `neoforge`, `forge`, `quilt`)
        #[arg(short, long, value_name = "LOADER")]
        loader: Option<String>,

        /// Filter by Minecraft / game version (e.g., `1.21.1`)
        #[arg(short = 'g', long = "game-version", value_name = "MC_VER")]
        game_version: Option<String>,
    },

    /// Update metadata on an existing project version
    Update {
        /// Target 8-character version ID (opens interactive version picker if omitted)
        #[arg(value_name = "VERSION_ID")]
        version_id: Option<String>,

        /// Project slug or ID used when picking a version interactively
        #[arg(short, long, value_name = "SLUG_OR_ID")]
        project: Option<String>,

        /// New version display name
        #[arg(long, value_name = "NAME")]
        name: Option<String>,

        /// New semantic/version number string (e.g., `1.2.1`)
        #[arg(long = "version-number", value_name = "VER")]
        version_number: Option<String>,

        /// New release channel (`release`, `beta`, `alpha`)
        #[arg(long = "version-type", value_enum, value_name = "TYPE")]
        version_type: Option<VersionType>,

        /// Set whether the version is featured (`true` or `false`)
        #[arg(long, value_name = "BOOL", num_args = 1)]
        featured: Option<bool>,

        /// Apply only the provided flags without prompting for omitted fields or confirmation
        #[arg(short, long)]
        yes: bool,
    },

    /// Delete one or more project versions permanently
    Delete {
        /// Version IDs to delete (opens checkbox multi-select picker if omitted)
        #[arg(value_name = "VERSION_ID")]
        version_ids: Vec<String>,

        /// Project slug or ID used when picking versions interactively
        #[arg(short, long, value_name = "SLUG_OR_ID")]
        project: Option<String>,

        /// Skip confirmation prompt and delete immediately
        #[arg(short, long)]
        yes: bool,
    },

    /// Prune older versions while keeping the N most recent matching versions
    Prune {
        /// Project slug or ID (opens interactive project picker if omitted)
        #[arg(short, long, value_name = "SLUG_OR_ID")]
        project: Option<String>,

        /// Number of most recent matching versions to keep
        #[arg(short, long, value_name = "N")]
        keep: Option<usize>,

        /// Target release types to prune (e.g., `--type alpha` or `--type alpha,beta`)
        #[arg(
            short = 't',
            long = "type",
            value_enum,
            value_delimiter = ',',
            value_name = "TYPE"
        )]
        version_types: Vec<VersionType>,

        /// Preview matched versions without deleting anything
        #[arg(long = "dry-run")]
        dry_run: bool,

        /// Skip confirmation prompt and delete matched versions immediately
        #[arg(short, long)]
        yes: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_no_args_into_interactive_root_mode() {
        let cli = Cli::try_parse_from(["mr-cli"]).expect("parse empty");
        assert!(cli.command.is_none());
    }

    #[test]
    fn parses_direct_prune_and_update_flags() {
        let cli = Cli::try_parse_from([
            "mr-cli",
            "versions",
            "prune",
            "--project",
            "my-mod",
            "--keep",
            "5",
            "--type",
            "alpha,beta",
            "--dry-run",
            "--yes",
        ])
        .expect("parse prune");

        match cli.command {
            Some(Commands::Versions {
                command:
                    Some(VersionCommands::Prune {
                        project,
                        keep,
                        version_types,
                        dry_run,
                        yes,
                    }),
            }) => {
                assert_eq!(project.as_deref(), Some("my-mod"));
                assert_eq!(keep, Some(5));
                assert_eq!(version_types, vec![VersionType::Alpha, VersionType::Beta]);
                assert!(dry_run);
                assert!(yes);
            }
            other => panic!("Unexpected command: {other:?}"),
        }

        let cli_update = Cli::try_parse_from([
            "mr-cli",
            "versions",
            "update",
            "AbCd1234",
            "--featured",
            "false",
            "--version-type",
            "release",
        ])
        .expect("parse update");

        match cli_update.command {
            Some(Commands::Versions {
                command:
                    Some(VersionCommands::Update {
                        version_id,
                        featured,
                        version_type,
                        ..
                    }),
            }) => {
                assert_eq!(version_id.as_deref(), Some("AbCd1234"));
                assert_eq!(featured, Some(false));
                assert_eq!(version_type, Some(VersionType::Release));
            }
            other => panic!("Unexpected command: {other:?}"),
        }
    }
}

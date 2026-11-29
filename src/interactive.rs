use std::fmt;
use std::io::IsTerminal;

use anyhow::{Context, Result, bail};
use console::style;
use inquire::error::InquireError;
use inquire::{Confirm, CustomType, MultiSelect, Select, Text};

use crate::api::ModrinthClient;
use crate::auth;
use crate::models::{
    Project, PrunePlan, UpdateVersionPayload, User, Version, VersionFilter, VersionType,
    format_bytes, plan_prune,
};

/// Returns `true` when an `anyhow::Error` wraps an `InquireError::OperationCanceled` (`Esc`).
pub fn is_prompt_canceled(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<InquireError>(),
            Some(InquireError::OperationCanceled)
        )
    })
}

/// Returns `true` when an `anyhow::Error` wraps `OperationInterrupted` (`Ctrl+C`).
pub fn is_prompt_interrupted(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<InquireError>(),
            Some(InquireError::OperationInterrupted)
        )
    })
}

#[derive(Clone)]
enum ProjectMenuChoice {
    OwnedProject(Project),
    ManualEntry,
    AuthMenu,
    Exit,
}

impl fmt::Display for ProjectMenuChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProjectMenuChoice::OwnedProject(p) => f.write_str(&p.menu_label()),
            ProjectMenuChoice::ManualEntry => {
                f.write_str("[+] Enter a project slug or ID manually...")
            }
            ProjectMenuChoice::AuthMenu => f.write_str("[*] Auth Status & Logout"),
            ProjectMenuChoice::Exit => f.write_str("[x] Exit"),
        }
    }
}

#[derive(Clone)]
enum ProjectAction {
    BrowseInspect,
    EditVersion,
    SelectDelete,
    PruneVersions,
    SwitchProject,
    AuthStatusLogout,
    Exit,
}

impl fmt::Display for ProjectAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProjectAction::BrowseInspect => f.write_str("Browse & Inspect Versions"),
            ProjectAction::EditVersion => f.write_str("Edit a Version"),
            ProjectAction::SelectDelete => f.write_str("Select & Delete Versions"),
            ProjectAction::PruneVersions => f.write_str("Prune Old Versions"),
            ProjectAction::SwitchProject => f.write_str("Switch Project"),
            ProjectAction::AuthStatusLogout => f.write_str("Auth Status & Logout"),
            ProjectAction::Exit => f.write_str("Exit"),
        }
    }
}

#[derive(Clone)]
struct VersionItem(Version);

impl fmt::Display for VersionItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.menu_label())
    }
}

#[derive(Clone)]
enum BrowseChoice {
    Inspect(Box<Version>),
    Back,
}

impl fmt::Display for BrowseChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BrowseChoice::Inspect(v) => f.write_str(&v.menu_label()),
            BrowseChoice::Back => f.write_str("<- Back to project menu"),
        }
    }
}

#[derive(Clone, Copy)]
enum PruneTypePreset {
    PreReleases,
    AlphaOnly,
    BetaOnly,
    ReleaseOnly,
    AllTypes,
    CustomMultiSelect,
}

impl fmt::Display for PruneTypePreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PruneTypePreset::PreReleases => f.write_str("Pre-releases ([alpha] & [beta])"),
            PruneTypePreset::AlphaOnly => f.write_str("Alpha versions only ([alpha])"),
            PruneTypePreset::BetaOnly => f.write_str("Beta versions only ([beta])"),
            PruneTypePreset::ReleaseOnly => f.write_str("Release versions only ([release])"),
            PruneTypePreset::AllTypes => {
                f.write_str("All release types ([release], [beta], [alpha])")
            }
            PruneTypePreset::CustomMultiSelect => f.write_str("Custom checkbox selection..."),
        }
    }
}

/// Builds an API client using resolved credentials (if available).
pub fn build_client_optional_auth() -> Result<ModrinthClient> {
    let token = auth::resolve_auth()?.map(|a| a.token);
    ModrinthClient::new(token)
}

/// Builds an authenticated API client, prompting interactively to log in if no token is configured.
pub fn build_authenticated_client() -> Result<(ModrinthClient, User)> {
    if let Some(resolved) = auth::resolve_auth()? {
        let client = ModrinthClient::new(Some(resolved.token))?;
        match client.get_authenticated_user() {
            Ok(user) => return Ok((client, user)),
            Err(err) => {
                eprintln!(
                    "{} Existing Modrinth token could not be validated: {err}",
                    style("Warning:").yellow().bold()
                );
            }
        }
    }

    if !std::io::stdin().is_terminal() {
        bail!(
            "Authentication required. Run `mr-cli auth login --token <PAT>` or set `MODRINTH_TOKEN`."
        );
    }

    let want_login = Confirm::new(
        "You are not logged in to Modrinth. Log in now with a Personal Access Token (mrp_...)?",
    )
    .with_default(true)
    .prompt()
    .context("Login prompt canceled")?;

    if !want_login {
        bail!("Authentication required to continue. Run `mr-cli auth login` when ready.");
    }

    let (user, token) = auth::login(None)?;
    let client = ModrinthClient::new(Some(token))?;
    Ok((client, user))
}

/// Interactive menu when `mr-cli auth` is run without a subcommand.
pub fn run_auth_menu() -> Result<()> {
    let options = vec!["Auth Status", "Log in with PAT", "Log out", "Exit"];
    let choice = Select::new("Modrinth Authentication:", options)
        .prompt()
        .context("Auth menu canceled")?;

    match choice {
        "Auth Status" => auth::status(),
        "Log in with PAT" => {
            let _ = auth::login(None)?;
            Ok(())
        }
        "Log out" => {
            let _ = auth::logout(false)?;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Launches the default Interactive Root Menu (`mr-cli` with no arguments).
pub fn run_interactive_root() -> Result<()> {
    println!(
        "{} {}",
        style("Modrinth Version Manager").green().bold(),
        style(format!("v{}", env!("CARGO_PKG_VERSION"))).dim()
    );

    let (mut client, mut user) = build_authenticated_client()?;

    loop {
        let selected_project = match pick_project_root(&client, &user) {
            Ok(Some(proj)) => proj,
            Ok(None) => {
                // User chose Exit or logged out and declined re-login
                return Ok(());
            }
            Err(err) if is_prompt_canceled(&err) => return Ok(()),
            Err(err) => return Err(err),
        };

        // Inner project action loop
        loop {
            println!(
                "\n{} {} {} {}",
                style("Project:").green().bold(),
                style(&selected_project.title).bold(),
                style(format!("({})", selected_project.slug)).cyan(),
                style(format!("[id: {}]", selected_project.id)).dim()
            );

            let actions = vec![
                ProjectAction::BrowseInspect,
                ProjectAction::EditVersion,
                ProjectAction::SelectDelete,
                ProjectAction::PruneVersions,
                ProjectAction::SwitchProject,
                ProjectAction::AuthStatusLogout,
                ProjectAction::Exit,
            ];

            let action = match Select::new("Choose an action:", actions)
                .with_page_size(10)
                .prompt()
                .context("Action menu canceled")
            {
                Ok(act) => act,
                Err(err) if is_prompt_canceled(&err) => break, // Esc goes back to project selector
                Err(err) => return Err(err),
            };

            let action_res = match action {
                ProjectAction::BrowseInspect => {
                    browse_and_inspect_versions(&client, &selected_project.id)
                }
                ProjectAction::EditVersion => {
                    interactive_pick_and_edit(&client, &selected_project.id)
                }
                ProjectAction::SelectDelete => handle_versions_delete(
                    &client,
                    Some(selected_project.id.clone()),
                    vec![],
                    false,
                ),
                ProjectAction::PruneVersions => handle_versions_prune(
                    &client,
                    Some(selected_project.id.clone()),
                    None,
                    vec![],
                    false,
                    false,
                ),
                ProjectAction::SwitchProject => break,
                ProjectAction::AuthStatusLogout => match interactive_auth_status_or_logout()? {
                    AuthMenuOutcome::StayLoggedIn => Ok(()),
                    AuthMenuOutcome::LoggedOut => {
                        let relogin = Confirm::new(
                            "Would you like to log in with another Modrinth token now?",
                        )
                        .with_default(false)
                        .prompt()
                        .unwrap_or(false);
                        if relogin {
                            let (new_user, new_token) = auth::login(None)?;
                            user = new_user;
                            client = ModrinthClient::new(Some(new_token))?;
                            break;
                        } else {
                            return Ok(());
                        }
                    }
                },
                ProjectAction::Exit => return Ok(()),
            };

            if let Err(err) = action_res {
                if is_prompt_interrupted(&err) {
                    return Err(err);
                }
                if is_prompt_canceled(&err) {
                    continue;
                }
                eprintln!("\n{} {err:#}", style("Error:").red().bold());
            }
        }
    }
}

enum AuthMenuOutcome {
    StayLoggedIn,
    LoggedOut,
}

fn interactive_auth_status_or_logout() -> Result<AuthMenuOutcome> {
    println!();
    let _ = auth::status();
    let options = vec!["Back", "Log out (remove saved credentials)"];
    let choice = Select::new("Authentication options:", options)
        .prompt()
        .context("Auth submenu canceled")?;

    if choice.starts_with("Log out") && auth::logout(false)? {
        return Ok(AuthMenuOutcome::LoggedOut);
    }
    Ok(AuthMenuOutcome::StayLoggedIn)
}

/// Root-menu project selector showing user's projects, manual slug/ID entry, auth status, and exit.
fn pick_project_root(client: &ModrinthClient, user: &User) -> Result<Option<Project>> {
    loop {
        let projects = client.get_user_projects(&user.id)?;
        let mut choices: Vec<ProjectMenuChoice> = projects
            .into_iter()
            .map(ProjectMenuChoice::OwnedProject)
            .collect();
        choices.push(ProjectMenuChoice::ManualEntry);
        choices.push(ProjectMenuChoice::AuthMenu);
        choices.push(ProjectMenuChoice::Exit);

        println!();
        let prompt_title = format!(
            "Select a Modrinth project (@{}, type to fuzzy-search):",
            user.username
        );
        let picked = Select::new(&prompt_title, choices)
            .with_page_size(12)
            .prompt()
            .context("Project selection canceled")?;

        match picked {
            ProjectMenuChoice::OwnedProject(p) => return Ok(Some(p)),
            ProjectMenuChoice::ManualEntry => {
                if let Some(p) = prompt_manual_project(client)? {
                    return Ok(Some(p));
                }
            }
            ProjectMenuChoice::AuthMenu => {
                if matches!(
                    interactive_auth_status_or_logout()?,
                    AuthMenuOutcome::LoggedOut
                ) {
                    return Ok(None);
                }
            }
            ProjectMenuChoice::Exit => return Ok(None),
        }
    }
}

/// Resolves `--project <SLUG_OR_ID>` or opens the interactive project picker if omitted.
pub fn resolve_project_identifier(
    client: &ModrinthClient,
    project_flag: Option<String>,
) -> Result<String> {
    if let Some(p) = project_flag {
        let trimmed = p.trim().to_string();
        if trimmed.is_empty() {
            bail!("--project cannot be empty.");
        }
        return Ok(trimmed);
    }

    if !std::io::stdin().is_terminal() {
        bail!("Missing required `--project <SLUG_OR_ID>` flag in non-interactive mode.");
    }

    if client.has_token()
        && let Ok(user) = client.get_authenticated_user()
        && let Ok(projects) = client.get_user_projects(&user.id)
        && !projects.is_empty()
    {
        let mut choices: Vec<ProjectMenuChoice> = projects
            .into_iter()
            .map(ProjectMenuChoice::OwnedProject)
            .collect();
        choices.push(ProjectMenuChoice::ManualEntry);

        let selection = Select::new("Select target project (type to fuzzy-search):", choices)
            .with_page_size(12)
            .prompt()
            .context("Project selection canceled")?;

        if let ProjectMenuChoice::OwnedProject(proj) = selection {
            return Ok(proj.id);
        }
    }

    match prompt_manual_project(client)? {
        Some(proj) => Ok(proj.id),
        None => bail!("No project selected."),
    }
}

fn prompt_manual_project(client: &ModrinthClient) -> Result<Option<Project>> {
    let slug_or_id = Text::new("Enter Modrinth project slug or ID:")
        .with_help_message("Example: fabric-api, sodium, or an 8-character project ID")
        .prompt()
        .context("Manual project input canceled")?;

    let trimmed = slug_or_id.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    match client.get_project(trimmed) {
        Ok(proj) => Ok(Some(proj)),
        Err(err) => {
            eprintln!("{} {err:#}", style("Error:").red().bold());
            Ok(None)
        }
    }
}

/// Interactive version browser & detailed inspector (including file SHA-512 / SHA-1 hashes).
fn browse_and_inspect_versions(client: &ModrinthClient, project_id: &str) -> Result<()> {
    let versions = client.list_project_versions(project_id, None, None, false)?;
    if versions.is_empty() {
        println!("{}", style("No versions found for this project.").yellow());
        return Ok(());
    }

    loop {
        let mut choices: Vec<BrowseChoice> = versions
            .iter()
            .cloned()
            .map(|v| BrowseChoice::Inspect(Box::new(v)))
            .collect();
        choices.push(BrowseChoice::Back);

        println!();
        let choice = Select::new(
            &format!(
                "Browse versions ({} total — press Enter to inspect details & file hashes):",
                versions.len()
            ),
            choices,
        )
        .with_page_size(15)
        .prompt()
        .context("Browse versions canceled")?;

        match choice {
            BrowseChoice::Back => return Ok(()),
            BrowseChoice::Inspect(summary_ver) => {
                let full_ver = client.get_version(&summary_ver.id).unwrap_or(*summary_ver);
                print_version_details(&full_ver);
            }
        }
    }
}

/// Prints full metadata, file hashes, and changelog for a single version.
pub fn print_version_details(v: &Version) {
    let rule = style("─".repeat(72)).dim();
    println!("\n{rule}");
    println!(
        "{} {}  {}",
        style(&v.name).bold(),
        style(format!("({})", v.version_number)).cyan().bold(),
        v.version_type.colored_badge()
    );
    println!("{rule}");
    println!("  Version ID:     {}", style(&v.id).bold());
    println!("  Project ID:     {}", v.project_id);
    println!(
        "  Featured:       {}",
        if v.featured {
            style("yes ★").cyan().to_string()
        } else {
            style("no").dim().to_string()
        }
    );
    println!("  Published:      {}", v.date_published);
    println!("  Downloads:      {}", v.downloads);
    println!("  Loaders:        {}", v.loaders_summary());
    println!(
        "  Game Versions:  {}",
        if v.game_versions.is_empty() {
            "-".to_string()
        } else {
            v.game_versions.join(", ")
        }
    );

    println!("\n  {} ({}):", style("Files").bold(), v.files.len());
    for file in &v.files {
        let primary_tag = if file.primary {
            format!(" {}", style("[primary]").green())
        } else {
            String::new()
        };
        println!(
            "    • {}{} — {}",
            style(&file.filename).bold(),
            primary_tag,
            format_bytes(file.size)
        );
        if let Some(sha512) = &file.hashes.sha512 {
            println!("      SHA-512: {}", style(sha512).dim());
        }
        if let Some(sha1) = &file.hashes.sha1 {
            println!("      SHA-1:   {}", style(sha1).dim());
        }
        println!("      URL:     {}", style(&file.url).underlined().dim());
    }

    if let Some(changelog) = &v.changelog {
        let trimmed = changelog.trim();
        if !trimmed.is_empty() {
            println!("\n  {}:", style("Changelog").bold());
            for line in trimmed.lines().take(20) {
                println!("    {line}");
            }
            let total_lines = trimmed.lines().count();
            if total_lines > 20 {
                println!(
                    "    {}",
                    style(format!("... ({} more lines)", total_lines - 20)).dim()
                );
            }
        }
    }
    println!("{rule}");
}

fn interactive_pick_and_edit(client: &ModrinthClient, project_id: &str) -> Result<()> {
    handle_versions_update(
        client,
        None,
        Some(project_id.to_string()),
        None,
        None,
        None,
        None,
        false,
    )
}

/// Handler for `mr-cli versions list`.
pub fn handle_versions_list(
    client: &ModrinthClient,
    project: Option<String>,
    version_type: Option<VersionType>,
    loader: Option<String>,
    game_version: Option<String>,
) -> Result<()> {
    let project_id = resolve_project_identifier(client, project)?;
    let raw_versions = client.list_project_versions(
        &project_id,
        loader.as_deref(),
        game_version.as_deref(),
        false,
    )?;

    let filter = VersionFilter {
        version_type,
        loader,
        game_version,
    };
    let filtered = filter.apply(&raw_versions);

    if filtered.is_empty() {
        println!(
            "{} No matching versions found for project '{}'.",
            style("•").yellow().bold(),
            project_id
        );
        return Ok(());
    }

    println!(
        "{} Found {} version(s) for '{}':\n",
        style("✓").green().bold(),
        style(filtered.len()).bold(),
        style(&project_id).cyan()
    );

    for v in &filtered {
        println!("  {}", v.styled_line());
    }
    Ok(())
}

/// Handler for `mr-cli versions update`.
#[allow(clippy::too_many_arguments)]
pub fn handle_versions_update(
    client: &ModrinthClient,
    version_id: Option<String>,
    project: Option<String>,
    name: Option<String>,
    version_number: Option<String>,
    version_type: Option<VersionType>,
    featured: Option<bool>,
    yes: bool,
) -> Result<()> {
    let is_tty = std::io::stdin().is_terminal();

    // Resolve target version ID (and fetch current version if interactive prompts are needed)
    let target_id = match version_id {
        Some(id) => {
            let trimmed = id.trim().to_string();
            if trimmed.is_empty() {
                bail!("VERSION_ID cannot be empty.");
            }
            trimmed
        }
        None => {
            if !is_tty {
                bail!("Missing required <VERSION_ID> in non-interactive mode.");
            }
            let pid = resolve_project_identifier(client, project)?;
            let versions = client.list_project_versions(&pid, None, None, false)?;
            if versions.is_empty() {
                println!("{}", style("No versions found for this project.").yellow());
                return Ok(());
            }
            let items: Vec<VersionItem> = versions.into_iter().map(VersionItem).collect();
            let picked = Select::new("Select a version to edit:", items)
                .with_page_size(14)
                .prompt()
                .context("Version selection canceled")?;
            picked.0.id
        }
    };

    let all_provided =
        name.is_some() && version_number.is_some() && version_type.is_some() && featured.is_some();
    let any_provided =
        name.is_some() || version_number.is_some() || version_type.is_some() || featured.is_some();

    // Direct Flag Mode: if all fields are provided, or `--yes` / non-TTY is used with explicit flags, skip prompts.
    if all_provided || ((yes || !is_tty) && any_provided) {
        let payload = UpdateVersionPayload {
            name,
            version_number,
            version_type,
            featured,
        };
        client.update_version(&target_id, &payload)?;
        println!(
            "{} Updated version {}",
            style("✓").green().bold(),
            style(&target_id).cyan().bold()
        );
        return Ok(());
    }

    if !is_tty {
        bail!(
            "No update fields were specified. Provide at least one of `--name`, `--version-number`, `--version-type`, or `--featured`."
        );
    }

    // Fetch existing version so omitted fields can be interactively edited with current defaults
    let current = client.get_version(&target_id)?;
    println!(
        "\nEditing {} {} ({})",
        style(&current.name).bold(),
        current.version_type.colored_badge(),
        style(&current.id).dim()
    );

    let new_name = match name {
        Some(n) => n,
        None => Text::new("Version name:")
            .with_initial_value(&current.name)
            .prompt()
            .context("Name prompt canceled")?
            .trim()
            .to_string(),
    };

    let new_version_number = match version_number {
        Some(vn) => vn,
        None => Text::new("Version number:")
            .with_initial_value(&current.version_number)
            .prompt()
            .context("Version number prompt canceled")?
            .trim()
            .to_string(),
    };

    let new_version_type = match version_type {
        Some(vt) => vt,
        None => {
            let options = VersionType::ALL.to_vec();
            let starting_cursor = options
                .iter()
                .position(|t| *t == current.version_type)
                .unwrap_or(0);
            Select::new("Release type:", options)
                .with_starting_cursor(starting_cursor)
                .prompt()
                .context("Release type prompt canceled")?
        }
    };

    let new_featured = match featured {
        Some(f) => f,
        None => Confirm::new("Featured version?")
            .with_default(current.featured)
            .prompt()
            .context("Featured prompt canceled")?,
    };

    let payload = UpdateVersionPayload {
        name: (new_name != current.name).then_some(new_name),
        version_number: (new_version_number != current.version_number)
            .then_some(new_version_number),
        version_type: (new_version_type != current.version_type).then_some(new_version_type),
        featured: (new_featured != current.featured).then_some(new_featured),
    };

    if payload.is_empty() {
        println!("{}", style("No changes made.").dim());
        return Ok(());
    }

    if !yes {
        let confirm = Confirm::new(&format!(
            "Apply updates to version '{}' ({})?",
            current.version_number, current.id
        ))
        .with_default(true)
        .prompt()
        .context("Update confirmation canceled")?;

        if !confirm {
            println!("Update canceled.");
            return Ok(());
        }
    }

    client.update_version(&target_id, &payload)?;
    println!(
        "{} Successfully updated version {} ({})",
        style("✓").green().bold(),
        style(&current.version_number).bold(),
        style(&target_id).cyan()
    );
    Ok(())
}

/// Handler for `mr-cli versions delete`.
pub fn handle_versions_delete(
    client: &ModrinthClient,
    project: Option<String>,
    version_ids: Vec<String>,
    yes: bool,
) -> Result<()> {
    let is_tty = std::io::stdin().is_terminal();

    let targets: Vec<(String, Option<Version>)> = if version_ids.is_empty() {
        if !is_tty {
            bail!(
                "No <VERSION_ID> arguments provided. Pass version IDs or run interactively in a terminal."
            );
        }
        let pid = resolve_project_identifier(client, project)?;
        let versions = client.list_project_versions(&pid, None, None, false)?;
        if versions.is_empty() {
            println!("{}", style("No versions found for this project.").yellow());
            return Ok(());
        }

        let items: Vec<VersionItem> = versions.into_iter().map(VersionItem).collect();
        let selected = MultiSelect::new(
            "Select versions to DELETE (Space to toggle, type to filter, Enter to confirm):",
            items,
        )
        .with_page_size(15)
        .prompt()
        .context("Multi-select version picker canceled")?;

        if selected.is_empty() {
            println!("{}", style("No versions selected.").dim());
            return Ok(());
        }

        selected
            .into_iter()
            .map(|item| (item.0.id.clone(), Some(item.0)))
            .collect()
    } else {
        let mut resolved = Vec::with_capacity(version_ids.len());
        for raw_id in version_ids {
            let trimmed = raw_id.trim().to_string();
            if trimmed.is_empty() {
                continue;
            }
            // Fetch metadata when confirmation will be displayed so the user sees exact version details
            let details = if !yes {
                Some(client.get_version(&trimmed)?)
            } else {
                None
            };
            resolved.push((trimmed, details));
        }
        if resolved.is_empty() {
            bail!("No valid version IDs provided.");
        }
        resolved
    };

    println!(
        "\n{} Target version(s) scheduled for permanent deletion ({}):",
        style("!").red().bold(),
        style(targets.len()).red().bold()
    );
    for (id, maybe_ver) in &targets {
        if let Some(v) = maybe_ver {
            println!("  • {}", v.styled_line());
        } else {
            println!("  • Version ID: {}", style(id).bold());
        }
    }

    if !yes {
        if !is_tty {
            bail!(
                "Refusing to delete versions without confirmation in non-interactive mode. Pass `--yes` to confirm."
            );
        }
        let confirmed = Confirm::new(&format!(
            "Permanently delete {} version(s) from Modrinth? This cannot be undone.",
            targets.len()
        ))
        .with_default(false)
        .prompt()
        .context("Deletion confirmation canceled")?;

        if !confirmed {
            println!("Deletion aborted.");
            return Ok(());
        }
    }

    execute_batch_delete(client, &targets)
}

/// Handler for `mr-cli versions prune`.
pub fn handle_versions_prune(
    client: &ModrinthClient,
    project: Option<String>,
    keep: Option<usize>,
    version_types: Vec<VersionType>,
    dry_run: bool,
    yes: bool,
) -> Result<()> {
    let is_tty = std::io::stdin().is_terminal();
    let project_id = resolve_project_identifier(client, project)?;

    // Determine target release types
    let resolved_types: Vec<VersionType> = if !version_types.is_empty() {
        version_types
    } else if keep.is_some() && (yes || dry_run || !is_tty) {
        // Direct flag mode with `--keep N` and no `--type` targets all version types
        vec![]
    } else if is_tty {
        prompt_prune_target_types()?
    } else {
        bail!("Specify `--keep <N>` and/or `--type <alpha|beta|release>` in non-interactive mode.");
    };

    // Determine how many recent matching versions to keep
    let resolved_keep: usize = match keep {
        Some(k) => k,
        None if yes || dry_run || !is_tty => {
            // Direct flag mode e.g. `versions prune --project my-mod --type alpha --yes` keeps 0 of that type
            0
        }
        None => CustomType::<usize>::new(
            "How many of the most recent matching versions should be KEPT?",
        )
        .with_default(3)
        .with_help_message(
            "Enter 0 to delete ALL matching versions, or e.g. 5 to preserve the 5 newest matching versions",
        )
        .prompt()
        .context("Keep count prompt canceled")?,
    };

    let all_versions = client.list_project_versions(&project_id, None, None, false)?;
    if all_versions.is_empty() {
        println!("{}", style("Project has no versions.").yellow());
        return Ok(());
    }

    let plan = plan_prune(&all_versions, resolved_keep, &resolved_types);
    print_prune_preview(&project_id, resolved_keep, &resolved_types, &plan, dry_run);

    if plan.to_delete.is_empty() {
        println!(
            "\n{} Nothing to prune — no versions matched outside the keep window.",
            style("✓").green().bold()
        );
        return Ok(());
    }

    if dry_run {
        println!(
            "\n{} Dry run complete — {} version(s) would be deleted (no changes made).",
            style("i").cyan().bold(),
            plan.to_delete.len()
        );
        return Ok(());
    }

    if !yes {
        if !is_tty {
            bail!(
                "Refusing to prune versions without confirmation in non-interactive mode. Pass `--yes` or `--dry-run`."
            );
        }
        let confirmed = Confirm::new(&format!(
            "Permanently prune {} version(s) from '{}'?",
            plan.to_delete.len(),
            project_id
        ))
        .with_default(false)
        .prompt()
        .context("Prune confirmation canceled")?;

        if !confirmed {
            println!("Prune canceled.");
            return Ok(());
        }
    }

    let targets: Vec<(String, Option<Version>)> = plan
        .to_delete
        .into_iter()
        .map(|v| (v.id.clone(), Some(v)))
        .collect();

    execute_batch_delete(client, &targets)
}

fn prompt_prune_target_types() -> Result<Vec<VersionType>> {
    let presets = vec![
        PruneTypePreset::PreReleases,
        PruneTypePreset::AlphaOnly,
        PruneTypePreset::BetaOnly,
        PruneTypePreset::ReleaseOnly,
        PruneTypePreset::AllTypes,
        PruneTypePreset::CustomMultiSelect,
    ];

    let preset = Select::new("Which release types do you want to prune?", presets)
        .prompt()
        .context("Prune release type prompt canceled")?;

    match preset {
        PruneTypePreset::PreReleases => Ok(vec![VersionType::Alpha, VersionType::Beta]),
        PruneTypePreset::AlphaOnly => Ok(vec![VersionType::Alpha]),
        PruneTypePreset::BetaOnly => Ok(vec![VersionType::Beta]),
        PruneTypePreset::ReleaseOnly => Ok(vec![VersionType::Release]),
        PruneTypePreset::AllTypes => Ok(vec![]),
        PruneTypePreset::CustomMultiSelect => {
            let selected =
                MultiSelect::new("Select release types to target:", VersionType::ALL.to_vec())
                    .with_default(&[1, 2]) // beta, alpha
                    .prompt()
                    .context("Custom release type selection canceled")?;
            if selected.is_empty() {
                bail!("No release types were selected.");
            }
            Ok(selected)
        }
    }
}

fn print_prune_preview(
    project_id: &str,
    keep: usize,
    target_types: &[VersionType],
    plan: &PrunePlan,
    dry_run: bool,
) {
    let types_desc = if target_types.is_empty() {
        "all (release, beta, alpha)".to_string()
    } else {
        target_types
            .iter()
            .map(|t| t.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mode_tag = if dry_run { " [DRY RUN]" } else { "" };
    println!(
        "\n{} Prune Preview for '{}'{}:",
        style("•").cyan().bold(),
        style(project_id).cyan().bold(),
        style(mode_tag).yellow().bold()
    );
    println!("  Target release types: {types_desc}");
    println!(
        "  Matching kept:        {} (keep setting: {keep})",
        style(plan.kept.len()).green().bold()
    );
    println!(
        "  Untouched (skipped):  {}",
        style(plan.untouched_count).dim()
    );
    println!(
        "  Scheduled to delete:  {}",
        style(plan.to_delete.len()).red().bold()
    );

    if !plan.to_delete.is_empty() {
        println!("\n  {}:", style("Matched versions to delete").bold());
        for v in &plan.to_delete {
            println!("    • {}", v.styled_line());
        }
    }
}

fn execute_batch_delete(
    client: &ModrinthClient,
    targets: &[(String, Option<Version>)],
) -> Result<()> {
    let total = targets.len();
    let mut deleted = 0usize;

    println!();
    for (idx, (id, maybe_ver)) in targets.iter().enumerate() {
        let label = maybe_ver
            .as_ref()
            .map(|v| format!("{} ({id})", v.version_number))
            .unwrap_or_else(|| id.clone());

        match client.delete_version(id) {
            Ok(()) => {
                deleted += 1;
                println!(
                    "  {} [{}/{}] Deleted {}",
                    style("✓").green().bold(),
                    idx + 1,
                    total,
                    style(label).bold()
                );
            }
            Err(err) => {
                bail!(
                    "Stopped at [{}/{}] while deleting {}: {err:#} ({} deleted before failure)",
                    idx + 1,
                    total,
                    label,
                    deleted
                );
            }
        }
    }

    println!(
        "\n{} Deleted {deleted}/{total} version(s).",
        style("✓").green().bold()
    );
    Ok(())
}

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use console::style;
use inquire::{Confirm, Password, PasswordDisplayMode};
use serde::{Deserialize, Serialize};

use crate::api::ModrinthClient;
use crate::models::User;

pub const ENV_MODRINTH_TOKEN: &str = "MODRINTH_TOKEN";
const APP_CONFIG_DIR_NAME: &str = "mr-cli";
const CREDENTIALS_FILENAME: &str = "credentials.json";

/// Persisted credentials stored in `<config_dir>/mr-cli/credentials.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredCredentials {
    pub token: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub user_id: Option<String>,
}

/// Indicates where the active API token came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenSource {
    EnvVar,
    CredentialsFile(PathBuf),
}

impl fmt::Display for TokenSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenSource::EnvVar => write!(f, "environment variable ({ENV_MODRINTH_TOKEN})"),
            TokenSource::CredentialsFile(path) => write!(f, "{}", path.display()),
        }
    }
}

/// Active authentication token paired with its source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAuth {
    pub token: String,
    pub source: TokenSource,
}

/// Returns the standard OS config path for credentials (e.g., `~/.config/mr-cli/credentials.json`).
pub fn credentials_path() -> Result<PathBuf> {
    let base = dirs::config_dir()
        .ok_or_else(|| anyhow!("Unable to determine OS standard configuration directory"))?;
    Ok(base.join(APP_CONFIG_DIR_NAME).join(CREDENTIALS_FILENAME))
}

/// Resolves authentication from `MODRINTH_TOKEN` environment variable or stored credentials file.
pub fn resolve_auth() -> Result<Option<ResolvedAuth>> {
    let env_token = std::env::var(ENV_MODRINTH_TOKEN).ok();
    let path = credentials_path()?;
    resolve_auth_from(env_token, &path)
}

/// Pure helper for resolving authentication from an explicit env value and file path.
pub fn resolve_auth_from(
    env_token: Option<String>,
    creds_path: &Path,
) -> Result<Option<ResolvedAuth>> {
    if let Some(raw) = env_token {
        let trimmed = raw.trim().to_string();
        if !trimmed.is_empty() {
            return Ok(Some(ResolvedAuth {
                token: trimmed,
                source: TokenSource::EnvVar,
            }));
        }
    }

    if !creds_path.exists() {
        return Ok(None);
    }

    let content = fs::read_to_string(creds_path).with_context(|| {
        format!(
            "Failed to read credentials file at {}",
            creds_path.display()
        )
    })?;
    let stored: StoredCredentials = serde_json::from_str(&content).with_context(|| {
        format!(
            "Invalid JSON in credentials file at {}",
            creds_path.display()
        )
    })?;

    let trimmed = stored.token.trim().to_string();
    if trimmed.is_empty() {
        return Ok(None);
    }

    Ok(Some(ResolvedAuth {
        token: trimmed,
        source: TokenSource::CredentialsFile(creds_path.to_path_buf()),
    }))
}

/// Writes credentials to disk and enforces `0600` file permissions on Unix systems.
pub fn save_credentials(creds: &StoredCredentials) -> Result<PathBuf> {
    let path = credentials_path()?;
    save_credentials_to(&path, creds)?;
    Ok(path)
}

pub fn save_credentials_to(path: &Path, creds: &StoredCredentials) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "Failed to create configuration directory at {}",
                parent.display()
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }

    let serialized =
        serde_json::to_string_pretty(creds).context("Failed to serialize credentials")?;

    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("Failed to open {} for writing", path.display()))?;
        file.write_all(serialized.as_bytes())
            .with_context(|| format!("Failed to write credentials to {}", path.display()))?;
    }

    #[cfg(not(unix))]
    {
        fs::write(path, serialized)
            .with_context(|| format!("Failed to write credentials to {}", path.display()))?;
    }

    Ok(())
}

/// Deletes the stored credentials file if it exists. Returns `Ok(true)` if removed.
pub fn remove_credentials() -> Result<(bool, PathBuf)> {
    let path = credentials_path()?;
    if path.exists() {
        fs::remove_file(&path)
            .with_context(|| format!("Failed to remove credentials file at {}", path.display()))?;
        Ok((true, path))
    } else {
        Ok((false, path))
    }
}

/// Prompts interactively for a Modrinth Personal Access Token (`mrp_...`) using masked input.
pub fn prompt_for_token() -> Result<String> {
    let token = Password::new("Enter your Modrinth Personal Access Token (mrp_...):")
        .with_display_mode(PasswordDisplayMode::Masked)
        .without_confirmation()
        .with_help_message(
            "Create a PAT at https://modrinth.com/settings/pats with USER_READ, PROJECT_READ, VERSION_WRITE, VERSION_DELETE scopes",
        )
        .prompt()
        .context("Token prompt canceled")?;

    let trimmed = token.trim().to_string();
    if trimmed.is_empty() {
        bail!("Personal Access Token cannot be empty.");
    }
    Ok(trimmed)
}

/// Validates a token against `GET /v2/user`, prints the authenticated user, and persists credentials.
pub fn login(token_opt: Option<String>) -> Result<(User, String)> {
    let token = match token_opt {
        Some(t) => {
            let trimmed = t.trim().to_string();
            if trimmed.is_empty() {
                bail!("Provided --token cannot be empty.");
            }
            trimmed
        }
        None => prompt_for_token()?,
    };

    if !token.starts_with("mrp_") {
        eprintln!(
            "{} Token does not start with 'mrp_'. Validating against Modrinth API anyway...",
            style("Warning:").yellow().bold()
        );
    }

    let client = ModrinthClient::new(Some(token.clone()))?;
    let user = client.get_authenticated_user().context(
        "Failed to authenticate token with Modrinth (ensure your PAT is valid and includes USER_READ)",
    )?;

    let saved_path = save_credentials(&StoredCredentials {
        token: token.clone(),
        username: Some(user.username.clone()),
        user_id: Some(user.id.clone()),
    })?;

    println!(
        "{} Authenticated as {} ({})",
        style("✓").green().bold(),
        style(&user.username).cyan().bold(),
        style(&user.id).dim()
    );
    println!(
        "  Credentials saved to {}",
        style(saved_path.display()).dim()
    );

    Ok((user, token))
}

/// Checks and prints current authentication status against `GET /v2/user`.
pub fn status() -> Result<()> {
    let Some(resolved) = resolve_auth()? else {
        println!(
            "{} Not logged in. Run `{}` or set `{}`.",
            style("•").yellow().bold(),
            style("mr-cli auth login").cyan(),
            style(ENV_MODRINTH_TOKEN).cyan()
        );
        return Ok(());
    };

    println!("Token source: {}", style(&resolved.source).dim());
    let client = ModrinthClient::new(Some(resolved.token))?;
    match client.get_authenticated_user() {
        Ok(user) => {
            println!(
                "Status:       {}",
                style("Valid (Authenticated)").green().bold()
            );
            println!("Username:     {}", style(&user.username).cyan().bold());
            println!("User ID:      {}", user.id);
            if let Some(name) = &user.name
                && !name.is_empty()
            {
                println!("Display Name: {name}");
            }
        }
        Err(err) => {
            println!("Status:       {}", style("Invalid / Expired").red().bold());
            println!("Reason:       {err}");
            bail!("Stored or environment Modrinth token is not valid.");
        }
    }

    Ok(())
}

/// Logs out by confirming with the user (unless `yes` is true) and removing stored credentials.
pub fn logout(skip_confirm: bool) -> Result<bool> {
    let path = credentials_path()?;
    let env_active = std::env::var(ENV_MODRINTH_TOKEN)
        .ok()
        .is_some_and(|v| !v.trim().is_empty());

    if !path.exists() {
        println!(
            "No stored credentials file found at {}.",
            style(path.display()).dim()
        );
        if env_active {
            println!(
                "{} `{}` is currently set in your shell environment and will still take effect until unset.",
                style("Note:").yellow().bold(),
                ENV_MODRINTH_TOKEN
            );
        }
        return Ok(false);
    }

    if !skip_confirm {
        let confirmed = Confirm::new(&format!(
            "Remove stored Modrinth credentials at {}?",
            path.display()
        ))
        .with_default(false)
        .prompt()
        .context("Logout confirmation canceled")?;

        if !confirmed {
            println!("Logout canceled.");
            return Ok(false);
        }
    }

    let (removed, removed_path) = remove_credentials()?;
    if removed {
        println!(
            "{} Removed stored credentials from {}",
            style("✓").green().bold(),
            style(removed_path.display()).dim()
        );
    }
    if env_active {
        println!(
            "{} `{}` is still set in your environment.",
            style("Note:").yellow().bold(),
            ENV_MODRINTH_TOKEN
        );
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_token_overrides_stored_credentials_file() {
        let temp_dir =
            std::env::temp_dir().join(format!("mr_cli_auth_test_{}", std::process::id()));
        let creds_file = temp_dir.join("credentials.json");
        let _ = fs::remove_dir_all(&temp_dir);

        save_credentials_to(
            &creds_file,
            &StoredCredentials {
                token: "mrp_file_token".to_string(),
                username: Some("alice".to_string()),
                user_id: Some("U1234567".to_string()),
            },
        )
        .expect("save credentials");

        // File fallback when env var is unset
        let from_file = resolve_auth_from(None, &creds_file)
            .expect("resolve file")
            .expect("present");
        assert_eq!(from_file.token, "mrp_file_token");
        assert_eq!(
            from_file.source,
            TokenSource::CredentialsFile(creds_file.clone())
        );

        // MODRINTH_TOKEN env var takes precedence
        let from_env = resolve_auth_from(Some("mrp_env_override".to_string()), &creds_file)
            .expect("resolve env")
            .expect("present");
        assert_eq!(from_env.token, "mrp_env_override");
        assert_eq!(from_env.source, TokenSource::EnvVar);

        let _ = fs::remove_dir_all(&temp_dir);
    }
}

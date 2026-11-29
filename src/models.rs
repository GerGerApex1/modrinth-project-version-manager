use std::fmt;

use clap::ValueEnum;
use console::style;
use serde::{Deserialize, Serialize};

/// Modrinth release channel / version type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum VersionType {
    Release,
    Beta,
    Alpha,
}

impl VersionType {
    pub const ALL: [VersionType; 3] = [VersionType::Release, VersionType::Beta, VersionType::Alpha];

    pub fn as_str(self) -> &'static str {
        match self {
            VersionType::Release => "release",
            VersionType::Beta => "beta",
            VersionType::Alpha => "alpha",
        }
    }

    pub fn colored_badge(self) -> String {
        match self {
            VersionType::Release => format!("{}", style("[release]").green().bold()),
            VersionType::Beta => format!("{}", style("[beta]").yellow().bold()),
            VersionType::Alpha => format!("{}", style("[alpha]").red().bold()),
        }
    }

    pub fn plain_badge(self) -> &'static str {
        match self {
            VersionType::Release => "[release]",
            VersionType::Beta => "[beta]",
            VersionType::Alpha => "[alpha]",
        }
    }
}

impl fmt::Display for VersionType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Authenticated Modrinth user (`GET /v2/user`).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct User {
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
}

/// Modrinth project (`GET /v2/project/{id|slug}` or `GET /v2/user/{id}/projects`).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Project {
    pub id: String,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub project_type: Option<String>,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub updated: Option<String>,
}

impl Project {
    pub fn menu_label(&self) -> String {
        let kind = self.project_type.as_deref().unwrap_or("project");
        format!("{} ({}) [{}]", self.title, self.slug, kind)
    }
}

/// File hashes attached to a Modrinth version file.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct FileHashes {
    #[serde(default)]
    pub sha512: Option<String>,
    #[serde(default)]
    pub sha1: Option<String>,
}

/// Downloadable artifact attached to a Modrinth version.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionFile {
    #[serde(default)]
    pub hashes: FileHashes,
    pub url: String,
    pub filename: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub size: u64,
}

/// Modrinth project version (`GET /v2/project/{id|slug}/version`, `GET /v2/version/{id}`).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Version {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub version_number: String,
    #[serde(default)]
    pub changelog: Option<String>,
    pub date_published: String,
    #[serde(default)]
    pub downloads: u64,
    pub version_type: VersionType,
    #[serde(default)]
    pub featured: bool,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub files: Vec<VersionFile>,
}

impl Version {
    /// Returns the `YYYY-MM-DD` prefix of `date_published`.
    pub fn short_date(&self) -> &str {
        if self.date_published.len() >= 10 {
            &self.date_published[..10]
        } else {
            &self.date_published
        }
    }

    /// Compact summary of loaders (e.g., `fabric, quilt`).
    pub fn loaders_summary(&self) -> String {
        if self.loaders.is_empty() {
            "-".to_string()
        } else {
            self.loaders.join(", ")
        }
    }

    /// Compact summary of game versions (e.g., `1.20.1..1.21.1` when > 3 versions).
    pub fn game_versions_summary(&self) -> String {
        match self.game_versions.len() {
            0 => "-".to_string(),
            1..=3 => self.game_versions.join(", "),
            n => format!(
                "{} .. {} ({n})",
                self.game_versions[0],
                self.game_versions[n - 1]
            ),
        }
    }

    /// Plain-text single-line label suited for interactive fuzzy selectors (`inquire`).
    pub fn menu_label(&self) -> String {
        let feat = if self.featured { " *featured*" } else { "" };
        format!(
            "{:<14} {:<9} | {:<14} | MC {:<18} | {} | {} ({}){}",
            self.version_number,
            self.version_type.plain_badge(),
            self.loaders_summary(),
            self.game_versions_summary(),
            self.short_date(),
            self.name,
            self.id,
            feat
        )
    }

    /// Styled terminal line for CLI tables and confirmation summaries.
    pub fn styled_line(&self) -> String {
        let feat = if self.featured {
            format!(" {}", style("★ featured").cyan())
        } else {
            String::new()
        };
        format!(
            "{} {:<14} {:<10}  loaders: {:<14}  mc: {:<18}  {}  {}{}",
            style(&self.id).dim(),
            style(&self.version_number).bold(),
            self.version_type.colored_badge(),
            self.loaders_summary(),
            self.game_versions_summary(),
            style(self.short_date()).dim(),
            self.name,
            feat
        )
    }
}

/// Request body for `PATCH /v2/version/{id}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdateVersionPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_type: Option<VersionType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub featured: Option<bool>,
}

impl UpdateVersionPayload {
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.version_number.is_none()
            && self.version_type.is_none()
            && self.featured.is_none()
    }
}

/// Structured API error body returned by Modrinth on 4xx/5xx responses.
#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthErrorBody {
    pub error: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// Filter criteria for `versions list`.
#[derive(Debug, Clone, Default)]
pub struct VersionFilter {
    pub version_type: Option<VersionType>,
    pub loader: Option<String>,
    pub game_version: Option<String>,
}

impl VersionFilter {
    pub fn apply(&self, versions: &[Version]) -> Vec<Version> {
        versions
            .iter()
            .filter(|v| {
                if let Some(vt) = self.version_type
                    && v.version_type != vt
                {
                    return false;
                }
                if let Some(ref loader) = self.loader
                    && !v
                        .loaders
                        .iter()
                        .any(|l| l.eq_ignore_ascii_case(loader.trim()))
                {
                    return false;
                }
                if let Some(ref gv) = self.game_version
                    && !v
                        .game_versions
                        .iter()
                        .any(|g| g.eq_ignore_ascii_case(gv.trim()))
                {
                    return false;
                }
                true
            })
            .cloned()
            .collect()
    }
}

/// Computed outcome of a prune operation before deletion.
#[derive(Debug, Clone)]
pub struct PrunePlan {
    /// Matching versions retained because they fall within the `keep` newest window.
    pub kept: Vec<Version>,
    /// Matching versions older than the `keep` window scheduled for deletion.
    pub to_delete: Vec<Version>,
    /// Versions skipped because their `version_type` was not targeted.
    pub untouched_count: usize,
}

/// Computes which versions to keep and which to delete.
///
/// - Versions are ordered newest-first by ISO-8601 `date_published` descending.
/// - If `target_types` is empty, all release types (`release`, `beta`, `alpha`) are eligible.
/// - Otherwise, only versions whose `version_type` is contained in `target_types` are eligible,
///   while non-matching release types remain untouched.
/// - The `keep` newest eligible versions are preserved and all older eligible versions are returned in `to_delete`.
pub fn plan_prune(versions: &[Version], keep: usize, target_types: &[VersionType]) -> PrunePlan {
    let mut sorted: Vec<Version> = versions.to_vec();
    sorted.sort_by(|a, b| b.date_published.cmp(&a.date_published));

    let mut eligible = Vec::new();
    let mut untouched_count = 0usize;

    for v in sorted {
        let matches_type = target_types.is_empty() || target_types.contains(&v.version_type);
        if matches_type {
            eligible.push(v);
        } else {
            untouched_count += 1;
        }
    }

    let split_idx = keep.min(eligible.len());
    let kept = eligible[..split_idx].to_vec();
    let to_delete = eligible[split_idx..].to_vec();

    PrunePlan {
        kept,
        to_delete,
        untouched_count,
    }
}

/// Formats byte sizes in human-readable units (B, KiB, MiB).
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= MIB {
        format!("{:.2} MiB ({bytes} B)", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB ({bytes} B)", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_version(
        id: &str,
        version_number: &str,
        version_type: VersionType,
        date_published: &str,
        loaders: &[&str],
        game_versions: &[&str],
    ) -> Version {
        Version {
            id: id.to_string(),
            project_id: "P7dR8mSH".to_string(),
            name: format!("Release {version_number}"),
            version_number: version_number.to_string(),
            changelog: Some("Changelog text".to_string()),
            date_published: date_published.to_string(),
            downloads: 42,
            version_type,
            featured: version_type == VersionType::Release,
            loaders: loaders.iter().map(|s| (*s).to_string()).collect(),
            game_versions: game_versions.iter().map(|s| (*s).to_string()).collect(),
            files: vec![],
        }
    }

    #[test]
    fn filter_versions_by_type_loader_and_game_version() {
        let versions = vec![
            sample_version(
                "v1",
                "1.0.0",
                VersionType::Release,
                "2026-01-01T00:00:00Z",
                &["fabric", "quilt"],
                &["1.20.4", "1.21.1"],
            ),
            sample_version(
                "v2",
                "1.1.0-beta.1",
                VersionType::Beta,
                "2026-02-01T00:00:00Z",
                &["fabric"],
                &["1.21.1"],
            ),
            sample_version(
                "v3",
                "1.1.0",
                VersionType::Release,
                "2026-03-01T00:00:00Z",
                &["neoforge"],
                &["1.21.1"],
            ),
        ];

        let filter = VersionFilter {
            version_type: Some(VersionType::Release),
            loader: Some("FABRIC".to_string()),
            game_version: Some("1.21.1".to_string()),
        };
        let matched = filter.apply(&versions);
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].id, "v1");
    }

    #[test]
    fn plan_prune_sorts_newest_first_and_preserves_non_target_types() {
        // Deliberately unsorted input
        let versions = vec![
            sample_version(
                "alpha_old",
                "0.1.0-alpha.1",
                VersionType::Alpha,
                "2026-01-05T10:00:00Z",
                &["fabric"],
                &["1.21.1"],
            ),
            sample_version(
                "rel_stable",
                "1.0.0",
                VersionType::Release,
                "2026-01-01T10:00:00Z",
                &["fabric"],
                &["1.21.1"],
            ),
            sample_version(
                "beta_newest",
                "1.1.0-beta.2",
                VersionType::Beta,
                "2026-04-10T10:00:00Z",
                &["fabric"],
                &["1.21.1"],
            ),
            sample_version(
                "alpha_mid",
                "1.1.0-alpha.2",
                VersionType::Alpha,
                "2026-03-10T10:00:00Z",
                &["fabric"],
                &["1.21.1"],
            ),
            sample_version(
                "beta_old",
                "1.1.0-beta.1",
                VersionType::Beta,
                "2026-02-10T10:00:00Z",
                &["fabric"],
                &["1.21.1"],
            ),
        ];

        // Keep 2 newest pre-releases (alpha or beta); leave release untouched
        let plan = plan_prune(&versions, 2, &[VersionType::Alpha, VersionType::Beta]);

        assert_eq!(plan.untouched_count, 1);
        let kept_ids: Vec<&str> = plan.kept.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(kept_ids, vec!["beta_newest", "alpha_mid"]);

        let delete_ids: Vec<&str> = plan.to_delete.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(delete_ids, vec!["beta_old", "alpha_old"]);
    }

    #[test]
    fn plan_prune_all_types_when_target_types_empty() {
        let versions = vec![
            sample_version(
                "v1",
                "1.0.0",
                VersionType::Release,
                "2026-01-01T00:00:00Z",
                &["fabric"],
                &["1.21"],
            ),
            sample_version(
                "v2",
                "1.1.0",
                VersionType::Release,
                "2026-02-01T00:00:00Z",
                &["fabric"],
                &["1.21"],
            ),
            sample_version(
                "v3",
                "1.2.0",
                VersionType::Release,
                "2026-03-01T00:00:00Z",
                &["fabric"],
                &["1.21"],
            ),
        ];

        let plan = plan_prune(&versions, 2, &[]);
        assert_eq!(plan.untouched_count, 0);
        assert_eq!(plan.kept.len(), 2);
        assert_eq!(plan.to_delete.len(), 1);
        assert_eq!(plan.to_delete[0].id, "v1");

        // When keep >= total, nothing is deleted
        let plan_keep_all = plan_prune(&versions, 10, &[]);
        assert!(plan_keep_all.to_delete.is_empty());
        assert_eq!(plan_keep_all.kept.len(), 3);
    }
}

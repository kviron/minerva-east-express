use serde::{Deserialize, Serialize};
use std::path::PathBuf;
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Registry {
    pub environments: Vec<Environment>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Environment {
    pub id: String,
    pub name: String,
    pub workspace_path: PathBuf,
    pub release: Option<Release>,
    pub client_launcher: Option<PathBuf>,
    #[serde(default)]
    pub contours: Vec<Contour>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Release {
    pub version: Option<String>,
    pub binary_version: Option<String>,
    pub binary_source_path: Option<PathBuf>,
    pub svn: Option<SvnSource>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SvnSource {
    pub repository_url: String,
    pub branch_path: String,
    /// Path relative to the SVN repository root.
    pub packages_repository_path: String,
    /// None means use the latest revision.
    pub pinned_revision: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Contour {
    pub id: String,
    pub name: String,
    pub role: ContourRole,
    pub database: Option<Database>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContourRole {
    Main,
    Test,
    Custom,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Database {
    pub id: String,
    pub host: String,
    pub port: u16,
    pub name: String,
}

#[derive(Deserialize, Serialize)]
pub struct Process {
    pub name: String,
    pub pid: u32,
    pub session: u32,
    pub window: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct CoreEnvironment {
    #[serde(default)]
    pub metadata: ReleaseInfo,
    pub id: String,
    pub name: String,
    pub directory: String,
    pub present: bool,
    pub has_client_32: bool,
    pub has_client_64: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct ReleaseInfo {
    pub binary_build: Option<String>,
    pub svn_revision: Option<i64>,
    pub svn_branch_path: Option<String>,
    pub release_name: Option<String>,
    pub release_version: Option<String>,
    #[serde(default)]
    pub contours: Vec<serde_json::Value>,
}

impl CoreEnvironment {
    pub fn title(&self) -> String {
        if let Some(name) = self.metadata.release_name.as_ref().filter(|v| !v.is_empty()) {
            return name.clone();
        }
        let version = self.metadata.release_version.as_deref().or_else(|| {
            self.name.rsplitn(3, '-').nth(1).filter(|v| v.contains('.') && v.split('.').all(|n| n.parse::<u32>().is_ok()))
        });
        version.map(|v| format!("Релиз {v}")).unwrap_or_else(|| self.name.clone())
    }
}

pub mod api;
pub mod bootstrap;
pub mod mcp;
pub mod store;
pub mod types;

pub use store::MemoryStore;

pub fn database_id_path(database: &std::path::Path) -> std::path::PathBuf {
    let mut name = database
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("memory.redb"))
        .to_os_string();
    name.push(".id");
    database.with_file_name(name)
}

pub fn read_database_id(database: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(database_id_path(database))
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty() && value.len() <= 128 && value.is_ascii())
}

pub fn ensure_database_id(database: &std::path::Path) -> anyhow::Result<String> {
    use anyhow::Context;
    use std::io::Write;

    if let Some(existing) = read_database_id(database) {
        return Ok(existing);
    }
    let path = database_id_path(database);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let id = uuid::Uuid::new_v4().to_string();
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut file) => {
            file.write_all(id.as_bytes())
                .with_context(|| format!("writing database identity {}", path.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            }
            Ok(id)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            read_database_id(database)
                .ok_or_else(|| anyhow::anyhow!("database identity appeared but could not be read"))
        }
        Err(error) => {
            Err(error).with_context(|| format!("creating database identity {}", path.display()))
        }
    }
}

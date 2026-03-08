use serde::Deserialize;

#[derive(Deserialize)]
pub struct Config {
    #[serde(rename = "default-tasks")]
    pub default_tasks: DefaultTasks,
}

#[derive(Deserialize)]
pub struct DefaultTasks {
    pub entries: Vec<DefaultEntry>,
}

#[derive(Deserialize)]
pub struct DefaultEntry {
    pub description: String,
    pub minutes: u32,
}

pub fn load() -> Result<Config, Box<dyn std::error::Error>> {
    let raw = std::fs::read_to_string("config.toml")
        .map_err(|_| "config.toml not found — create one next to the binary (see config.toml.example)")?;
    let config = toml::from_str(&raw)?;
    Ok(config)
}

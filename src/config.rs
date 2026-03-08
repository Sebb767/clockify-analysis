use serde::Deserialize;

#[derive(Deserialize)]
pub struct Config {
    #[serde(default)]
    pub general: General,
    #[serde(rename = "default-tasks")]
    pub default_tasks: Option<DefaultTasks>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            general: General::default(),
            default_tasks: None,
        }
    }
}

#[derive(Deserialize)]
pub struct General {
    #[serde(default = "default_timezone")]
    pub timezone: String,
    pub work_project_id: Option<String>,
    pub pause_project_id: Option<String>,
    #[serde(default = "default_minimum_work_hour_warning_threshold")]
    pub minimum_work_hour_warning_threshold: u32,
}

impl Default for General {
    fn default() -> Self {
        Self {
            timezone: default_timezone(),
            work_project_id: None,
            pause_project_id: None,
            minimum_work_hour_warning_threshold: default_minimum_work_hour_warning_threshold(),
        }
    }
}

fn default_minimum_work_hour_warning_threshold() -> u32 {
    7
}

fn default_timezone() -> String {
    "Europe/Berlin".to_string()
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
    match std::fs::read_to_string("config.toml") {
        Ok(raw) => Ok(toml::from_str(&raw)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(Box::new(e)),
    }
}

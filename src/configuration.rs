use config::{Case, Config, ConfigError, Environment, File};

#[cfg(not(debug_assertions))]
const CONFIG_SOURCE: &str = "Secrets.toml";
#[cfg(debug_assertions)]
const CONFIG_SOURCE: &str = "Secrets.dev.toml";

#[derive(Debug, Clone)]
pub struct ConfigurationVariables {
    discord_token: String,
    youtube_api_key: String,
    #[cfg(debug_assertions)]
    dev_guild_id: u64,
}

/// Environment variables as a config source. `config` lowercases variable names, so convert them
/// back to match the upper-case keys used in the secrets files.
fn environment() -> Environment {
    Environment::default().convert_case(Case::UpperSnake)
}

impl ConfigurationVariables {
    /// Loads configuration from the secrets file for this build profile, if it exists, and from
    /// environment variables of the same names (`DISCORD_TOKEN`, ...), which take precedence.
    pub fn new() -> Result<Self, ConfigError> {
        let config = Config::builder()
            .add_source(File::with_name(CONFIG_SOURCE).required(false))
            .add_source(environment())
            .build()?;

        Self::from_config(&config)
    }

    fn from_config(config: &Config) -> Result<Self, ConfigError> {
        Ok(Self {
            discord_token: config.get_string("DISCORD_TOKEN")?,
            youtube_api_key: config.get_string("YOUTUBE_API_KEY")?,
            #[cfg(debug_assertions)]
            dev_guild_id: config.get::<u64>("GUILD_ID")?,
        })
    }

    pub fn discord_token(&self) -> &str {
        &self.discord_token
    }

    pub fn youtube_api_key(&self) -> &str {
        &self.youtube_api_key
    }

    #[cfg(debug_assertions)]
    pub fn dev_guild_id(&self) -> u64 {
        self.dev_guild_id
    }
}

#[cfg(test)]
mod tests {
    use super::{ConfigurationVariables, environment};
    use config::{Config, FileFormat};

    fn load(toml: &str) -> Result<ConfigurationVariables, config::ConfigError> {
        let config = Config::builder()
            .add_source(config::File::from_str(toml, FileFormat::Toml))
            .build()?;
        ConfigurationVariables::from_config(&config)
    }

    #[test]
    fn reads_all_keys() {
        let vars = load(
            r#"
            DISCORD_TOKEN = "token"
            YOUTUBE_API_KEY = "key"
            GUILD_ID = 887875067445407804
            "#,
        )
        .expect("complete config should load");

        assert_eq!(vars.discord_token(), "token");
        assert_eq!(vars.youtube_api_key(), "key");
        #[cfg(debug_assertions)]
        assert_eq!(vars.dev_guild_id(), 887_875_067_445_407_804);
    }

    #[test]
    fn secrets_templates_have_every_key() {
        let dev = load(include_str!("../Secrets.dev.example.toml"));
        assert!(dev.is_ok(), "Secrets.dev.example.toml: {:?}", dev.err());

        // Release builds don't read GUILD_ID; tests run as a debug build, which does.
        let prod = format!("{}\nGUILD_ID = 1", include_str!("../Secrets.example.toml"));
        let prod = load(&prod);
        assert!(prod.is_ok(), "Secrets.example.toml: {:?}", prod.err());
    }

    #[test]
    fn missing_key_is_an_error_not_a_panic() {
        let err = load(r#"YOUTUBE_API_KEY = "key""#).expect_err("token is missing");
        assert!(err.to_string().contains("DISCORD_TOKEN"), "error: {err}");
    }

    #[test]
    fn environment_overrides_the_file() {
        let env = [
            ("DISCORD_TOKEN", "from-env"),
            ("YOUTUBE_API_KEY", "key-from-env"),
            ("GUILD_ID", "1"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();

        let config = Config::builder()
            .add_source(config::File::from_str(
                r#"DISCORD_TOKEN = "from-file""#,
                FileFormat::Toml,
            ))
            .add_source(environment().source(Some(env)))
            .build()
            .expect("config should build");
        let vars = ConfigurationVariables::from_config(&config).expect("config should load");

        assert_eq!(vars.discord_token(), "from-env");
        assert_eq!(vars.youtube_api_key(), "key-from-env");
    }
}

use std::{collections::HashMap, str::FromStr, sync::Arc};

use crate::{
    commands,
    configuration::ConfigurationVariables,
    luna_metric_counter,
    models::{self, DiscordError, InternalError, RuntimeError},
};
use poise::{
    FrameworkError,
    serenity_prelude::{self, prelude::TypeMapKey},
};
use tokio::sync::RwLock;
use tracing::{error, info};

pub type Context<'a> = poise::Context<'a, ServerState, RuntimeError>;

#[derive(Debug, Clone)]
pub struct ServerState {
    /// For HTTP lookups outside Discord, such as YouTube's oEmbed. Shared, so connections are
    /// reused.
    pub http: reqwest::Client,
    pub guild_map: Arc<RwLock<HashMap<String, models::GuildState>>>,
}

struct GuildMapKey;
impl TypeMapKey for GuildMapKey {
    type Value = Arc<RwLock<HashMap<String, models::GuildState>>>;
}

pub struct Server {
    serenity_client: poise::serenity_prelude::Client,
}

impl Server {
    /// Builds and configures the Discord bot client.
    pub async fn new(vars: ConfigurationVariables) -> Self {
        use songbird::SerenityInit;

        let discord_token = vars.discord_token().to_string();

        let framework = poise::Framework::builder()
            .options(Self::framework_options())
            .setup(move |ctx, _ready, fw| Box::pin(Self::setup_framework(ctx, fw, vars)))
            .build();

        let serenity_client = serenity_prelude::Client::builder(discord_token, Self::intents())
            .register_songbird()
            .framework(framework)
            .await
            .expect("Failed to build serenity client.");

        Self { serenity_client }
    }

    pub async fn start(&mut self) -> Result<(), RuntimeError> {
        self.serenity_client.start().await.map_err(|e| {
            error!(err=%e, "Fatal error");
            DiscordError::Gateway(e).into()
        })
    }

    // Graceful shutdown. Leave all channels and close gateway.
    pub async fn stop(&mut self) {
        let (sb_manager, guild_map) = {
            let data = self.serenity_client.data.read().await;
            let sb_manager = data.get::<songbird::SongbirdKey>().cloned();
            let guild_map = data.get::<GuildMapKey>().cloned();
            (sb_manager, guild_map)
        };

        if let (Some(sb), Some(gm)) = (sb_manager, guild_map) {
            let map = gm.read().await;

            for guild_id_str in map.keys() {
                if let Ok(guild_id) = serenity_prelude::GuildId::from_str(guild_id_str)
                    && let Err(e) = sb.remove(guild_id).await
                {
                    error!(guild_id = %guild_id, err = %e, "Failed to leave channel during shutdown");
                }
            }

            info!("Disconnected from all voice channels.");
        }

        self.serenity_client.shard_manager.shutdown_all().await;
        info!("Gateway connection closed.");
    }

    /// Configures the Poise framework, mapping commands and error handlers.
    fn framework_options() -> poise::FrameworkOptions<ServerState, RuntimeError> {
        poise::FrameworkOptions {
            commands: vec![
                commands::pause::pause(),
                commands::play::play(),
                commands::queue::queue(),
                commands::radio::radio(),
                commands::resume::resume(),
                commands::skip::skip(),
                commands::stop::stop(),
            ],
            pre_command: |ctx| {
                Box::pin(async move {
                    let command_name = ctx.command().name.clone();
                    let author_id = ctx.author().id.get();
                    let guild_id = ctx.guild_id().map(|id| id.get()).unwrap_or(0);

                    info!(
                        command = %command_name,
                        user_id = %author_id,
                        guild_id = %guild_id,
                        "Command invoked"
                    );

                    luna_metric_counter!(CommandsInvokedTotal, "lifecycle", "command", "command" => ctx.command().name.clone());
                })
            },
            post_command: |ctx| {
                Box::pin(async move {
                    info!(
                        command = %ctx.command().name,
                        user_id = %ctx.author().id.get(),
                        guild_id = %ctx.guild_id().map(|id| id.get()).unwrap_or(0),
                        "Command completed successfully"
                    );
                    luna_metric_counter!(CommandsCompletedTotal, "lifecycle", "command", "command" => ctx.command().name.clone());
                })
            },
            on_error: |err| Box::pin(Self::error_handler(err)),
            require_cache_for_guild_check: true,
            ..Default::default()
        }
    }

    /// Handles initialization logic executed once Discord is connected.
    async fn setup_framework(
        ctx: &serenity_prelude::Context,
        fw: &poise::Framework<ServerState, RuntimeError>,
        vars: ConfigurationVariables,
    ) -> Result<ServerState, RuntimeError> {
        // Register Commands
        Self::register_commands(ctx, &fw.options().commands, &vars).await?;

        // Initialize State
        let http = reqwest::Client::builder()
            .https_only(true)
            .build()
            .map_err(InternalError::HttpClient)?;
        let guild_map = Arc::new(RwLock::new(HashMap::new()));

        {
            let mut data = ctx.data.write().await;
            data.insert::<GuildMapKey>(guild_map.clone());
        }

        Ok(ServerState { http, guild_map })
    }

    /// Defines the required Discord Gateway intents.
    fn intents() -> serenity_prelude::GatewayIntents {
        use serenity_prelude::GatewayIntents;
        GatewayIntents::non_privileged() | GatewayIntents::GUILD_VOICE_STATES
    }

    /// Handles registering commands globally or to a specific dev guild based on build profile.
    async fn register_commands(
        ctx: &serenity_prelude::Context,
        commands: &[poise::Command<ServerState, RuntimeError>],
        vars: &ConfigurationVariables,
    ) -> Result<(), RuntimeError> {
        #[cfg(debug_assertions)]
        {
            info!("Registering commands to Dev Guild...");
            let guild_id = serenity_prelude::GuildId::new(vars.dev_guild_id());
            poise::builtins::register_in_guild(&ctx.http, commands, guild_id)
                .await
                .map_err(DiscordError::Gateway)?;
        }
        #[cfg(not(debug_assertions))]
        {
            // Only debug builds register to the dev guild from the configuration.
            let _ = vars;
            info!("Registering commands Globally...");
            poise::builtins::register_globally(ctx, commands)
                .await
                .map_err(DiscordError::Gateway)?;
        }
        Ok(())
    }

    /// Global framework error handler.
    async fn error_handler(err: FrameworkError<'_, ServerState, RuntimeError>) {
        match err {
            FrameworkError::Command { error, ctx, .. } => {
                let response = Self::report_failure(&ctx, error, FailedStage::Command);
                Self::reply_with_error(&ctx, &response).await;
            }

            FrameworkError::CommandCheckFailed { error, ctx, .. } => {
                let response = match error {
                    Some(error) => Self::report_failure(&ctx, error, FailedStage::Check),
                    None => {
                        info!(
                            command = %ctx.command().name,
                            user_id = %ctx.author().id.get(),
                            guild_id = %ctx.guild_id().map(|id| id.get()).unwrap_or(0),
                            "Check failed silently."
                        );
                        "You do not meet the requirements to run this command.".to_string()
                    }
                };
                Self::reply_with_error(&ctx, &response).await;
            }

            FrameworkError::EventHandler { error, event, .. } => {
                error!(event=?event.snake_case_name(), err=%error, "Event handler failed.");
                luna_metric_counter!(
                    EventHandlerErrorsTotal,
                    "internal_fault",
                    "event",
                    "event" => event.snake_case_name(),
                );
            }

            FrameworkError::Setup { error, .. } => {
                error!(err=%error, "Fatal error during bot setup.");
                luna_metric_counter!(SystemErrorsTotal, "internal_fault", "setup",);
            }
            other => {
                error!(err=%other, "Unhandled framework error.");
                luna_metric_counter!(SystemErrorsTotal, "internal_fault", "framework",);
            }
        }
    }

    /// Logs and counts a failed command or check, and returns the message to show the user.
    /// User errors are shown as they are; anything else is hidden behind a generic message.
    fn report_failure(ctx: &Context<'_>, error: RuntimeError, stage: FailedStage) -> String {
        let command = ctx.command().name.clone();
        let user_id = ctx.author().id.get();
        let guild_id = ctx.guild_id().map(|id| id.get()).unwrap_or(0);

        let (category, response) = match (error, stage) {
            (RuntimeError::User(msg), FailedStage::Command) => {
                info!(command = %command, user_id = %user_id, guild_id = %guild_id, "User error: {msg}");
                ("user_error", msg)
            }
            (RuntimeError::User(msg), FailedStage::Check) => {
                info!(command = %command, user_id = %user_id, guild_id = %guild_id, "Check failed (User): {msg}");
                ("checks_failed", msg)
            }
            (internal, FailedStage::Command) => {
                error!(command = %command, user_id = %user_id, guild_id = %guild_id, err = %internal, "System error during command execution.");
                (
                    "internal_error",
                    "An unexpected internal error occurred while processing your request."
                        .to_string(),
                )
            }
            (internal, FailedStage::Check) => {
                error!(command = %command, user_id = %user_id, guild_id = %guild_id, err = %internal, "Check failed (Internal).");
                (
                    "internal_fault",
                    "An unexpected error occurred during command validation.".to_string(),
                )
            }
        };

        // Labelled by guild but not by user: user IDs would grow the number of series without
        // limit, while guild labels allow per-server dashboards.
        luna_metric_counter!(
            CommandErrorsTotal,
            category,
            "command",
            "command" => command,
            "guild" => guild_id.to_string(),
        );

        response
    }

    async fn reply_with_error(ctx: &Context<'_>, message: &str) {
        let reply = poise::CreateReply::default().embed(crate::embeds::create_error_embed(message));
        if let Err(e) = ctx.send(reply).await {
            error!(
                err = %e,
                user_id = %ctx.author().id.get(),
                guild_id = %ctx.guild_id().map(|id| id.get()).unwrap_or(0),
                "Failed to send error embed to user."
            );
        }
    }
}

/// Where a command failed, which decides how the failure is labelled and described.
#[derive(Clone, Copy)]
enum FailedStage {
    Command,
    Check,
}

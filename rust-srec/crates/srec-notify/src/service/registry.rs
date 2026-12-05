use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use tracing::{info, warn};
use uuid::Uuid;

use srec_sqlite::models::{
    ChannelType, DiscordChannelSettings, EmailChannelSettings, GotifyChannelSettings,
    NotificationChannelDbModel, TelegramChannelSettings, WebhookChannelSettings,
};

use crate::NotifyResult as Result;
use crate::channels::{
    self, ChannelConfig, DeliveryRoute, DiscordChannel, EmailChannel, GotifyChannel,
    NotificationChannel, TelegramChannel, WebhookChannel,
};
use crate::events::{NotificationPriority, canonicalize_subscription_event_name};

use super::{
    CircuitBreakerState, NotificationChannelInstance, NotificationChannelSource,
    NotificationService,
};

#[derive(Clone)]
pub(super) struct RuntimeChannel {
    pub(super) key: String,
    pub(super) db_channel_id: Option<String>,
    pub(super) display_name: String,
    pub(super) channel_type: String,
    pub(super) channel: Arc<dyn NotificationChannel>,
    pub(super) breaker: Arc<parking_lot::Mutex<CircuitBreakerState>>,
}

#[derive(Default)]
pub(super) struct ChannelRegistry {
    pub(super) channels: Vec<Arc<RuntimeChannel>>,
    pub(super) by_key: HashMap<String, Arc<RuntimeChannel>>,
    pub(super) subscriptions_by_event: HashMap<String, Vec<String>>,
}

impl ChannelRegistry {
    pub(super) fn insert(&mut self, channel: Arc<RuntimeChannel>) {
        self.by_key.insert(channel.key.clone(), channel.clone());
        self.channels.push(channel);
    }
}

impl NotificationService {
    /// Initialize channels from configuration.
    pub(super) fn init_channels(&self) {
        let mut registry = self.registry.write();
        *registry = ChannelRegistry::default();
        let mut used_keys: HashSet<String> = HashSet::new();

        for (idx, channel_config) in self.config.channels.iter().enumerate() {
            let channel = channel_from_config(channel_config);

            if channel.is_enabled() {
                let base_key = match channel_config.instance_id() {
                    Some(id) => format!(
                        "config:{}:{}",
                        channel_config.channel_type(),
                        normalize_channel_key_part(id)
                    ),
                    None => format!("config:{}:{}", channel_config.channel_type(), idx),
                };
                let key = if used_keys.insert(base_key.clone()) {
                    base_key
                } else {
                    let disambiguated = format!("{}:{}", base_key, idx);
                    warn!(
                        "Duplicate notification channel key detected (base_key={}), using {}",
                        base_key, disambiguated
                    );
                    used_keys.insert(disambiguated.clone());
                    disambiguated
                };
                let display_name = channel_config
                    .display_name()
                    .unwrap_or(channel_config.channel_type())
                    .to_string();

                let runtime = Arc::new(RuntimeChannel {
                    key,
                    db_channel_id: None,
                    display_name,
                    channel_type: channel.channel_type().to_string(),
                    channel,
                    breaker: self.new_breaker(),
                });
                registry.insert(runtime);
                info!(
                    "Initialized notification channel: {}",
                    channel_config.channel_type()
                );
            }
        }

        info!(
            "Notification service initialized with {} channels",
            registry.channels.len()
        );
    }

    /// Add a channel dynamically.
    pub fn add_channel(&self, config: ChannelConfig) {
        let channel = channel_from_config(&config);

        if channel.is_enabled() {
            let key = format!("dynamic:{}", Uuid::new_v4());
            let display_name = config
                .display_name()
                .unwrap_or(config.channel_type())
                .to_string();
            let runtime = Arc::new(RuntimeChannel {
                key,
                db_channel_id: None,
                display_name,
                channel_type: channel.channel_type().to_string(),
                channel,
                breaker: self.new_breaker(),
            });
            self.registry.write().insert(runtime);
            info!("Added notification channel: {}", config.channel_type());
        }
    }

    /// Register `channel` under `key` as a channel that receives every event.
    #[cfg(test)]
    pub(crate) fn insert_test_channel(&self, key: &str, channel: Arc<dyn NotificationChannel>) {
        let runtime = Arc::new(RuntimeChannel {
            key: key.to_owned(),
            db_channel_id: None,
            display_name: key.to_owned(),
            channel_type: channel.channel_type().to_owned(),
            channel,
            breaker: self.new_breaker(),
        });
        self.registry.write().insert(runtime);
    }

    pub(super) fn new_breaker(&self) -> Arc<parking_lot::Mutex<CircuitBreakerState>> {
        Arc::new(parking_lot::Mutex::new(CircuitBreakerState::new(
            self.config.circuit_breaker_cooldown_secs,
        )))
    }

    pub async fn reload_from_db(&self) -> Result<()> {
        let Some(repo) = self.notification_repo.as_ref().cloned() else {
            return Ok(());
        };
        let _reload = self.reload_gate.lock().await;
        let db_channels = repo.list_channels().await?;
        let mut new_db_channels = Vec::new();
        let mut subscriptions_by_event: HashMap<String, Vec<String>> = HashMap::new();
        let mut migrations = Vec::new();
        for db_channel in db_channels {
            let raw_subscriptions = repo.get_subscriptions_for_channel(&db_channel.id).await?;
            let subscribed_to_stream_online = raw_subscriptions
                .iter()
                .filter_map(|raw| canonicalize_subscription_event_name(raw))
                .any(|canonical| canonical == "stream_online");
            let runtime = match self
                .build_runtime_channel_from_db(&db_channel, subscribed_to_stream_online)
            {
                Ok(Some(channel)) => channel,
                Ok(None) => continue,
                Err(error) => {
                    warn!(channel_id = %db_channel.id, channel_type = %db_channel.channel_type,
                        %error, "Skipping invalid notification channel");
                    continue;
                }
            };
            for raw_event in raw_subscriptions {
                let Some(canonical) = canonicalize_subscription_event_name(&raw_event) else {
                    warn!(channel_id = %db_channel.id, event = %raw_event, "Skipping unknown notification subscription");
                    continue;
                };
                subscriptions_by_event
                    .entry(canonical.to_owned())
                    .or_default()
                    .push(db_channel.id.clone());
                if raw_event.trim() != canonical {
                    migrations.push((db_channel.id.clone(), raw_event, canonical));
                }
            }
            new_db_channels.push(runtime);
        }

        let (channel_count, subscription_count) = {
            let mut current = self.registry.write();
            let mut next = ChannelRegistry {
                subscriptions_by_event,
                ..ChannelRegistry::default()
            };
            // Read dynamic/config channels only at publication, so additions during IO survive.
            for channel in current
                .channels
                .iter()
                .filter(|channel| channel.db_channel_id.is_none())
            {
                next.insert(channel.clone());
            }
            for mut channel in new_db_channels {
                if let Some(previous) = current.by_key.get(&channel.key) {
                    // A still-loaded DB ID is the channel identity even when settings change.
                    // Removal ends this generation; pending work owns its older Arc separately.
                    Arc::make_mut(&mut channel).breaker = previous.breaker.clone();
                }
                next.insert(channel);
            }
            let counts = (next.channels.len(), next.subscriptions_by_event.len());
            *current = next;
            counts
        };
        self.db_loaded
            .store(true, std::sync::atomic::Ordering::Release);

        // Migration is best-effort and starts only after all discovery reads succeeded.
        // Never remove the legacy subscription unless its canonical replacement was stored.
        for (channel_id, raw_event, canonical) in migrations {
            if let Err(error) = repo.subscribe(&channel_id, canonical).await {
                warn!(%channel_id, %error, "Failed to migrate notification subscription");
                continue;
            }
            if let Err(error) = repo.unsubscribe(&channel_id, &raw_event).await {
                warn!(%channel_id, %error, "Failed to remove migrated notification subscription");
            }
        }
        info!(
            channel_count,
            subscription_count, "Notification DB config loaded"
        );
        Ok(())
    }
    fn build_runtime_channel_from_db(
        &self,
        db_channel: &NotificationChannelDbModel,
        subscribed_to_stream_online: bool,
    ) -> Result<Option<Arc<RuntimeChannel>>> {
        let settings_json: Value = serde_json::from_str(&db_channel.settings)?;
        let enabled = settings_json
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if !enabled {
            return Ok(None);
        }

        let channel_type = ChannelType::parse(&db_channel.channel_type).ok_or_else(|| {
            crate::NotifyError::validation(format!(
                "Unsupported notification channel_type: {}",
                db_channel.channel_type
            ))
        })?;

        let min_priority = settings_json
            .get("min_priority")
            .and_then(|v| {
                // Accept integer (new format) or string (legacy format).
                if let Some(n) = v.as_u64() {
                    NotificationPriority::from_int(n as u8)
                } else {
                    v.as_str().and_then(parse_notification_priority)
                }
            })
            .unwrap_or(NotificationPriority::Normal);

        let locale = parse_channel_locale(&settings_json);
        let route = match &self.routes {
            Some(routes) => DeliveryRoute::Stored {
                routes: routes.clone(),
                route: db_channel.proxy_route.clone(),
            },
            None => DeliveryRoute::environment(),
        };

        let runtime_channel: Arc<dyn NotificationChannel> = match channel_type {
            ChannelType::Discord => {
                let settings: DiscordChannelSettings =
                    serde_json::from_value(settings_json.clone())?;
                Arc::new(DiscordChannel::new(
                    channels::DiscordConfig {
                        id: None,
                        name: None,
                        enabled: true,
                        webhook_url: settings.webhook_url,
                        username: settings.username,
                        avatar_url: settings.avatar_url,
                        min_priority,
                        locale: locale.clone(),
                    },
                    route.clone(),
                ))
            }
            ChannelType::Email => {
                let settings: EmailChannelSettings = serde_json::from_value(settings_json.clone())?;
                Arc::new(EmailChannel::new(channels::EmailConfig {
                    id: None,
                    name: None,
                    enabled: true,
                    smtp_host: settings.smtp_host,
                    smtp_port: settings.smtp_port,
                    smtp_username: if settings.username.is_empty() {
                        None
                    } else {
                        Some(settings.username)
                    },
                    smtp_password: if settings.password.is_empty() {
                        None
                    } else {
                        Some(settings.password)
                    },
                    use_tls: settings.use_tls,
                    from_address: settings.from_address,
                    to_addresses: settings.to_addresses,
                    min_priority,
                    locale: locale.clone(),
                }))
            }
            ChannelType::Telegram => {
                let settings: TelegramChannelSettings =
                    serde_json::from_value(settings_json.clone())?;
                let style = settings_json.get("style").and_then(|v| {
                    serde_json::from_value::<channels::TelegramMessageStyle>(v.clone()).ok()
                });
                let message_thread_id =
                    parse_optional_thread_id(settings_json.get("message_thread_id"));
                let topic_routes = settings_json
                    .get("topic_routes")
                    .map(parse_topic_routes)
                    .unwrap_or_default();
                let silent_below_priority = match settings_json.get("silent_below_priority") {
                    None => Some(NotificationPriority::Normal),
                    Some(Value::Null) => None,
                    Some(Value::Number(n)) => n.as_u64().and_then(|v| {
                        NotificationPriority::from_int(u8::try_from(v).unwrap_or(u8::MAX))
                    }),
                    Some(Value::String(s))
                        if s.trim().is_empty() || s.eq_ignore_ascii_case("none") =>
                    {
                        None
                    }
                    Some(Value::String(s)) => parse_notification_priority(s),
                    _ => Some(NotificationPriority::Normal),
                };
                let disable_link_preview = settings_json
                    .get("disable_link_preview")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let send_cover_photo = settings_json
                    .get("send_cover_photo")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let session_live_card = settings_json
                    .get("session_live_card")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let show_action_buttons = settings_json
                    .get("show_action_buttons")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);

                let mut channel = TelegramChannel::new(
                    channels::TelegramConfig {
                        id: Some(db_channel.id.clone()),
                        name: Some(db_channel.name.clone()),
                        enabled: true,
                        bot_token: settings.bot_token,
                        chat_id: settings.chat_id,
                        parse_mode: settings_json
                            .get("parse_mode")
                            .and_then(|v| v.as_str())
                            .unwrap_or("HTML")
                            .to_string(),
                        style,
                        min_priority,
                        locale: locale.clone(),
                        message_thread_id,
                        topic_routes,
                        silent_below_priority,
                        disable_link_preview,
                        send_cover_photo,
                        session_live_card,
                        show_action_buttons,
                    },
                    route.clone(),
                )
                .with_stream_online_handoff(
                    subscribed_to_stream_online && min_priority <= NotificationPriority::Normal,
                );
                if let Some(repo) = self.notification_repo.as_ref() {
                    channel = channel.with_persistence(db_channel.id.clone(), repo.clone());
                }
                Arc::new(channel)
            }
            ChannelType::Webhook => {
                let settings: WebhookChannelSettings =
                    serde_json::from_value(settings_json.clone())?;

                let mut headers_vec = Vec::new();
                if let Some(headers) = settings.headers {
                    let mut keys: Vec<_> = headers.keys().cloned().collect();
                    keys.sort();
                    for k in keys {
                        if let Some(v) = headers.get(&k) {
                            headers_vec.push((k.clone(), v.clone()));
                        }
                    }
                }

                let auth = if let Some(auth_val) = settings.auth {
                    match serde_json::from_value::<channels::WebhookAuth>(auth_val.clone()) {
                        Ok(a) => Some(a),
                        Err(e) => {
                            warn!("Failed to parse webhook auth for channel: {}", e);
                            None
                        }
                    }
                } else {
                    None
                };

                Arc::new(WebhookChannel::new(
                    channels::WebhookConfig {
                        id: None,
                        name: None,
                        enabled: settings.enabled.unwrap_or(true),
                        url: settings.url,
                        method: settings.method,
                        headers: headers_vec,
                        auth,
                        min_priority,
                        locale: locale.clone(),
                        timeout_secs: settings.timeout_secs.unwrap_or(30),
                    },
                    route.clone(),
                ))
            }
            ChannelType::Gotify => {
                let settings: GotifyChannelSettings =
                    serde_json::from_value(settings_json.clone())?;
                Arc::new(GotifyChannel::new(
                    channels::GotifyConfig {
                        id: None,
                        name: None,
                        enabled: true,
                        server_url: settings.server_url,
                        app_token: settings.app_token,
                        min_priority,
                        locale: locale.clone(),
                        timeout_secs: settings.timeout_secs,
                    },
                    route.clone(),
                ))
            }
        };

        if !runtime_channel.is_enabled() {
            return Ok(None);
        }

        Ok(Some(Arc::new(RuntimeChannel {
            key: db_channel.id.clone(),
            db_channel_id: Some(db_channel.id.clone()),
            display_name: db_channel.name.clone(),
            channel_type: db_channel.channel_type.clone(),
            channel: runtime_channel,
            breaker: self.new_breaker(),
        })))
    }

    /// List currently loaded channel instances (config + dynamic + DB).
    pub fn list_channel_instances(&self) -> Vec<NotificationChannelInstance> {
        self.registry
            .read()
            .channels
            .iter()
            .map(|c| NotificationChannelInstance {
                key: c.key.clone(),
                channel_id: c.db_channel_id.clone(),
                display_name: c.display_name.clone(),
                channel_type: c.channel_type.clone(),
                source: if c.db_channel_id.is_some() {
                    NotificationChannelSource::Database
                } else if c.key.starts_with("dynamic:") {
                    NotificationChannelSource::Dynamic
                } else {
                    NotificationChannelSource::Config
                },
            })
            .collect()
    }

    /// Run a connectivity/config test for a specific channel instance.
    pub async fn test_channel_instance(&self, key: &str) -> Result<()> {
        let channel = self
            .registry
            .read()
            .by_key
            .get(key)
            .cloned()
            .ok_or_else(|| {
                crate::NotifyError::not_found("NotificationChannelInstance", key.to_string())
            })?;
        let public_url = match self.notification_repo.as_ref() {
            Some(repo) => repo.get_global_public_url().await.ok().flatten(),
            None => None,
        };
        let context = crate::events::RenderContext::from_public_url(public_url.as_deref());
        channel.channel.test_with_context(&context).await
    }
}

fn channel_from_config(config: &ChannelConfig) -> Arc<dyn NotificationChannel> {
    match config {
        ChannelConfig::Discord(config) => Arc::new(DiscordChannel::new(
            config.clone(),
            DeliveryRoute::environment(),
        )),
        ChannelConfig::Email(config) => Arc::new(EmailChannel::new(config.clone())),
        ChannelConfig::Gotify(config) => Arc::new(GotifyChannel::new(
            config.clone(),
            DeliveryRoute::environment(),
        )),
        ChannelConfig::Telegram(config) => Arc::new(TelegramChannel::new(
            config.clone(),
            DeliveryRoute::environment(),
        )),
        ChannelConfig::Webhook(config) => Arc::new(WebhookChannel::new(
            config.clone(),
            DeliveryRoute::environment(),
        )),
    }
}

/// Read a channel's configured language out of its settings blob.
///
/// Rides in the same JSON as `min_priority`, so the channel has no column of its own. Blank and
/// whitespace-only values mean "follow the locale `crate::i18n::set_locale` applied at startup"
/// and become `None`, rather than reaching `rust_i18n` as a locale with no YAML behind it.
pub(super) fn parse_channel_locale(settings: &Value) -> Option<String> {
    settings
        .get("locale")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn parse_notification_priority(value: &str) -> Option<NotificationPriority> {
    // Try parsing as integer first (new format).
    if let Ok(int_val) = value.trim().parse::<u8>() {
        return NotificationPriority::from_int(int_val);
    }
    // Fall back to string labels (legacy format).
    match value.trim().to_ascii_lowercase().as_str() {
        "low" => Some(NotificationPriority::Low),
        "normal" => Some(NotificationPriority::Normal),
        "high" => Some(NotificationPriority::High),
        "critical" => Some(NotificationPriority::Critical),
        _ => None,
    }
}

fn parse_optional_thread_id(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(n) => n.as_i64().filter(|id| *id > 0),
        Value::String(s) => s.trim().parse::<i64>().ok().filter(|id| *id > 0),
        _ => None,
    }
}

fn parse_topic_routes(value: &Value) -> channels::TelegramTopicRoutes {
    channels::TelegramTopicRoutes {
        stream: parse_optional_thread_id(value.get("stream")),
        download: parse_optional_thread_id(value.get("download")),
        pipeline: parse_optional_thread_id(value.get("pipeline")),
        system: parse_optional_thread_id(value.get("system")),
    }
}

fn normalize_channel_key_part(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return "_".to_string();
    }

    trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

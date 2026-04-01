//! iongate server — assembles plugins, loads config, starts Pingora.
//!
//! This is the only file that knows about specific plugins.
//! Everything is wired together here, then handed to the engine.

mod engine;
mod app_plugins;

use std::sync::Arc;
use tracing_subscriber::{fmt, EnvFilter};

use app_plugins::spring_compat::parser;
use app_plugins::nacos::{NacosConfig, NacosDiscovery, NacosConfigListener};
use app_plugins::nacos::config_listener::ConfigItem;
use app_plugins::shared::AppShared;
use iongate_config::hot_reload::HotConfig;
use iongate_core::router::{Router, RouteRule, RoutePredicate};
use iongate_plugin::pipeline::Pipeline;
use iongate_plugin::plugin::{PluginInstance, PluginScope};

fn main() {
    fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse().unwrap()))
        .init();

    tracing::info!("iongate starting");

    // --- Load Spring Gateway compatible config ---
    let config_path = std::env::args().nth(1).unwrap_or("iongate.yaml".into());
    let yaml_content = std::fs::read_to_string(&config_path).unwrap_or_else(|e| {
        tracing::warn!("config file {} not found: {}, using empty config", config_path, e);
        "{}".into()
    });

    let spring_config = parser::parse(&yaml_content).unwrap_or_else(|e| {
        tracing::error!("config parse failed: {}", e);
        std::process::exit(1);
    });

    // --- Build router from Spring routes ---
    let route_rules = build_route_rules(&spring_config);
    let router = Router::new(route_rules);
    tracing::info!(routes = spring_config.spring.cloud.gateway.routes.len(), "routes loaded");

    // --- Extract service names for Nacos discovery ---
    let service_names = parser::extract_service_names(&spring_config);
    tracing::info!(services = ?service_names, "services to discover");

    // --- Nacos config ---
    let nacos_server = std::env::var("NACOS_SERVER_ADDR")
        .unwrap_or_else(|_| "http://localhost:8848".into());
    let nacos_namespace = std::env::var("NACOS_NAMESPACE")
        .unwrap_or_else(|_| "test".into());
    let redis_url = std::env::var("REDIS_URL")
        .unwrap_or_else(|_| "redis://localhost:6379".into());
    let listen_addr = std::env::var("LISTEN_ADDR")
        .unwrap_or_else(|_| "0.0.0.0:8080".into());
    let geoip_path = std::env::var("GEOIP_PATH").ok();
    let profile = std::env::var("PROFILE").unwrap_or_else(|_| "test".into());
    let i18n_dir = std::env::var("I18N_DIR").unwrap_or_else(|_| "resources".into());

    // --- Hot-reloadable Spring config ---
    let hot_spring_config = Arc::new(HotConfig::new(spring_config));

    // --- Pingora server (must be created before tokio runtime) ---
    let mut server = pingora::prelude::Server::new(None).unwrap();
    server.bootstrap();

    // The rest needs async — use a oneshot to pass data from async init to sync Pingora
    let (pipeline_tx, pipeline_rx) = std::sync::mpsc::channel();
    let (nacos_disc_tx, nacos_disc_rx) = std::sync::mpsc::channel();

    let hot_config_clone = hot_spring_config.clone();
    let nacos_config = NacosConfig {
        server_addr: nacos_server.clone(),
        namespace: nacos_namespace.clone(),
        poll_interval_secs: 10,
    };

    // Spawn async initialization on a background thread
    let init_handle = std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async move {
            // --- Redis + HTTP + GeoIP shared state ---
            let shared = match AppShared::new(&redis_url, geoip_path.as_deref()).await {
                Ok(s) => s,
                Err(e) => {
                    tracing::error!("shared state init failed: {}, running without Redis", e);
                    // Create a minimal shared without Redis for testing
                    return;
                }
            };

            let config = hot_config_clone.load();

            // --- Build plugin pipeline ---
            let pipeline = build_pipeline(shared.clone(), &config, &profile, &i18n_dir);
            let _ = pipeline_tx.send(pipeline);

            // --- Nacos service discovery ---
            let nacos_discovery = Arc::new(NacosDiscovery::new(
                nacos_config.clone(),
                parser::extract_service_names(&config),
            ));
            nacos_discovery.start_polling();
            let _ = nacos_disc_tx.send(nacos_discovery);

            // --- Nacos config listener ---
            let config_data_ids = vec![
                ConfigItem {
                    data_id: "quan-app-gateway.yml".into(),
                    group: "DEFAULT_GROUP".into(),
                },
                ConfigItem {
                    data_id: "quan-app-gateway-middle.yml".into(),
                    group: "DEFAULT_GROUP".into(),
                },
            ];
            let nacos_config_for_listener = NacosConfig {
                server_addr: nacos_config.server_addr,
                namespace: nacos_config.namespace,
                poll_interval_secs: 10,
            };
            let config_listener = Arc::new(NacosConfigListener::new(
                nacos_config_for_listener,
                config_data_ids,
            ));
            let mut config_rx = config_listener.subscribe();
            config_listener.start_listening();

            // Watch for config changes
            let hot_config_watch = hot_config_clone.clone();
            tokio::spawn(async move {
                while config_rx.changed().await.is_ok() {
                    if let Some((data_id, content)) = config_rx.borrow().clone() {
                        tracing::info!(data_id = %data_id, len = content.len(), "nacos config changed");
                        if let Ok(new_config) = parser::parse(&content) {
                            hot_config_watch.update(new_config);
                            tracing::info!("config hot-reloaded from nacos");
                        }
                    }
                }
            });

            // Keep runtime alive
            tokio::signal::ctrl_c().await.ok();
        });
    });

    // Wait for async init
    let pipeline = pipeline_rx.recv_timeout(std::time::Duration::from_secs(10))
        .unwrap_or_else(|_| {
            tracing::warn!("pipeline init timeout, using empty pipeline");
            Pipeline::new(vec![])
        });

    let nacos_discovery = nacos_disc_rx.recv_timeout(std::time::Duration::from_secs(10)).ok();

    // --- Create engine ---
    let gateway = engine::GatewayEngine::new(
        router,
        nacos_discovery,
        pipeline,
        hot_spring_config,
    );

    let mut proxy_service = pingora::prelude::http_proxy_service(&server.configuration, gateway);
    proxy_service.add_tcp(&listen_addr);

    // Start metrics/health endpoint on separate port (like Spring management.server.port)
    let metrics_addr = std::env::var("METRICS_ADDR").unwrap_or_else(|_| "0.0.0.0:8090".into());
    let metrics_addr_clone = metrics_addr.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            start_metrics_server(&metrics_addr_clone).await;
        });
    });

    tracing::info!(listen = %listen_addr, metrics = %metrics_addr, "iongate ready");

    server.add_service(proxy_service);
    server.run_forever();
}

/// Minimal HTTP server for /metrics and /health endpoints
async fn start_metrics_server(addr: &str) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            tracing::error!("metrics server bind failed: {}", e);
            return;
        }
    };
    tracing::info!(addr = addr, "metrics server started");

    loop {
        if let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);

                let (status, body) = if request.contains("GET /metrics") {
                    ("200 OK", iongate_observability::metrics::render())
                } else if request.contains("GET /health") {
                    ("200 OK", r#"{"status":"UP"}"#.to_string())
                } else {
                    ("404 Not Found", "Not Found".to_string())
                };

                let response = format!(
                    "HTTP/1.1 {}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{}",
                    status, body.len(), body
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    }
}

/// Build iongate RouteRules from Spring Gateway routes.
/// Handles: Path predicates with commas, wildcards, exact paths.
fn build_route_rules(config: &parser::SpringGatewayConfig) -> Vec<RouteRule> {
    let mut rules = Vec::new();

    for (idx, route) in config.spring.cloud.gateway.routes.iter().enumerate() {
        let service_name = route.service_name().unwrap_or("unknown").to_string();
        let auth_type = route.auth_type().unwrap_or("no_auth").to_string();
        let patterns = route.path_patterns();

        // Build metadata
        let mut metadata = std::collections::HashMap::new();
        metadata.insert("auth_type".into(), serde_json::json!(auth_type));
        metadata.insert("service_name".into(), serde_json::json!(service_name));

        // Each path pattern becomes a predicate
        let predicates: Vec<RoutePredicate> = patterns.iter().map(|p| {
            spring_path_to_predicate(p)
        }).collect();

        if !predicates.is_empty() {
            // For routes with multiple path patterns, create one rule per pattern
            // (OR semantics — any path matches this route)
            for (pidx, predicate) in predicates.into_iter().enumerate() {
                rules.push(RouteRule {
                    id: if pidx == 0 { route.id.clone() } else { format!("{}-{}", route.id, pidx) },
                    predicates: vec![predicate],
                    upstream: service_name.clone(),
                    metadata: metadata.clone(),
                    priority: (config.spring.cloud.gateway.routes.len() - idx) as i32, // earlier route = higher priority
                });
            }
        }
    }

    rules
}

/// Build the plugin pipeline from Spring config.
fn build_pipeline(
    shared: AppShared,
    config: &parser::SpringGatewayConfig,
    profile: &str,
    i18n_dir: &str,
) -> Pipeline {
    let mut plugins: Vec<PluginInstance> = Vec::new();

    // Phase 1: Access plugins

    // GeoIP (priority 1)
    plugins.push(PluginInstance {
        plugin: Box::new(app_plugins::geoip::GeoIpPlugin {
            reader: shared.geoip.clone(),
        }),
        priority: 1,
        scope: PluginScope::Global,
    });

    // ExpoParams (priority 5)
    plugins.push(PluginInstance {
        plugin: Box::new(app_plugins::expo_params::ExpoParamsPlugin::new(shared.clone())),
        priority: 5,
        scope: PluginScope::Global,
    });

    // Version (priority 10)
    plugins.push(PluginInstance {
        plugin: Box::new(app_plugins::version::VersionPlugin {
            shared: shared.clone(),
            version_ignored_urls: config.ignored.version.urls.clone(),
            force_login_ignored_urls: config.ignored.forcelogin.urls.clone(),
            config_bff_url: String::new(), // Resolved via Nacos at runtime
            user_provider_url: String::new(),
        }),
        priority: 10,
        scope: PluginScope::Global,
    });

    // Auth (priority 100)
    plugins.push(PluginInstance {
        plugin: Box::new(app_plugins::auth::AuthPlugin::new(
            shared.clone(),
            config.ignored.auth.urls.clone(),
        )),
        priority: 100,
        scope: PluginScope::Global,
    });

    // Phase 2: Pre-Route

    // Timezone (priority 8)
    plugins.push(PluginInstance {
        plugin: Box::new(app_plugins::timezone::TimezonePlugin {
            gmt_map: config.timezone.gmt.clone(),
        }),
        priority: 8,
        scope: PluginScope::Global,
    });

    // Phase 3: Pre-Proxy

    // Sign (priority 20)
    let sign_private_key = if !config.safety.sign.key_pair.private_key.is_empty() {
        config.safety.sign.key_pair.private_key.clone()
    } else {
        config.safety.app.private_key.clone()
    };
    plugins.push(PluginInstance {
        plugin: Box::new(app_plugins::sign::SignPlugin {
            white_list: config.safety.sign.white_list.clone(),
            expire_minutes: config.safety.sign.expire_minutes,
            default_private_key: sign_private_key,
            app_key_config: config.safety.app.clone(),
        }),
        priority: 20,
        scope: PluginScope::Global,
    });

    // Phase 5: Response (run in reverse priority order)

    // I18n (priority 300)
    let i18n_messages = app_plugins::i18n::I18nPlugin::from_dir(i18n_dir);
    plugins.push(PluginInstance {
        plugin: Box::new(i18n_messages),
        priority: 300,
        scope: PluginScope::Global,
    });

    // Encrypt (priority 400)
    plugins.push(PluginInstance {
        plugin: Box::new(app_plugins::encrypt::EncryptPlugin {
            white_list: config.encrypt.white_list.clone(),
            profile: profile.to_string(),
        }),
        priority: 400,
        scope: PluginScope::Global,
    });

    // Builtin: Logging (priority 900)
    plugins.push(PluginInstance {
        plugin: Box::new(iongate_plugin::builtin::logging::LoggingPlugin::default()),
        priority: 900,
        scope: PluginScope::Global,
    });

    let pipeline = Pipeline::new(plugins);
    tracing::info!("plugin pipeline assembled");
    pipeline
}

/// Convert a Spring Gateway path pattern to an iongate RoutePredicate.
///
/// Rules:
/// - `/api/**`                → PathPrefix("/api/")     (any sub-path)
/// - `/topic/*/feed`          → PathPattern(...)         (single-segment wildcard)
/// - `/api/user/email/login`  → PathExact(...)           (no wildcard = exact)
/// - `/api/user/fcm/**`       → PathPrefix("/api/user/fcm/")
fn spring_path_to_predicate(path: &str) -> RoutePredicate {
    let clean = path.trim();

    if clean.ends_with("/**") {
        // Trailing ** = prefix match (strip /**)
        let prefix = clean.trim_end_matches("/**");
        RoutePredicate::PathPrefix(format!("{}/", prefix))
    } else if clean.contains('*') {
        // Contains * but not trailing ** = pattern match
        RoutePredicate::PathPattern(clean.to_string())
    } else {
        // No wildcards = exact match
        RoutePredicate::PathExact(clean.to_string())
    }
}

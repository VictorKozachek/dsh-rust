//! Бинарь `dsh-server`: запуск демона.

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{Context, Result};
use dsh_config::{LoadOptions, load};
use dsh_llm::OpenAiCompatProvider;
use dsh_server::{build_router, state::AppState};
use dsh_tools::{ListDir, ReadFile, ToolPolicy, ToolRegistry, WriteFile};

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut bind = "127.0.0.1:7822".to_owned();
    let mut config_path = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => bind = args.next().context("--bind требует адрес")?,
            "--config" => {
                config_path = Some(std::path::PathBuf::from(
                    args.next().context("--config требует путь")?,
                ))
            }
            other => anyhow::bail!("неизвестный аргумент: {other}"),
        }
    }

    let loaded = load(&LoadOptions::from_process(config_path))?;
    for warning in &loaded.warnings {
        eprintln!("dsh-server: предупреждение: {warning}");
    }
    let config = loaded.config;

    let token_path = config.paths.server_dir.join("token");
    let token = dsh_server::state::load_or_create_token(&token_path)
        .await
        .context("не удалось подготовить токен")?;

    let api_key = config.llm.api_key.expose().to_owned();
    if api_key.is_empty() {
        eprintln!("dsh-server: ключ API не задан — ходы будут завершаться ошибкой провайдера");
    }
    let provider = OpenAiCompatProvider::new(dsh_llm::OpenAiCompatConfig::new(
        config.llm.base_url.clone(),
        api_key,
        config.model.name.clone(),
    ))?;

    let policy = Arc::new(
        ToolPolicy::with_options(
            config.tools.workspace.clone(),
            true,
            config.tools.max_output_bytes,
        )
        .context("не удалось создать политику инструментов")?,
    );
    let mut registry = ToolRegistry::new();
    registry.register(Arc::new(ReadFile::new(policy.clone())));
    registry.register(Arc::new(WriteFile::new(policy.clone())));
    registry.register(Arc::new(ListDir::new(policy)));

    let state = Arc::new(AppState::new(
        config,
        token,
        Arc::new(provider),
        Arc::new(registry),
    ));
    let addr: SocketAddr = bind.parse().context("некорректный --bind")?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!(
        "dsh-server: слушаю http://{addr} (токен: {})",
        token_path.display()
    );
    axum::serve(listener, build_router(state)).await?;
    Ok(())
}

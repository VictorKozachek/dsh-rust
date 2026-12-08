//! Бинарь `dsh-server`: запуск демона.

use std::net::SocketAddr;

use anyhow::{Context, Result};
use dsh_config::{LoadOptions, load};
use dsh_server::serve_with;
use dsh_server::state::load_or_create_token;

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
                ));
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
    let token = load_or_create_token(&token_path)
        .await
        .context("не удалось подготовить токен")?;

    let addr: SocketAddr = bind.parse().context("некорректный --bind")?;
    serve_with(config, token, addr).await
}

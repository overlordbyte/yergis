use std::process::ExitCode;

use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;
use yergis_server::{config::Config, db, serve};

/// `YerGIS`: `PostGIS` uchun ochiq kodli GIS server.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serverni ishga tushirish
    Serve(Box<Config>),
    /// Foydalanuvchi parolini almashtirish va uning sessiyalarini yopish
    ResetPassword {
        #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
        database_url: String,
        username: String,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let outcome = match Cli::parse().command {
        Command::Serve(config) => serve(*config).await,
        Command::ResetPassword { database_url, username } => {
            db::reset_password(&database_url, &username).await.map(|password| {
                println!("{username} uchun yangi parol: {password}");
            })
        }
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}

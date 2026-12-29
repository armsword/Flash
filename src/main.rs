mod cli;

use std::process::ExitCode;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match cli::run().await {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("flash: {}", cli::clean(&format!("{error:#}")));
            ExitCode::FAILURE
        }
    }
}

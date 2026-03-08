mod clockify;

use clockify::{api, client::ClockifyClient};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv()?;
    let api_key = std::env::var("CLOCKIFY_API_KEY")?;
    let client = ClockifyClient::new(api_key);

    let user = api::get_user(&client).await?;
    println!("Logged in as: {} ({})", user.name, user.email);

    Ok(())
}

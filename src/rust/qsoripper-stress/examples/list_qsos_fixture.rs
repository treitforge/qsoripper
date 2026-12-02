//! Client for the isolated large-list HTTP/2 regression test.

use std::{env, error::Error, time::Duration};

use qsoripper_core::proto::qsoripper::services::{
    logbook_service_client::LogbookServiceClient, ListQsosRequest,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1);
    let endpoint = args.next().ok_or("missing fixture endpoint")?;
    let delay_micros: u64 = args.next().ok_or("missing delay")?.parse()?;
    let limit: u32 = args.next().ok_or("missing limit")?.parse()?;

    let mut client = LogbookServiceClient::connect(endpoint).await?;
    let mut stream = client
        .list_qsos(ListQsosRequest {
            limit,
            ..Default::default()
        })
        .await?
        .into_inner();
    let mut count = 0;
    while stream.message().await?.is_some() {
        count += 1;
        if delay_micros != 0 {
            tokio::time::sleep(Duration::from_micros(delay_micros)).await;
        }
    }
    println!("ok count={count} ");
    Ok(())
}

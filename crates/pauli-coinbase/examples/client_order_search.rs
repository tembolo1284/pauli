//! Client order ID search.
//!
//! Offline demonstration:
//! cargo run -p pauli-coinbase --example client_order_search
//!
//! Explicit live read-only search:
//! cargo run -p pauli-coinbase --example client_order_search -- \
//!     --live .env_dev CLIENT_ORDER_ID BTC-USD BUY

use std::error::Error;

use pauli_coinbase::authenticated::ReadOnlyClient;
use pauli_coinbase::history::{HistoricalOrder, History};
use pauli_coinbase::reconciliation::{
    ClientOrderExpectation, ClientOrderSearch, find_client_order,
};
use pauli_core::{ClientOrderId, Side};

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    match arguments.as_slice() {
        [] => offline_demo(),
        [mode, path, client_id, product_id, side] if mode == "--live" => {
            let side = match side.as_str() {
                "BUY" => Side::Buy,
                "SELL" => Side::Sell,
                _ => return Err("side must be BUY or SELL".into()),
            };

            let expected = ClientOrderExpectation::new(
                ClientOrderId::new(client_id.clone())?,
                product_id.clone(),
                side,
            )?;

            let client = ReadOnlyClient::from_env_file(path)?;
            let result = client.find_order_by_client_id(&expected)?;

            print_result(&result);

            println!(
                "Read-only search complete; no orders submitted \
                 or local journal changes made."
            );

            Ok(())
        }
        _ => Err("use no arguments for offline mode, or: \
             --live ENV_FILE CLIENT_ORDER_ID PRODUCT BUY|SELL"
            .into()),
    }
}

fn offline_demo() -> Result<(), Box<dyn Error>> {
    let expected =
        ClientOrderExpectation::new(ClientOrderId::new("demo-client-1")?, "BTC-USD", Side::Buy)?;

    println!("Offline client-ID recovery demonstration");

    let empty = History::from_records("BTC-USD", vec![], vec![])?;

    println!("Scenario: no matching observation");
    print_result(&find_client_order(&empty, &expected)?);

    let matching = demo_order("demo-venue-1", "OPEN");

    let observed = History::from_records("BTC-USD", vec![matching.clone()], vec![])?;

    println!("Scenario: destination accepted the order");
    print_result(&find_client_order(&observed, &expected)?);

    let ambiguous = History::from_records(
        "BTC-USD",
        vec![matching, demo_order("demo-venue-2", "FILLED")],
        vec![],
    )?;

    println!("Scenario: multiple destination orders share the client ID");

    match find_client_order(&ambiguous, &expected) {
        Ok(_) => return Err("ambiguous history was unexpectedly accepted".into()),
        Err(_) => println!("Ambiguous match rejected"),
    }

    println!(
        "Offline demonstration complete; no credentials loaded \
         or network requests sent."
    );

    Ok(())
}

fn demo_order(venue_id: &str, status: &str) -> HistoricalOrder {
    HistoricalOrder {
        order_id: venue_id.to_owned(),
        client_order_id: "demo-client-1".to_owned(),
        product_id: "BTC-USD".to_owned(),
        side: "BUY".to_owned(),
        status: status.to_owned(),
        filled_size: "0".to_owned(),
    }
}

fn print_result(result: &ClientOrderSearch) {
    match result {
        ClientOrderSearch::NoMatch => {
            println!("No match in returned history; submission remains unresolved.");
        }
        ClientOrderSearch::Found(assessment) => {
            println!(
                "Matching destination order found: status={} observation={:?}",
                assessment.order.status, assessment.observed_state,
            );
        }
    }
}

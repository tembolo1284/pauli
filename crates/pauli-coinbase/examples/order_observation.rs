//! Offline recovery assessment by default.
//!
//! Offline:
//! cargo run -p pauli-coinbase --example order_observation
//!
//! Explicit read-only live lookup:
//! cargo run -p pauli-coinbase --example order_observation -- \
//!     --live .env_dev VENUE_ORDER_ID CLIENT_ORDER_ID BTC-USD BUY

use std::error::Error;

use pauli_coinbase::authenticated::ReadOnlyClient;
use pauli_coinbase::history::HistoricalOrder;
use pauli_coinbase::reconciliation::{OrderAssessment, OrderExpectation, assess_order};
use pauli_core::{ClientOrderId, Side};

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    match arguments.as_slice() {
        [] => offline_demo(),
        [mode, path, venue_id, client_id, product_id, side] if mode == "--live" => {
            let side = match side.as_str() {
                "BUY" => Side::Buy,
                "SELL" => Side::Sell,
                _ => return Err("side must be BUY or SELL".into()),
            };

            let expected = OrderExpectation::new(
                venue_id.clone(),
                ClientOrderId::new(client_id.clone())?,
                product_id.clone(),
                side,
            )?;

            let client = ReadOnlyClient::from_env_file(path)?;
            let assessment = client.observe_order(&expected)?;

            print_assessment(&assessment);

            println!("Live read-only lookup complete; no local state changed.");

            Ok(())
        }
        _ => Err("use no arguments for offline mode, or: \
             --live ENV_FILE VENUE_ORDER_ID CLIENT_ORDER_ID PRODUCT BUY|SELL"
            .into()),
    }
}

fn offline_demo() -> Result<(), Box<dyn Error>> {
    let expected = OrderExpectation::new(
        "demo-venue-order-1",
        ClientOrderId::new("demo-client-order-1")?,
        "BTC-USD",
        Side::Buy,
    )?;

    println!("Offline demonstration using fictional destination reports");

    for status in ["PENDING", "OPEN", "CANCELLED", "FILLED", "NEW_STATUS"] {
        let order = HistoricalOrder {
            order_id: expected.venue_order_id().to_owned(),
            client_order_id: expected.client_order_id().to_string(),
            product_id: expected.product_id().to_owned(),
            side: "BUY".to_owned(),
            status: status.to_owned(),
            filled_size: "0.00000400".to_owned(),
        };

        let assessment = assess_order(&expected, order)?;
        print_assessment(&assessment);
    }

    println!(
        "Independent examples complete; no credentials loaded, \
         network requests sent or journal records written."
    );

    Ok(())
}

fn print_assessment(assessment: &OrderAssessment) {
    println!(
        "Destination status={} observation={:?}",
        assessment.order.status, assessment.observed_state,
    );
}

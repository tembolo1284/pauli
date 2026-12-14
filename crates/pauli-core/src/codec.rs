//! Versioned, canonical encoding for replay records.
//!
//! Each record is one ASCII line without its newline terminator.
//! This codec provides structural validation, not corruption detection.
//!
//! Lifecycle validity and contiguous sequencing remain replay concerns.

use std::error::Error;
use std::fmt;

use crate::execution::{ExecutionId, Fill};
use crate::lifecycle::OrderEvent;
use crate::replay::{RecordAction, ReplayRecord};
use crate::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

pub const FORMAT_VERSION: &str = "P1";
pub const MAX_RECORD_BYTES: usize = 1_024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodecError(String);

impl CodecError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for CodecError {}

/// Encodes a record without a trailing newline.
pub fn encode(record: &ReplayRecord) -> Result<String, CodecError> {
    if record.sequence() == 0 {
        return Err(CodecError::new("record sequence must be positive"));
    }

    let mut fields = vec![FORMAT_VERSION.to_owned(), record.sequence().to_string()];

    match record.action() {
        RecordAction::Register(order) => {
            fields.extend([
                "register".to_owned(),
                order.client_order_id().to_string(),
                order.instrument_id().to_string(),
                match order.side() {
                    Side::Buy => "buy",
                    Side::Sell => "sell",
                }
                .to_owned(),
                order.quantity().lots().to_string(),
            ]);

            match order.kind() {
                OrderKind::Market => {
                    fields.extend(["market".to_owned(), "-".to_owned()]);
                }
                OrderKind::Limit { price } => {
                    fields.extend(["limit".to_owned(), price.ticks().to_string()]);
                }
            }

            fields.push(
                match order.time_in_force() {
                    TimeInForce::Day => "day",
                    TimeInForce::GoodTillCancelled => "gtc",
                    TimeInForce::ImmediateOrCancel => "ioc",
                    TimeInForce::FillOrKill => "fok",
                }
                .to_owned(),
            );
        }

        RecordAction::Event {
            client_order_id,
            event,
        } => {
            fields.extend(["event".to_owned(), client_order_id.to_string()]);

            match event {
                OrderEvent::SubmissionStarted => {
                    fields.push("submission_started".to_owned());
                }
                OrderEvent::SubmissionUncertain => {
                    fields.push("submission_uncertain".to_owned());
                }
                OrderEvent::Acknowledged => {
                    fields.push("acknowledged".to_owned());
                }
                OrderEvent::CancelRequested => {
                    fields.push("cancel_requested".to_owned());
                }
                OrderEvent::CancelRejected => {
                    fields.push("cancel_rejected".to_owned());
                }
                OrderEvent::CancelConfirmed => {
                    fields.push("cancel_confirmed".to_owned());
                }
                OrderEvent::Rejected => {
                    fields.push("rejected".to_owned());
                }
                OrderEvent::Execution(fill) => {
                    if fill.client_order_id() != client_order_id {
                        return Err(CodecError::new(
                            "execution order identifier does not match envelope",
                        ));
                    }

                    fields.extend([
                        "execution".to_owned(),
                        fill.execution_id().to_string(),
                        fill.quantity().lots().to_string(),
                        fill.price().ticks().to_string(),
                    ]);
                }
            }
        }
    }

    let line = fields.join("|");

    if line.len() > MAX_RECORD_BYTES {
        return Err(CodecError::new("record exceeds maximum length"));
    }

    Ok(line)
}

/// Decodes one canonical record without a newline terminator.
///
/// Re-encoding verifies canonical numeric spellings and exact fields.
pub fn decode(line: &str) -> Result<ReplayRecord, CodecError> {
    if line.len() > MAX_RECORD_BYTES {
        return Err(CodecError::new("record exceeds maximum length"));
    }

    if !line.is_ascii() || line.bytes().any(|byte| byte.is_ascii_control()) {
        return Err(CodecError::new(
            "record must contain ASCII without control characters",
        ));
    }

    let mut fields = line.split('|');

    if next(&mut fields)? != FORMAT_VERSION {
        return Err(CodecError::new("unsupported record version"));
    }

    let sequence = number(next(&mut fields)?)?;

    let action = match next(&mut fields)? {
        "register" => {
            let client_order_id = ClientOrderId::new(next(&mut fields)?).map_err(invalid)?;

            let instrument_id = InstrumentId::new(next(&mut fields)?).map_err(invalid)?;

            let side = match next(&mut fields)? {
                "buy" => Side::Buy,
                "sell" => Side::Sell,
                _ => return Err(CodecError::new("invalid order side")),
            };

            let quantity = Quantity::new(number(next(&mut fields)?)?).map_err(invalid)?;

            let kind_tag = next(&mut fields)?;
            let price_token = next(&mut fields)?;

            let kind = match kind_tag {
                "market" if price_token == "-" => OrderKind::Market,
                "limit" => OrderKind::Limit {
                    price: PriceTicks::new(number(price_token)?).map_err(invalid)?,
                },
                _ => return Err(CodecError::new("invalid order kind or price")),
            };

            let time_in_force = match next(&mut fields)? {
                "day" => TimeInForce::Day,
                "gtc" => TimeInForce::GoodTillCancelled,
                "ioc" => TimeInForce::ImmediateOrCancel,
                "fok" => TimeInForce::FillOrKill,
                _ => return Err(CodecError::new("invalid time in force")),
            };

            RecordAction::Register(NewOrder::new(
                client_order_id,
                instrument_id,
                side,
                quantity,
                kind,
                time_in_force,
            ))
        }

        "event" => {
            let client_order_id = ClientOrderId::new(next(&mut fields)?).map_err(invalid)?;

            let event = match next(&mut fields)? {
                "submission_started" => OrderEvent::SubmissionStarted,
                "submission_uncertain" => OrderEvent::SubmissionUncertain,
                "acknowledged" => OrderEvent::Acknowledged,
                "cancel_requested" => OrderEvent::CancelRequested,
                "cancel_rejected" => OrderEvent::CancelRejected,
                "cancel_confirmed" => OrderEvent::CancelConfirmed,
                "rejected" => OrderEvent::Rejected,
                "execution" => {
                    let execution_id = ExecutionId::new(next(&mut fields)?).map_err(invalid)?;

                    let quantity = Quantity::new(number(next(&mut fields)?)?).map_err(invalid)?;

                    let price = PriceTicks::new(number(next(&mut fields)?)?).map_err(invalid)?;

                    OrderEvent::Execution(Fill::new(
                        client_order_id.clone(),
                        execution_id,
                        quantity,
                        price,
                    ))
                }
                _ => return Err(CodecError::new("invalid event kind")),
            };

            RecordAction::Event {
                client_order_id,
                event,
            }
        }

        _ => return Err(CodecError::new("invalid record action")),
    };

    if fields.next().is_some() {
        return Err(CodecError::new("unexpected trailing fields"));
    }

    let record = ReplayRecord::new(sequence, action);

    if encode(&record)? != line {
        return Err(CodecError::new("record is not canonically encoded"));
    }

    Ok(record)
}

fn next<'a>(fields: &mut impl Iterator<Item = &'a str>) -> Result<&'a str, CodecError> {
    fields
        .next()
        .ok_or_else(|| CodecError::new("missing record field"))
}

fn number(value: &str) -> Result<u64, CodecError> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(CodecError::new("expected unsigned decimal integer"));
    }

    value
        .parse()
        .map_err(|_| CodecError::new("integer exceeds u64 range"))
}

fn invalid(error: impl fmt::Display) -> CodecError {
    CodecError::new(error.to_string())
}

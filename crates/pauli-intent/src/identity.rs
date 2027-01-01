//! Proposal, leg and destination portfolio identity.
//!
//! Portfolio identity is syntactically validated only. A future
//! authenticated integration must verify the API key's portfolio.

use pauli_core::ClientOrderId;

use crate::{IntentError, failure};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionIdentity {
    proposal_id: ClientOrderId,
    leg_id: ClientOrderId,
    portfolio_id: String,
}

impl ExecutionIdentity {
    pub fn new(proposal_id: &str, leg_id: &str, portfolio_id: &str) -> Result<Self, IntentError> {
        let proposal_id =
            ClientOrderId::new(proposal_id).map_err(|error| failure(error.to_string()))?;

        let leg_id = ClientOrderId::new(leg_id).map_err(|error| failure(error.to_string()))?;

        if !valid_uuid(portfolio_id) {
            return Err(failure(
                "portfolio ID must use canonical lowercase UUID syntax",
            ));
        }

        Ok(Self {
            proposal_id,
            leg_id,
            portfolio_id: portfolio_id.to_owned(),
        })
    }

    pub fn proposal_id(&self) -> &ClientOrderId {
        &self.proposal_id
    }

    pub fn leg_id(&self) -> &ClientOrderId {
        &self.leg_id
    }

    pub fn portfolio_id(&self) -> &str {
        &self.portfolio_id
    }
}

pub(crate) fn valid_uuid(value: &str) -> bool {
    if value.len() != 36 {
        return false;
    }

    value.bytes().enumerate().all(|(index, byte)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            byte == b'-'
        } else {
            byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')
        }
    })
}

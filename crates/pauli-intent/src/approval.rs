//! Approval record contract for a future trusted risk integration.
//!
//! This record is not cryptographically authenticated.
//! Construction must eventually sit behind an authenticated riskrt
//! boundary. It is currently suitable for offline contract tests.
//!
//! Approval consumption, revocation and replay protection are not
//! implemented.

use pauli_core::ClientOrderId;

use crate::intent::{IntentFingerprint, OrderIntent};
use crate::{IntentError, failure};

const MAX_APPROVAL_LIFETIME_SECONDS: u64 = 300;

#[derive(Debug, Clone)]
pub struct RiskApproval {
    approval_id: ClientOrderId,
    fingerprint: IntentFingerprint,
    issued_at: u64,
    expires_at: u64,
}

impl RiskApproval {
    /// Accepts an approval asserted by a trusted caller.
    ///
    /// This method does not contact or authenticate riskrt.
    pub fn from_trusted_service(
        approval_id: ClientOrderId,
        fingerprint: IntentFingerprint,
        issued_at: u64,
        expires_at: u64,
    ) -> Result<Self, IntentError> {
        let lifetime = expires_at
            .checked_sub(issued_at)
            .ok_or_else(|| failure("approval expiry precedes issuance"))?;

        if lifetime == 0 || lifetime > MAX_APPROVAL_LIFETIME_SECONDS {
            return Err(failure(
                "approval lifetime must be between 1 and 300 seconds",
            ));
        }

        Ok(Self {
            approval_id,
            fingerprint,
            issued_at,
            expires_at,
        })
    }

    pub fn approval_id(&self) -> &ClientOrderId {
        &self.approval_id
    }

    pub fn expires_at(&self) -> u64 {
        self.expires_at
    }

    pub fn validate(&self, intent: &OrderIntent, now: u64) -> Result<(), IntentError> {
        if self.fingerprint != intent.fingerprint() {
            return Err(failure("approval does not match the exact intent"));
        }

        if now < self.issued_at {
            return Err(failure("approval is not yet valid"));
        }

        if now >= self.expires_at {
            return Err(failure("approval has expired"));
        }

        Ok(())
    }
}

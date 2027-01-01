//! Checked fixed-decimal arithmetic for preflight calculations.
//!
//! Inputs support at most 18 fractional places.
//! Products and fee-buffer calculations may require up to 40.
//!
//! Overflow returns an error. No floating-point arithmetic or rounding
//! is used.

use std::cmp::Ordering;
use std::fmt;

use pauli_core::instrument::DecimalIncrement;

use crate::{IntentError, failure};

const MAX_INPUT_SCALE: u32 = 18;
const MAX_ARITHMETIC_SCALE: u32 = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExactDecimal {
    coefficient: u128,
    scale: u32,
}

impl ExactDecimal {
    pub fn parse(value: &str) -> Result<Self, IntentError> {
        if value.is_empty() || value.len() > 64 {
            return Err(failure("invalid decimal length"));
        }

        let (whole, fraction) = match value.split_once('.') {
            Some((whole, fraction)) => {
                if fraction.is_empty() {
                    return Err(failure("empty decimal fraction"));
                }
                (whole, fraction)
            }
            None => (value, ""),
        };

        if whole.is_empty()
            || fraction.len() > MAX_INPUT_SCALE as usize
            || !whole.bytes().all(|byte| byte.is_ascii_digit())
            || !fraction.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(failure("invalid unsigned fixed decimal"));
        }

        let mut coefficient = 0_u128;

        for byte in whole.bytes().chain(fraction.bytes()) {
            coefficient = coefficient
                .checked_mul(10)
                .and_then(|value| value.checked_add(u128::from(byte - b'0')))
                .ok_or_else(|| failure("decimal coefficient overflow"))?;
        }

        Self::new(coefficient, fraction.len() as u32)
    }

    pub fn from_units(count: u64, increment: DecimalIncrement) -> Result<Self, IntentError> {
        Self::new(
            u128::from(count) * u128::from(increment.atoms()),
            increment.scale(),
        )
    }

    /// Whole increments available in a nonnegative exact quantity.
    /// Dust is rounded down, never made available as an extra lot.
    pub fn floor_units(self, increment: DecimalIncrement) -> Result<u64, IntentError> {
        let scale = self.scale.max(increment.scale());
        let numerator = align(self.coefficient, scale - self.scale)?;
        let denominator = align(u128::from(increment.atoms()), scale - increment.scale())?;
        u64::try_from(numerator / denominator)
            .map_err(|_| failure("whole increment count exceeds u64"))
    }

    pub fn is_zero(self) -> bool {
        self.coefficient == 0
    }

    /// Whole steps below and above the amount, inclusive at exact multiples.
    pub(crate) fn ratio_bounds(self, step: Self) -> Result<(u64, u64), IntentError> {
        if step.is_zero() {
            return Err(failure("zero unit value"));
        }
        let scale = self.scale.max(step.scale);
        let n = align(self.coefficient, scale - self.scale)?;
        let d = align(step.coefficient, scale - step.scale)?;
        let count = |x| u64::try_from(x).map_err(|_| failure("lot count overflow"));
        Ok((count(n / d)?, count(n.div_ceil(d))?))
    }

    pub fn checked_add(self, other: Self) -> Result<Self, IntentError> {
        let scale = self.scale.max(other.scale);
        let left = align(self.coefficient, scale - self.scale)?;
        let right = align(other.coefficient, scale - other.scale)?;
        let sum = left
            .checked_add(right)
            .ok_or_else(|| failure("decimal addition overflow"))?;
        Self::new(sum, scale)
    }

    /// Exact nonnegative difference; a deficit is an error, not zero.
    pub fn checked_sub(self, other: Self) -> Result<Self, IntentError> {
        let scale = self.scale.max(other.scale);
        let left = align(self.coefficient, scale - self.scale)?;
        let right = align(other.coefficient, scale - other.scale)?;
        let difference = left
            .checked_sub(right)
            .ok_or_else(|| failure("negative decimal difference"))?;
        Self::new(difference, scale)
    }

    pub fn checked_mul(self, other: Self) -> Result<Self, IntentError> {
        let coefficient = self
            .coefficient
            .checked_mul(other.coefficient)
            .ok_or_else(|| failure("decimal multiplication overflow"))?;

        let scale = self
            .scale
            .checked_add(other.scale)
            .ok_or_else(|| failure("decimal scale overflow"))?;

        Self::new(coefficient, scale)
    }

    /// Adds a proportional buffer exactly.
    ///
    /// For example, 100 basis points produces value * 1.01.
    /// This does not establish the destination's actual fee rate.
    pub fn with_buffer(self, basis_points: u32) -> Result<Self, IntentError> {
        let multiplier = 10_000_u128 + u128::from(basis_points);

        let coefficient = self
            .coefficient
            .checked_mul(multiplier)
            .ok_or_else(|| failure("buffer calculation overflow"))?;

        Self::new(coefficient, self.scale + 4)
    }

    pub fn compare(self, other: Self) -> Result<Ordering, IntentError> {
        if self.is_zero() || other.is_zero() {
            return Ok(self.coefficient.cmp(&other.coefficient));
        }

        let scale = self.scale.max(other.scale);

        let left = align(self.coefficient, scale - self.scale)?;
        let right = align(other.coefficient, scale - other.scale)?;

        Ok(left.cmp(&right))
    }

    fn new(mut coefficient: u128, mut scale: u32) -> Result<Self, IntentError> {
        if coefficient == 0 {
            return Ok(Self {
                coefficient: 0,
                scale: 0,
            });
        }

        while scale > 0 && coefficient % 10 == 0 {
            coefficient /= 10;
            scale -= 1;
        }

        if scale > MAX_ARITHMETIC_SCALE {
            return Err(failure("decimal arithmetic scale exceeded"));
        }

        Ok(Self { coefficient, scale })
    }
}

impl fmt::Display for ExactDecimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits = self.coefficient.to_string();
        let scale = self.scale as usize;

        if scale == 0 {
            return f.write_str(&digits);
        }

        if digits.len() > scale {
            let split = digits.len() - scale;
            write!(f, "{}.{}", &digits[..split], &digits[split..])
        } else {
            write!(f, "0.{}{}", "0".repeat(scale - digits.len()), digits)
        }
    }
}

fn align(coefficient: u128, places: u32) -> Result<u128, IntentError> {
    let factor = 10_u128
        .checked_pow(places)
        .ok_or_else(|| failure("decimal alignment overflow"))?;

    coefficient
        .checked_mul(factor)
        .ok_or_else(|| failure("decimal alignment overflow"))
}

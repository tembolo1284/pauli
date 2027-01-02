//! Append-only paper evidence paired with a caller-supplied risk assessment.
//! No approval or transport. Recovery requires the original inputs.
#[cfg(unix)]
pub mod cash;
use super::*;

pub struct Observation<'a> {
    pub sample: &'a Sample,
    pub risk: Value,
}
pub enum Step {
    Reserve,
    Consume,
    Recover,
}

impl Sample {
    pub fn paper_amounts(&self) -> R<(u64, u64)> {
        self.review()?;
        Ok((WIRE, HOLD))
    }
}

impl Observation<'_> {
    fn body(&self, prior: Option<&Sample>, parent: Option<&str>) -> R<Value> {
        let mut body = self.sample.record(prior)?;
        body["schema"] = json!("pauli.paper-btc-portfolio.v1");
        body["parent"] = json!(parent);
        body["portfolio_review"] = self.risk.clone();
        Ok(body)
    }
}

fn verify(path: &Path, record: &Value) -> R<()> {
    let expected = serde_json::to_vec_pretty(record).map_err(err)?;
    if expected.len() > crate::MAX_FILE_BYTES || !path.symlink_metadata().map_err(err)?.is_file() {
        return Err(failure("invalid portfolio rehearsal file"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(err)?
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes != expected {
        return Err(failure("portfolio rehearsal evidence mismatch"));
    }
    Ok(())
}

/// Use the original paths so v1 and portfolio-bound drills cannot be mixed.
pub fn apply(
    root: &Path,
    first: Observation<'_>,
    fresh: Option<Observation<'_>>,
    step: Step,
) -> R<Receipt> {
    let _lease = PortfolioLease::acquire(root, SCOPE)?;
    let held = root.join(FIRST);
    let used = root.join(SECOND);
    let body = first.body(None, None)?;
    let binding = hash_value(&body)?;
    let initial = envelope(body)?;
    if fresh.is_none()
        && !matches!(used.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
    {
        return Err(failure("use record requires both observations"));
    }
    match (&step, &fresh) {
        (Step::Reserve, None) => write_new(&held, &initial)?,
        (Step::Reserve, Some(_)) | (Step::Consume, None) => {
            return Err(failure("wrong observation count"));
        }
        _ => (),
    }
    verify(&held, &initial)?;
    if let Some(next) = &fresh {
        let record = envelope(next.body(Some(first.sample), Some(&binding))?)?;
        if matches!(step, Step::Consume) {
            write_new(&used, &record)?
        }
        verify(&used, &record)?;
    }
    Ok(Receipt {
        binding,
        held_cents: HOLD,
        consumed: fresh.is_some(),
    })
}

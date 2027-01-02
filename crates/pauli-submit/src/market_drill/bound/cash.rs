//! One fixed paper cash slot. The adapter reconstructs both risk reviews
//! before trusting a saved record. No exchange or production ledger access.
pub mod settlement;
use super::*;
use std::{
    fs::{DirBuilder, File},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::PathBuf,
};

const DIR: &str = "btc-market-cash-v1";
const HELD: &str = "hold.checkpoint";
const USED: &str = "use.checkpoint";

pub struct Ledger {
    root: PathBuf,
    location: String,
    creating: bool,
    _lease: PortfolioLease,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Balance {
    pub journal: Receipt,
    pub opening_cents: u64,
    pub free_cents: u64,
    pub tip: String,
}

fn present(path: &Path) -> R<bool> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(err(e)),
        Ok(m)
            if m.is_file()
                && m.nlink() == 1
                && m.mode() & 0o077 == 0
                && m.len() <= crate::MAX_FILE_BYTES as u64 =>
        {
            Ok(true)
        }
        Ok(_) => Err(failure("unsafe paper ledger file")),
    }
}

impl Ledger {
    /// A new directory permanently claims the single paper slot. An empty
    /// existing directory is an interrupted claim, never a fresh portfolio.
    pub fn create(parent: &Path) -> R<Self> {
        Self::lock(parent, true, false)
    }
    pub fn open(parent: &Path) -> R<Self> {
        Self::lock(parent, false, false)
    }

    fn lock(parent: &Path, creating: bool, closing: bool) -> R<Self> {
        let m = parent.symlink_metadata().map_err(err)?;
        if !m.is_dir() || m.mode() & 0o022 != 0 {
            return Err(failure("trusted paper portfolio directory required"));
        }
        let parent = parent.canonicalize().map_err(err)?;
        let root = parent.join(DIR);
        if creating {
            DirBuilder::new().mode(0o700).create(&root).map_err(err)?;
            File::open(&parent)
                .and_then(|f| f.sync_all())
                .map_err(err)?;
        }
        let meta = root.symlink_metadata().map_err(err)?;
        if !meta.is_dir() || meta.mode() & 0o077 != 0 {
            return Err(failure("private paper ledger directory required"));
        }
        let location = hash_value(&json!([
            "pauli.paper.cash.v1",
            SCOPE,
            root.to_str().ok_or_else(|| failure("invalid paper path"))?
        ]))?;
        let lock = format!("{}.lock", hash_value(&json!(["coinbase-spot", SCOPE]))?);
        if present(&root.join(&lock))? == creating {
            return Err(failure("unexpected paper lease state"));
        }
        let lease = PortfolioLease::acquire(&root, SCOPE)?;
        for entry in fs::read_dir(&root).map_err(err)? {
            let e = entry.map_err(err)?;
            let name = e.file_name();
            let known =
                name == lock.as_str() || [FIRST, HELD, SECOND, USED].iter().any(|n| name == *n);
            if !(known || closing && settlement::known(&name)) {
                return Err(failure("unrecognized or interrupted paper ledger write"));
            }
            if !present(&e.path())? {
                return Err(failure("missing paper ledger file"));
            }
        }
        Ok(Self {
            root,
            location,
            creating,
            _lease: lease,
        })
    }

    fn pair(&self, name: &str, seal: &str) -> R<bool> {
        let data = present(&self.root.join(name))?;
        if data != present(&self.root.join(seal))? {
            return Err(failure(
                "incomplete paper checkpoint, reconcile before proceeding",
            ));
        }
        Ok(data)
    }

    /// Untrusted inputs only. Call apply with independently recomputed
    /// observations while retaining this lease to verify the entire state.
    pub fn inputs(&self) -> R<(Value, Option<Value>)> {
        if self.creating || !self.pair(FIRST, HELD)? {
            return Err(failure("paper hold required"));
        }
        let initial = crate::read_json(&self.root.join(FIRST))?;
        let used = if self.pair(SECOND, USED)? {
            Some(crate::read_json(&self.root.join(SECOND))?)
        } else {
            None
        };
        Ok((initial, used))
    }

    fn event(
        &self,
        obs: &Observation<'_>,
        prior: Option<(&Sample, &str)>,
        write: bool,
    ) -> R<String> {
        let used = prior.is_some();
        let (file, seal, sequence) = if used {
            (SECOND, USED, 2)
        } else {
            (FIRST, HELD, 1)
        };
        let parent = prior.map(|p| p.1);
        let mut body = obs.body(prior.map(|p| p.0), parent)?;
        let cash = obs.risk["usd_cents"]
            .as_u64()
            .ok_or_else(|| failure("missing cash"))?;
        let free = cash
            .checked_sub(HOLD)
            .ok_or_else(|| failure("paper cash shortfall"))?;
        body["schema"] = json!("pauli.paper-btc-cash.v1");
        body["cash_reservation"] = json!({"location":self.location,"sequence":sequence,
            "currency":"USD","opening_cents":cash,"free_cents":free,"held_cents":HOLD,
            "consumed":used,"released":false,"riskrt_ledger_updated":false});
        let digest = hash_value(&body)?;
        let record = envelope(body)?;
        let checkpoint = json!({"schema":"pauli.paper-btc-checkpoint.v1","sequence":sequence,
           "location":self.location,"parent":parent,"record":digest,"held_cents":HOLD});
        let path = self.root.join(file);
        let marker = self.root.join(seal);
        if write {
            if self.pair(file, seal)? {
                return Err(failure("paper event already committed"));
            }
            // The first publication fences every subsequent attempt. A crash
            // between the two durable writes requires explicit reconciliation.
            write_new(&path, &record)?;
            write_new(&marker, &checkpoint)?;
        }
        verify(&path, &record)?;
        verify(&marker, &checkpoint)?;
        Ok(digest)
    }

    pub fn apply(
        self,
        first: Observation<'_>,
        next: Option<Observation<'_>>,
        step: Step,
    ) -> R<Balance> {
        self.apply_locked(first, next, step)
    }
    fn apply_locked(
        &self,
        first: Observation<'_>,
        next: Option<Observation<'_>>,
        step: Step,
    ) -> R<Balance> {
        let seen = self.pair(SECOND, USED)?;
        let has_hold = self.pair(FIRST, HELD)?;
        match step {
            Step::Reserve if self.creating && !has_hold && !seen && next.is_none() => (),
            Step::Consume if !self.creating && has_hold && !seen && next.is_some() => (),
            Step::Recover if !self.creating && has_hold && seen == next.is_some() => (),
            _ => return Err(failure("paper ledger transition refused")),
        }
        let opening = first.risk["usd_cents"]
            .as_u64()
            .ok_or_else(|| failure("missing opening cash"))?;
        let free = opening
            .checked_sub(HOLD)
            .ok_or_else(|| failure("paper hold exceeds cash"))?;
        let binding = self.event(&first, None, self.creating)?;
        let tip = if let Some(ref fresh) = next {
            if fresh.risk["usd_cents"] != opening {
                return Err(failure("opening cash changed"));
            }
            self.event(
                fresh,
                Some((first.sample, &binding)),
                matches!(step, Step::Consume),
            )?
        } else {
            binding.clone()
        };
        Ok(Balance {
            journal: Receipt {
                binding,
                held_cents: HOLD,
                consumed: next.is_some(),
            },
            opening_cents: opening,
            free_cents: free,
            tip,
        })
    }
}

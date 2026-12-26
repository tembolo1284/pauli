#[path = "support/preview_capture.rs"]
mod evidence;
#[allow(dead_code)]
#[path = "../examples/support/policy_fixture.rs"]
mod fixture;

use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_intent::passive_preview::{self as preview, Controls, Source};
use pauli_riskrt_demo::preview_authorization::{FIXTURE_PORTFOLIO, PreviewAuthorization};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Scratch(std::path::PathBuf);
impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "pauli-preview-risk-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn controls() -> Controls {
    Controls {
        portfolio_id: FIXTURE_PORTFOLIO.into(),
        budget_usd: "100".into(),
        offset_bps: 12,
        ceiling_usd: "47000".into(),
    }
}

#[test]
fn review_requires_exact_digest_controls_and_fixture_provenance() {
    let temp = Scratch::new();
    let path = temp.0.join("diagnostic.json");
    let mut c = evidence::capture(controls()).unwrap();
    let digest = preview::save(&path, &c).unwrap();
    assert!(PreviewAuthorization::load(&path, &digest, &controls()).is_ok());
    assert!(PreviewAuthorization::load(&path, "wrong", &controls()).is_err());
    let mut changed = controls();
    changed.budget_usd = "101".into();
    assert!(PreviewAuthorization::load(&path, &digest, &changed).is_err());
    changed = controls();
    changed.offset_bps = 13;
    assert!(PreviewAuthorization::load(&path, &digest, &changed).is_err());
    changed = controls();
    changed.ceiling_usd = "48000".into();
    assert!(PreviewAuthorization::load(&path, &digest, &changed).is_err());
    c.source = Source::ViewOnlyObservation;
    let path2 = temp.0.join("asserted-live.json");
    let digest2 = preview::save(&path2, &c).unwrap();
    assert!(PreviewAuthorization::load(&path2, &digest2, &controls()).is_err());
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    value["record"]["signature_verified"] = serde_json::json!(true);
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    assert!(PreviewAuthorization::load(&path, &digest, &controls()).is_err());
}

#[test]
fn exact_reservation_consumption_and_restart_refusals() {
    let temp = Scratch::new();
    let path = temp.0.join("diagnostic.json");
    let c = evidence::capture(controls()).unwrap();
    let digest = preview::save(&path, &c).unwrap();
    let a = PreviewAuthorization::load(&path, &digest, &controls()).unwrap();
    let (policy, mut snapshot) = fixture::risk();
    snapshot.observed_at = 2;
    for asset in snapshot.assets.values_mut() {
        asset.mark_observed_at = 2;
    }
    let locks = temp.0.join("locks");
    fs::create_dir(&locks).unwrap();
    let lease = PortfolioLease::acquire(&locks, FIXTURE_PORTFOLIO).unwrap();
    let journal = temp.0.join("risk.journal");
    let mut r = DurableReviewer::create(&journal, FIXTURE_PORTFOLIO, 32).unwrap();
    let before = fs::read(&journal).unwrap();
    assert!(a.reserve(&mut r, &lease, &policy, &snapshot, 2199).is_err());
    let mut excess = snapshot.clone();
    excess.available_usd_cents += 1;
    assert!(a.reserve(&mut r, &lease, &policy, &excess, 2200).is_err());
    assert_eq!(before, fs::read(&journal).unwrap());
    let reserved = a.reserve(&mut r, &lease, &policy, &snapshot, 2200).unwrap();
    assert_eq!(reserved["risk"]["reserved_usd_cents"], 9999);
    assert_eq!(reserved["risk"]["risk_state"], "Reserved");
    let before = fs::read(&journal).unwrap();
    assert!(a.reserve(&mut r, &lease, &policy, &snapshot, 2200).is_err());
    assert_eq!(before, fs::read(&journal).unwrap());
    drop(r);
    let mut r = DurableReviewer::recover(&journal, FIXTURE_PORTFOLIO).unwrap();
    assert_eq!(reserved, a.inspect(&r, &lease).unwrap());
    // A different clean preview response, even with the same economics,
    // must not inherit this durable approval.
    let mut other = evidence::capture(controls()).unwrap();
    other.response.preview.preview_id = Some("another-fictional-preview".into());
    let other_path = temp.0.join("other.json");
    let other_digest = preview::save(&other_path, &other).unwrap();
    let other_auth = PreviewAuthorization::load(&other_path, &other_digest, &controls()).unwrap();
    assert!(other_auth.inspect(&r, &lease).is_err());

    let mut market = c.final_market;
    market.book.requested_at_ms += 1000;
    market.book.venue_time_ms += 1000;
    market.book.received_at_ms += 1000;
    let mut context = c.final_context;
    assert!(
        a.consume(
            &mut r,
            &lease,
            &policy,
            &snapshot,
            (&context, &market),
            3200
        )
        .is_err()
    );
    context.product_observed_at = 3;
    context.permissions_observed_at = 3;
    context.balances_observed_at = 3;
    let mut wrong = context.clone();
    wrong.binding.can_trade = true;
    assert!(
        a.consume(&mut r, &lease, &policy, &snapshot, (&wrong, &market), 3200)
            .is_err()
    );
    wrong = context.clone();
    wrong.balances[0].available = "99".into();
    assert!(
        a.consume(&mut r, &lease, &policy, &snapshot, (&wrong, &market), 3200)
            .is_err()
    );
    let mut altered_snapshot = snapshot.clone();
    altered_snapshot.version += 1;
    assert!(
        a.consume(
            &mut r,
            &lease,
            &policy,
            &altered_snapshot,
            (&context, &market),
            3200
        )
        .is_err()
    );
    let mut moved = market.clone();
    moved.book.bid_price = "46917.00".into();
    assert!(
        a.consume(&mut r, &lease, &policy, &snapshot, (&context, &moved), 3200)
            .is_err()
    );
    assert!(
        a.consume(
            &mut r,
            &lease,
            &policy,
            &snapshot,
            (&context, &market),
            7200
        )
        .is_err()
    );
    assert_eq!(before, fs::read(&journal).unwrap());
    let consumed = a
        .consume(
            &mut r,
            &lease,
            &policy,
            &snapshot,
            (&context, &market),
            3200,
        )
        .unwrap();
    assert_eq!(consumed["risk"]["risk_state"], "Consumed");
    assert_eq!(
        consumed["risk"]["binding_id"],
        reserved["risk"]["binding_id"]
    );
    assert_eq!(consumed["trading_authorized"], false);
    assert_eq!(consumed["risk"]["reservation_releases"], 0);
    drop(r);
    let mut r = DurableReviewer::recover(&journal, FIXTURE_PORTFOLIO).unwrap();
    let rebuilt = PreviewAuthorization::load(&path, &digest, &controls()).unwrap();
    assert_eq!(consumed, rebuilt.inspect(&r, &lease).unwrap());
    let before = fs::read(&journal).unwrap();
    assert!(
        rebuilt
            .consume(
                &mut r,
                &lease,
                &policy,
                &snapshot,
                (&context, &market),
                3200
            )
            .is_err()
    );
    assert_eq!(before, fs::read(&journal).unwrap());
}

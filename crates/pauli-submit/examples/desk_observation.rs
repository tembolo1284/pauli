//! View-only account observation for a desk display.
//!
//! live CREDENTIAL_FILE SNAPSHOT_DIR [--watch SECONDS] [--marks PRODUCTS]
//!     [--history PRODUCTS]
//! fixture SNAPSHOT_DIR [--marks] [--history]
//! verify JSON_FILE
//!
//! The live action reads balances with a View-only key and publishes the
//! latest observation for a display to read. It requests no preview,
//! submission, cancellation or transfer, and takes no portfolio lease.
//!
//! With `--marks BTC-USD,ETH-USD` it also publishes the public top of book
//! for those products as a second file. That read uses no key.
//!
//! With `--history BTC-USD,ETH-USD` it also publishes the open orders and
//! recent fills of those products as a third file. That read uses the same
//! View-only key and follows a successful balance observation.
//!
//! A watch does not stop when an observation fails. It reports the failure,
//! leaves the previous file in place and tries again.
//!
//! Each file is replaced on every observation. It is a display aid, not
//! evidence, not a reservation and not permission to trade.

#[allow(dead_code)]
#[path = "pilot_wallet_support/amount.rs"]
mod amount;

#[path = "desk_observation_support/history.rs"]
mod history;

#[path = "desk_observation_support/marks.rs"]
mod marks;

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use amount::{atoms, show};
use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::ReadOnlyClient;
use pauli_coinbase::snapshots::ScopedAccount;
use pauli_submit::now_millis;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const SCHEMA: &str = "pauli.desk-observation.v1";
const VENUE: &str = "coinbase-spot";
const CASH_CURRENCY: &str = "USD";
const NOT_READY: &str = "account is not ready";

const MARKER_FILE: &str = "DESK_SNAPSHOT";
const MARKER_PREFIX: &str = "ferrumdesk-snapshot-v1";
const OUTPUT: &str = "pauli/coinbase-accounts.json";

const MAX_FILE_BYTES: usize = 1024 * 1024;
const MAX_COLLECTION: Duration = Duration::from_secs(15);
const MIN_WATCH_SECONDS: u64 = 10;
/// A watch never gives up. After this many failures in a row it waits
/// longer between attempts, until one succeeds.
const FAILURES_BEFORE_BACKOFF: u32 = 5;
const BACKOFF_SECONDS: u64 = 60;

/// Fictional values for the offline fixture. Nothing here is Coinbase data.
const FIXTURE_PORTFOLIO: &str = "00000000-0000-4000-8000-000000000001";
const FIXTURE_START_MS: u64 = 1_798_300_800_000;
const FIXTURE_END_MS: u64 = 1_798_300_800_750;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Environment {
    Live,
    Fixture,
}

impl Environment {
    fn word(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Fixture => "fixture",
        }
    }

    /// A fixture is never shown as live. Its snapshot is marked paper.
    fn marker(self) -> String {
        let shown = match self {
            Self::Live => "live",
            Self::Fixture => "paper",
        };
        format!("{MARKER_PREFIX} {shown}")
    }
}

fn hash(value: &Value) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value)?)))
}

fn hash_text(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

/// One wallet row. Amounts are the venue's decimal text. The total is the
/// exact sum of available and held.
fn row(account: &ScopedAccount) -> Result<Option<Value>> {
    let available = atoms(&account.available_balance.value)?;
    let held = atoms(&account.hold.value)?;
    let total = available.checked_add(held).ok_or("wallet total overflow")?;

    if total == 0 {
        return Ok(None);
    }

    Ok(Some(json!({
        "currency": account.currency,
        "account_hash": hash_text(&account.uuid),
        "available": account.available_balance.value,
        "held": account.hold.value,
        "total": show(total),
    })))
}

fn valid_currency(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 16
        && value
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

fn sort_rows(rows: &mut [Value]) {
    rows.sort_by(|a, b| {
        let key = |row: &Value| {
            (
                row["currency"].as_str().unwrap_or_default().to_owned(),
                row["account_hash"].as_str().unwrap_or_default().to_owned(),
            )
        };
        key(a).cmp(&key(b))
    });
}

/// Build the observation body from accounts that already passed the
/// portfolio scope check.
fn body(
    environment: Environment,
    portfolio: &str,
    accounts: &[ScopedAccount],
    start_ms: u64,
    end_ms: u64,
) -> Result<Value> {
    if portfolio.is_empty() || start_ms == 0 || end_ms < start_ms {
        return Err("invalid observation identity or clock".into());
    }

    let mut cash = Vec::new();
    let mut positions = Vec::new();
    let mut unreadable = Vec::new();
    let mut zero = 0_u64;
    let mut inactive = 0_u64;

    for account in accounts {
        if account.uuid.is_empty() || account.retail_portfolio_id != portfolio {
            return Err("account outside the observed portfolio".into());
        }

        if !valid_currency(&account.currency) {
            return Err("invalid account currency".into());
        }

        if !account.active {
            inactive += 1;
            continue;
        }

        let amounts = if account.available_balance.currency != account.currency
            || account.hold.currency != account.currency
        {
            Err("balance currency differs from account currency".to_owned())
        } else {
            row(account).map_err(|error| error.to_string())
        };

        // The venue lists wallets it has not made ready for use. One that
        // reads as empty is counted with the other empty wallets. One that
        // holds anything is reported with the venue's amounts, so a display
        // can show it flagged. It is never a cash or position row. One that
        // cannot be read is reported without amounts.
        let entry = match amounts {
            Ok(None) => Ok(None),
            Ok(Some(mut value)) if !account.ready => {
                value["reason"] = json!(NOT_READY);
                unreadable.push(value);
                continue;
            }
            Err(_) if !account.ready => Err(NOT_READY.to_owned()),
            other => other,
        };

        match entry {
            Ok(Some(value)) if account.currency == CASH_CURRENCY => cash.push(value),
            Ok(Some(value)) => positions.push(value),
            Ok(None) => zero += 1,
            Err(reason) => unreadable.push(json!({
                "currency": account.currency,
                "account_hash": hash_text(&account.uuid),
                "reason": reason,
            })),
        }
    }

    sort_rows(&mut cash);
    sort_rows(&mut positions);
    sort_rows(&mut unreadable);

    Ok(json!({
        "environment": environment.word(),
        "venue": VENUE,
        "key_scope": "view-only",
        "portfolio_hash": hash_text(portfolio),
        "observed_start_ms": start_ms,
        "observed_end_ms": end_ms,
        "accounts_observed": accounts.len(),
        "zero_balance_accounts": zero,
        "inactive_accounts": inactive,
        "unreadable_accounts": unreadable,
        "cash_currency": CASH_CURRENCY,
        "cash": cash,
        "positions": positions,
        "accounting_posted": false,
        "trading_authorized": false,
    }))
}

fn envelope(body: Value) -> Result<Value> {
    envelope_as(SCHEMA, body)
}

fn envelope_as(schema: &str, body: Value) -> Result<Value> {
    Ok(json!({
        "schema": schema,
        "body_sha256": hash(&body)?,
        "body": body,
    }))
}

fn count(body: &Value, field: &str) -> Result<u64> {
    body[field]
        .as_u64()
        .ok_or_else(|| format!("missing or invalid {field}").into())
}

fn text<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value[field]
        .as_str()
        .ok_or_else(|| format!("missing or invalid {field}").into())
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn check_rows(body: &Value, field: &str, cash: bool) -> Result<u64> {
    let rows = body[field]
        .as_array()
        .ok_or_else(|| format!("missing {field}"))?;

    for entry in rows {
        let currency = text(entry, "currency")?;
        let total = atoms(text(entry, "total")?)?;
        let sum = atoms(text(entry, "available")?)?
            .checked_add(atoms(text(entry, "held")?)?)
            .ok_or("wallet total overflow")?;

        if !valid_currency(currency)
            || (currency == CASH_CURRENCY) != cash
            || !valid_hash(text(entry, "account_hash")?)
            || total != sum
            || total == 0
        {
            return Err(format!("inconsistent {field} row").into());
        }
    }

    Ok(rows.len() as u64)
}

/// Check the wallets that were reported instead of shown. A wallet that is
/// not ready may carry the venue's amounts: all three or none, adding up,
/// and never those of an empty wallet.
fn check_unreadable(body: &Value) -> Result<u64> {
    let entries = body["unreadable_accounts"]
        .as_array()
        .ok_or("missing unreadable_accounts")?;

    for entry in entries {
        if !valid_currency(text(entry, "currency")?)
            || !valid_hash(text(entry, "account_hash")?)
            || text(entry, "reason")?.is_empty()
        {
            return Err("invalid unreadable account entry".into());
        }

        let given = ["available", "held", "total"]
            .iter()
            .filter(|field| !entry[**field].is_null())
            .count();

        if given == 0 {
            continue;
        }

        let total = atoms(text(entry, "total")?)?;
        let sum = atoms(text(entry, "available")?)?
            .checked_add(atoms(text(entry, "held")?)?)
            .ok_or("wallet total overflow")?;

        if entry["reason"] != NOT_READY || total != sum || total == 0 {
            return Err("inconsistent unreadable account amounts".into());
        }
    }

    Ok(entries.len() as u64)
}

/// Check a saved observation. This establishes internal consistency only,
/// not provenance and not current balances.
fn check(document: &Value) -> Result<()> {
    if document["schema"] != SCHEMA {
        return Err("unsupported observation schema".into());
    }

    let body = &document["body"];

    if document["body_sha256"] != hash(body)? {
        return Err("observation checksum mismatch".into());
    }

    if !matches!(text(body, "environment")?, "live" | "fixture")
        || body["venue"] != VENUE
        || body["key_scope"] != "view-only"
        || body["cash_currency"] != CASH_CURRENCY
        || !valid_hash(text(body, "portfolio_hash")?)
        || body["accounting_posted"] != false
        || body["trading_authorized"] != false
    {
        return Err("unexpected observation scope or authority".into());
    }

    let start = count(body, "observed_start_ms")?;
    let end = count(body, "observed_end_ms")?;

    if start == 0 || end < start {
        return Err("invalid observation clock".into());
    }

    let unreadable = check_unreadable(body)?;

    let listed = check_rows(body, "cash", true)? + check_rows(body, "positions", false)?;

    let explained = listed
        + unreadable
        + count(body, "zero_balance_accounts")?
        + count(body, "inactive_accounts")?;

    if explained != count(body, "accounts_observed")? {
        return Err("account counts do not add up".into());
    }

    Ok(())
}

fn read_document(path: &Path) -> Result<Value> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err("regular observation file required".into());
    }

    let mut bytes = Vec::new();

    File::open(path)?
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;

    if bytes.len() > MAX_FILE_BYTES {
        return Err("oversized observation file".into());
    }

    Ok(serde_json::from_slice(&bytes)?)
}

fn pretty(document: &Value) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(document)?;
    bytes.push(b'\n');

    if bytes.len() > MAX_FILE_BYTES {
        return Err("observation exceeds size limit".into());
    }

    Ok(bytes)
}

fn private_directory(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;

        builder.mode(0o700);
    }

    builder.create(path)?;
    Ok(())
}

/// Accept a new or empty directory, or one this tool marked for the same
/// environment. Never write into anything else.
fn prepare(directory: &Path, environment: Environment) -> Result<()> {
    let marker = directory.join(MARKER_FILE);
    let expected = environment.marker();

    match fs::symlink_metadata(directory) {
        Ok(meta) if !meta.is_dir() => {
            return Err("snapshot path exists and is not a plain directory".into());
        }
        Ok(_) => match fs::read_to_string(&marker) {
            Ok(found) if found.trim() == expected => {}
            Ok(_) => return Err("snapshot directory is marked for another environment".into()),
            Err(_) if fs::read_dir(directory)?.next().is_none() => {}
            Err(_) => return Err("directory is not empty and is not a desk snapshot".into()),
        },
        Err(_) => private_directory(directory)?,
    }

    private_directory(&directory.join("pauli"))?;
    replace(&marker, format!("{expected}\n").as_bytes())
}

/// Write beside the destination, sync, then rename over it, so a reader
/// never sees a partial file.
fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("missing output filename")?;

    let staged = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));

    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        options.mode(0o600);
    }

    let mut file = options.open(&staged)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);

    fs::rename(&staged, path)?;

    #[cfg(unix)]
    File::open(path.parent().ok_or("missing output directory")?)?.sync_all()?;

    Ok(())
}

fn publish(directory: &Path, document: &Value) -> Result<PathBuf> {
    check(document)?;

    let path = directory.join(OUTPUT);
    replace(&path, &pretty(document)?)?;

    Ok(path)
}

fn publish_marks(directory: &Path, document: &Value) -> Result<PathBuf> {
    marks::check(document)?;

    let path = directory.join(marks::OUTPUT);
    replace(&path, &pretty(document)?)?;

    Ok(path)
}

fn publish_history(directory: &Path, document: &Value) -> Result<PathBuf> {
    history::check(document)?;

    let path = directory.join(history::OUTPUT);
    replace(&path, &pretty(document)?)?;

    Ok(path)
}

/// Refuse a credential file that other users can read, before opening it.
fn check_credentials(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;

    if !meta.is_file() {
        return Err("regular credential file required".into());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        if !matches!(meta.permissions().mode() & 0o777, 0o400 | 0o600) {
            return Err("credential file permissions must be 400 or 600".into());
        }
    }

    Ok(())
}

fn observe(credentials: &Path) -> Result<Value> {
    check_credentials(credentials)?;

    let client = ReadOnlyClient::from_env_file(credentials)?;
    let public = PublicClient::new()?;

    let timer = Instant::now();
    let start_ms = now_millis()?;
    let data = client.collect_snapshot(&public, "BTC-USD")?;
    let end_ms = now_millis()?;

    data.validate_scope()?;

    if timer.elapsed() > MAX_COLLECTION {
        return Err("slow balance collection".into());
    }

    envelope(body(
        Environment::Live,
        &data.permissions.portfolio_uuid,
        &data.accounts,
        start_ms,
        end_ms,
    )?)
}

fn fixture_accounts() -> Result<Vec<ScopedAccount>> {
    let account = |uuid: &str, currency: &str, available: &str, held: &str, active: bool| {
        json!({
            "uuid": uuid,
            "retail_portfolio_id": FIXTURE_PORTFOLIO,
            "currency": currency,
            "active": active,
            "ready": true,
            "available_balance": {"value": available, "currency": currency},
            "hold": {"value": held, "currency": currency},
        })
    };

    Ok(serde_json::from_value(json!([
        account("fixture-account-usd", "USD", "1250.75", "25.00", true),
        account("fixture-account-btc", "BTC", "0.01500000", "0", true),
        account(
            "fixture-account-eth",
            "ETH",
            "0.250000000000000000",
            "0.05",
            true
        ),
        account("fixture-account-sol", "SOL", "0", "0", true),
        account("fixture-account-doge", "DOGE", "12.5", "0", false),
    ]))?)
}

fn fixture_document() -> Result<Value> {
    envelope(body(
        Environment::Fixture,
        FIXTURE_PORTFOLIO,
        &fixture_accounts()?,
        FIXTURE_START_MS,
        FIXTURE_END_MS,
    )?)
}

fn summary(document: &Value) -> String {
    let body = &document["body"];
    let rows = |field: &str| body[field].as_array().map_or(0, Vec::len);

    // Not-ready wallets whose amounts were published.
    let flagged = body["unreadable_accounts"].as_array().map_or(0, |entries| {
        entries
            .iter()
            .filter(|entry| entry["total"].is_string())
            .count()
    });

    let mut line = format!(
        "{} accounts observed, {} cash and {} position rows, {} unreadable",
        body["accounts_observed"],
        rows("cash"),
        rows("positions"),
        rows("unreadable_accounts"),
    );

    if flagged > 0 {
        line.push_str(&format!(", {flagged} of them not ready with amounts"));
    }

    line
}

/// Read and publish marks. A failure here is reported and never stops the
/// balance observation.
fn mark(directory: &Path, products: &[String]) {
    let published = marks::observe(products).and_then(|document| {
        let path = publish_marks(directory, &document)?;
        Ok((document, path))
    });

    match published {
        Ok((document, path)) => println!(
            "{} {}: {}",
            now_millis().unwrap_or_default(),
            path.display(),
            marks::summary(&document)
        ),
        Err(error) => eprintln!("marks failed, previous file left in place: {error}"),
    }
}

/// Read and publish open orders and recent fills. A failure here is
/// reported and never stops the balance observation.
fn record(credentials: &Path, directory: &Path, portfolio_hash: &str, products: &[String]) {
    let published = history::observe(credentials, portfolio_hash, products).and_then(|document| {
        let path = publish_history(directory, &document)?;
        Ok((document, path))
    });

    match published {
        Ok((document, path)) => println!(
            "{} {}: {}",
            now_millis().unwrap_or_default(),
            path.display(),
            history::summary(&document)
        ),
        Err(error) => eprintln!("history failed, previous file left in place: {error}"),
    }
}

fn live(
    credentials: &Path,
    directory: &Path,
    watch: Option<u64>,
    products: &[String],
    history_products: &[String],
) -> Result<()> {
    check_credentials(credentials)?;
    prepare(directory, Environment::Live)?;

    let mut failures = 0;

    loop {
        // The portfolio the balances were read from in this cycle.
        let mut portfolio_hash = None;

        match observe(credentials).and_then(|document| {
            let path = publish(directory, &document)?;
            Ok((document, path))
        }) {
            Ok((document, path)) => {
                if failures > 0 {
                    println!(
                        "{} recovered after {failures} failed observations",
                        now_millis()?
                    );
                }
                failures = 0;
                println!(
                    "{} {}: {}",
                    now_millis()?,
                    path.display(),
                    summary(&document)
                );
                portfolio_hash = document["body"]["portfolio_hash"]
                    .as_str()
                    .map(str::to_owned);
            }
            Err(error) => {
                failures += 1;
                eprintln!(
                    "{} observation failed ({failures} in a row), previous file left in place: {error}",
                    now_millis().unwrap_or_default()
                );

                // One observation was asked for and it failed. A watch
                // keeps going: an outage ends, and the display reports the
                // old file as stale until it does.
                if watch.is_none() {
                    return Err("observation failed".into());
                }
            }
        }

        if !products.is_empty() {
            mark(directory, products);
        }

        // History belongs to the portfolio the balances came from, so it is
        // read only after those were read in this cycle.
        if !history_products.is_empty() {
            match &portfolio_hash {
                Some(portfolio) => record(credentials, directory, portfolio, history_products),
                None => eprintln!("history skipped, balances were not read in this cycle"),
            }
        }

        let Some(seconds) = watch else {
            return Ok(());
        };

        std::thread::sleep(Duration::from_secs(pause(seconds, failures)));
    }
}

/// Seconds to wait before the next observation of a watch.
fn pause(seconds: u64, failures: u32) -> u64 {
    if failures >= FAILURES_BEFORE_BACKOFF {
        seconds.max(BACKOFF_SECONDS)
    } else {
        seconds
    }
}

/// Options of the live action: `--watch SECONDS`, `--marks PRODUCTS` and
/// `--history PRODUCTS`, each at most once and in any order.
fn live_options(rest: &[String]) -> Result<(Option<u64>, Vec<String>, Vec<String>)> {
    let mut watch = None;
    let mut products = None;
    let mut history_products = None;
    let mut rest = rest.iter();

    while let Some(flag) = rest.next() {
        let value = rest.next().ok_or("option is missing its value")?;

        match flag.as_str() {
            "--watch" if watch.is_none() => {
                let seconds: u64 = value.parse()?;

                if seconds < MIN_WATCH_SECONDS {
                    return Err("--watch must be at least 10 seconds".into());
                }

                watch = Some(seconds);
            }
            "--marks" if products.is_none() => products = Some(marks::products(value)?),
            "--history" if history_products.is_none() => {
                history_products = Some(history::products(value)?);
            }
            _ => {
                return Err(
                    "expected optional --watch SECONDS, --marks PRODUCTS and --history PRODUCTS"
                        .into(),
                );
            }
        }
    }

    Ok((
        watch,
        products.unwrap_or_default(),
        history_products.unwrap_or_default(),
    ))
}

/// Options of the fixture action: `--marks` and `--history`, each at most
/// once and in either order.
fn fixture_options(rest: &[String]) -> Result<(bool, bool)> {
    let mut with_marks = false;
    let mut with_history = false;

    for flag in rest {
        match flag.as_str() {
            "--marks" if !with_marks => with_marks = true,
            "--history" if !with_history => with_history = true,
            _ => return Err("expected optional --marks and --history".into()),
        }
    }

    Ok((with_marks, with_history))
}

fn run(args: &[String]) -> Result<()> {
    match args {
        [action, file] if action == "verify" => {
            let document = read_document(Path::new(file))?;

            if document["schema"] == marks::SCHEMA {
                marks::check(&document)?;
                println!("Marks verified: {}", marks::summary(&document));
            } else if document["schema"] == history::SCHEMA {
                history::check(&document)?;
                println!("History verified: {}", history::summary(&document));
            } else {
                check(&document)?;
                println!("Observation verified: {}", summary(&document));
            }
        }
        [action, directory, rest @ ..] if action == "fixture" => {
            let (with_marks, with_history) = fixture_options(rest)?;

            let directory = Path::new(directory);
            prepare(directory, Environment::Fixture)?;
            let document = fixture_document()?;
            let path = publish(directory, &document)?;
            println!("Fictional observation written: {}", path.display());

            if with_marks {
                let path = publish_marks(directory, &marks::fixture_document()?)?;
                println!("Fictional marks written: {}", path.display());
            }

            if with_history {
                let path = publish_history(directory, &history::fixture_document()?)?;
                println!("Fictional history written: {}", path.display());
            }
        }
        [action, credentials, directory, rest @ ..] if action == "live" => {
            let (watch, products, history_products) = live_options(rest)?;

            live(
                Path::new(credentials),
                Path::new(directory),
                watch,
                &products,
                &history_products,
            )?;
        }
        _ => {
            return Err(
                "expected live CREDENTIAL_FILE SNAPSHOT_DIR [--watch SECONDS] [--marks PRODUCTS] \
                 [--history PRODUCTS], fixture SNAPSHOT_DIR [--marks] [--history] or \
                 verify JSON_FILE"
                    .into(),
            );
        }
    }

    println!("View-only display aid. No order, preview, transfer or trading authority.");
    Ok(())
}

fn main() -> Result<()> {
    run(&std::env::args().skip(1).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVED: &str = include_str!("../fixtures/desk-observation-v1.json");

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "pauli-desk-observation-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        path
    }

    fn fixture_body() -> Value {
        fixture_document().unwrap()["body"].clone()
    }

    #[test]
    fn fixture_is_byte_identical_to_the_saved_file() {
        let document = fixture_document().unwrap();

        assert_eq!(
            String::from_utf8(pretty(&document).unwrap()).unwrap(),
            SAVED
        );
        check(&serde_json::from_str(SAVED).unwrap()).unwrap();
    }

    #[test]
    fn totals_are_exact_and_empty_or_inactive_wallets_are_only_counted() {
        let body = fixture_body();

        assert_eq!(body["accounts_observed"], 5);
        assert_eq!(body["zero_balance_accounts"], 1);
        assert_eq!(body["inactive_accounts"], 1);
        assert_eq!(body["unreadable_accounts"], json!([]));

        assert_eq!(body["cash"].as_array().unwrap().len(), 1);
        assert_eq!(body["cash"][0]["currency"], "USD");
        assert_eq!(body["cash"][0]["available"], "1250.75");
        assert_eq!(body["cash"][0]["held"], "25.00");
        assert_eq!(body["cash"][0]["total"], "1275.75");

        let positions = body["positions"].as_array().unwrap();
        assert_eq!(positions.len(), 2);
        assert_eq!(positions[0]["currency"], "BTC");
        assert_eq!(positions[0]["total"], "0.015");
        assert_eq!(positions[1]["currency"], "ETH");
        assert_eq!(positions[1]["available"], "0.250000000000000000");
        assert_eq!(positions[1]["total"], "0.3");
    }

    #[test]
    fn identifiers_appear_only_as_hashes() {
        assert!(!SAVED.contains(FIXTURE_PORTFOLIO));
        assert!(!SAVED.contains("fixture-account"));
        assert_eq!(
            fixture_body()["portfolio_hash"],
            hash_text(FIXTURE_PORTFOLIO).as_str()
        );
    }

    #[test]
    fn unreadable_wallet_is_reported_without_hiding_the_others() {
        let mut accounts = fixture_accounts().unwrap();
        accounts[1].available_balance.value = "0.0000000000000000001".into();
        accounts[2].ready = false;

        let body = body(Environment::Live, FIXTURE_PORTFOLIO, &accounts, 10, 20).unwrap();

        assert_eq!(body["positions"], json!([]));
        assert_eq!(body["cash"][0]["total"], "1275.75");

        let unreadable = body["unreadable_accounts"].as_array().unwrap();
        assert_eq!(unreadable.len(), 2);
        assert_eq!(unreadable[0]["currency"], "BTC");
        assert_eq!(unreadable[1]["reason"], "account is not ready");

        // A wallet whose amounts cannot be read publishes none.
        assert_eq!(unreadable[0].as_object().unwrap().len(), 3);

        let document = envelope(body).unwrap();
        check(&document).unwrap();
        assert_eq!(
            summary(&document),
            "5 accounts observed, 1 cash and 0 position rows, 2 unreadable, \
             1 of them not ready with amounts"
        );
    }

    #[test]
    fn not_ready_wallet_with_a_balance_publishes_the_venues_amounts() {
        let mut accounts = fixture_accounts().unwrap();
        accounts[2].ready = false;

        let body = body(Environment::Live, FIXTURE_PORTFOLIO, &accounts, 10, 20).unwrap();

        // The wallet is reported, never listed as a position.
        assert_eq!(body["positions"].as_array().unwrap().len(), 1);
        assert_eq!(body["positions"][0]["currency"], "BTC");
        assert_eq!(
            body["unreadable_accounts"],
            json!([{
                "currency": "ETH",
                "account_hash": hash_text("fixture-account-eth"),
                "reason": "account is not ready",
                "available": "0.250000000000000000",
                "held": "0.05",
                "total": "0.3",
            }])
        );
        check(&envelope(body.clone()).unwrap()).unwrap();

        // A not-ready cash wallet is reported the same way, never as cash.
        accounts[0].ready = false;
        let cash = super::body(Environment::Live, FIXTURE_PORTFOLIO, &accounts, 10, 20).unwrap();
        assert_eq!(cash["cash"], json!([]));
        assert_eq!(cash["unreadable_accounts"][1]["currency"], "USD");
        assert_eq!(cash["unreadable_accounts"][1]["total"], "1275.75");
        check(&envelope(cash).unwrap()).unwrap();

        // Amounts come all together or not at all, must add up, are never
        // those of an empty wallet, and belong to a not-ready wallet only.
        let edits: [fn(&mut Value); 6] = [
            |entry| {
                entry.as_object_mut().unwrap().remove("held");
            },
            |entry| {
                entry.as_object_mut().unwrap().remove("total");
            },
            |entry| entry["total"] = json!("0.31"),
            |entry| entry["total"] = json!(0.3),
            |entry| {
                entry["available"] = json!("0");
                entry["held"] = json!("0");
                entry["total"] = json!("0");
            },
            |entry| entry["reason"] = json!("balance currency differs from account currency"),
        ];

        for (index, edit) in edits.iter().enumerate() {
            let mut edited = body.clone();
            edit(&mut edited["unreadable_accounts"][0]);
            assert!(check(&envelope(edited).unwrap()).is_err(), "edit {index}");
        }

        // An entry without amounts needs a currency, a hash and a reason.
        for field in ["currency", "account_hash", "reason"] {
            let mut edited = body.clone();
            let entry = edited["unreadable_accounts"][0].as_object_mut().unwrap();
            entry.retain(|key, _| !matches!(key.as_str(), "available" | "held" | "total"));
            check(&envelope(edited.clone()).unwrap()).unwrap();

            edited["unreadable_accounts"][0][field] = json!("");
            assert!(check(&envelope(edited).unwrap()).is_err(), "{field}");
        }
    }

    #[test]
    fn not_ready_wallet_is_counted_when_empty_and_reported_when_it_holds_anything() {
        let observe = |accounts: &[ScopedAccount]| {
            let body = body(Environment::Live, FIXTURE_PORTFOLIO, accounts, 10, 20).unwrap();
            check(&envelope(body.clone()).unwrap()).unwrap();
            body
        };

        // The empty SOL wallet stays one of the empty wallets.
        let mut accounts = fixture_accounts().unwrap();
        accounts[3].ready = false;
        let empty = observe(&accounts);
        assert_eq!(empty["unreadable_accounts"], json!([]));
        assert_eq!(empty["zero_balance_accounts"], 1);
        assert_eq!(empty["positions"].as_array().unwrap().len(), 2);

        // A not-ready wallet that holds something is reported with its
        // amounts, never listed as a position.
        accounts[1].ready = false;
        let held = observe(&accounts);
        let unreadable = held["unreadable_accounts"].as_array().unwrap();
        assert_eq!(unreadable.len(), 1);
        assert_eq!(unreadable[0]["currency"], "BTC");
        assert_eq!(unreadable[0]["reason"], "account is not ready");
        assert_eq!(unreadable[0]["available"], "0.01500000");
        assert_eq!(unreadable[0]["held"], "0");
        assert_eq!(unreadable[0]["total"], "0.015");
        assert_eq!(held["positions"].as_array().unwrap().len(), 1);
        assert_eq!(held["positions"][0]["currency"], "ETH");

        // One whose amounts cannot be read is reported as not ready too,
        // without amounts.
        accounts[3].hold.value = "-1".into();
        let unread = observe(&accounts);
        let unreadable = unread["unreadable_accounts"].as_array().unwrap();
        assert_eq!(unreadable.len(), 2);
        assert_eq!(unreadable[1]["currency"], "SOL");
        assert_eq!(unreadable[1]["reason"], "account is not ready");
        assert_eq!(unreadable[1].as_object().unwrap().len(), 3);
        assert_eq!(unread["zero_balance_accounts"], 0);

        // A ready wallet keeps the specific reason.
        let mut accounts = fixture_accounts().unwrap();
        accounts[3].hold.currency = "USD".into();
        let mismatch = observe(&accounts);
        assert_eq!(
            mismatch["unreadable_accounts"][0]["reason"],
            "balance currency differs from account currency"
        );
    }

    #[test]
    fn foreign_portfolio_or_bad_clock_refuses_the_whole_observation() {
        let mut accounts = fixture_accounts().unwrap();

        assert!(body(Environment::Live, FIXTURE_PORTFOLIO, &accounts, 20, 10).is_err());
        assert!(body(Environment::Live, FIXTURE_PORTFOLIO, &accounts, 0, 10).is_err());

        accounts[0].retail_portfolio_id = "another-portfolio".into();
        assert!(body(Environment::Live, FIXTURE_PORTFOLIO, &accounts, 10, 20).is_err());
    }

    #[test]
    fn changed_or_inconsistent_documents_fail_verification() {
        let mut edited = fixture_document().unwrap();
        edited["body"]["cash"][0]["available"] = json!("9999.00");
        assert!(check(&edited).is_err());

        // Re-sealing a changed amount still fails: the total no longer adds up.
        let resealed = envelope(edited["body"].clone()).unwrap();
        assert!(check(&resealed).is_err());

        let mut authority = fixture_body();
        authority["trading_authorized"] = json!(true);
        assert!(check(&envelope(authority).unwrap()).is_err());

        let mut counts = fixture_body();
        counts["accounts_observed"] = json!(4);
        assert!(check(&envelope(counts).unwrap()).is_err());

        let mut misplaced = fixture_body();
        let row = misplaced["positions"][0].clone();
        misplaced["cash"].as_array_mut().unwrap().push(row);
        misplaced["positions"].as_array_mut().unwrap().remove(0);
        assert!(check(&envelope(misplaced).unwrap()).is_err());
    }

    #[test]
    fn fixture_snapshot_is_marked_paper_and_verifies_after_rewrite() {
        let directory = scratch("fixture");

        for _ in 0..2 {
            prepare(&directory, Environment::Fixture).unwrap();
            let path = publish(&directory, &fixture_document().unwrap()).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), SAVED);
            check(&read_document(&path).unwrap()).unwrap();
        }

        assert_eq!(
            fs::read_to_string(directory.join(MARKER_FILE)).unwrap(),
            "ferrumdesk-snapshot-v1 paper\n"
        );
        assert_eq!(fs::read_dir(directory.join("pauli")).unwrap().count(), 1);

        // The same directory can never become a live snapshot.
        assert!(prepare(&directory, Environment::Live).is_err());

        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn unrelated_directory_is_never_written_to() {
        let directory = scratch("unrelated");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("notes.txt"), "keep").unwrap();

        assert!(prepare(&directory, Environment::Live).is_err());
        assert!(prepare(&directory, Environment::Fixture).is_err());
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        assert_eq!(
            fs::read_to_string(directory.join("notes.txt")).unwrap(),
            "keep"
        );

        fs::remove_dir_all(&directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn live_is_refused_before_credentials_are_read_or_anything_is_written() {
        use std::os::unix::fs::PermissionsExt;

        let directory = scratch("credentials");
        fs::create_dir_all(&directory).unwrap();
        let credentials = directory.join("loose.env");
        fs::write(&credentials, "not credentials").unwrap();
        fs::set_permissions(&credentials, fs::Permissions::from_mode(0o644)).unwrap();
        let snapshot = directory.join("snapshot");

        let error = live(&credentials, &snapshot, None, &[], &[])
            .unwrap_err()
            .to_string();
        assert!(error.contains("permissions"), "{error}");
        assert!(!snapshot.exists());

        let missing = live(&directory.join("absent.env"), &snapshot, None, &[], &[]);
        assert!(missing.is_err());
        assert!(!snapshot.exists());

        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn arguments_are_strict() {
        let run =
            |args: &[&str]| run(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>());

        assert!(run(&[]).is_err());
        assert!(run(&["live", ".env_dev"]).is_err());
        assert!(run(&["live", "a", "b", "--watch", "5"]).is_err());
        assert!(run(&["live", "a", "b", "--watch"]).is_err());
        assert!(run(&["live", "a", "b", "--forever", "60"]).is_err());
        assert!(run(&["submit", "a", "b"]).is_err());
        assert!(run(&["fixture", "a", "--marks", "BTC-USD"]).is_err());
        assert!(run(&["fixture", "a", "--watch"]).is_err());
        assert!(run(&["fixture", "a", "--history", "BTC-USD"]).is_err());
        assert!(run(&["fixture", "a", "--history", "--history"]).is_err());
        assert!(run(&["fixture", "a", "--marks", "--marks"]).is_err());
        assert!(run(&["live", "a", "b", "--history"]).is_err());
    }

    #[test]
    fn live_options_are_strict_and_take_either_order() {
        let options = |args: &[&str]| {
            live_options(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
        };

        assert_eq!(options(&[]).unwrap(), (None, vec![], vec![]));
        assert_eq!(
            options(&["--watch", "15"]).unwrap(),
            (Some(15), vec![], vec![])
        );
        assert_eq!(
            options(&["--marks", "ETH-USD,BTC-USD"]).unwrap(),
            (
                None,
                vec!["BTC-USD".to_owned(), "ETH-USD".to_owned()],
                vec![]
            )
        );
        assert_eq!(
            options(&["--marks", "SOL-USD", "--watch", "30"]).unwrap(),
            (Some(30), vec!["SOL-USD".to_owned()], vec![])
        );
        assert_eq!(
            options(&["--watch", "30", "--marks", "SOL-USD"]).unwrap(),
            (Some(30), vec!["SOL-USD".to_owned()], vec![])
        );
        assert_eq!(
            options(&["--history", "ETH-USD,BTC-USD"]).unwrap(),
            (
                None,
                vec![],
                vec!["BTC-USD".to_owned(), "ETH-USD".to_owned()]
            )
        );
        assert_eq!(
            options(&[
                "--history",
                "BTC-USD",
                "--watch",
                "30",
                "--marks",
                "SOL-USD"
            ])
            .unwrap(),
            (
                Some(30),
                vec!["SOL-USD".to_owned()],
                vec!["BTC-USD".to_owned()]
            )
        );

        assert!(options(&["--watch", "9"]).is_err());
        assert!(options(&["--watch"]).is_err());
        assert!(options(&["--marks"]).is_err());
        assert!(options(&["--marks", "btc-usd"]).is_err());
        assert!(options(&["--marks", "BTC-EUR"]).is_err());
        assert!(options(&["--watch", "15", "--watch", "15"]).is_err());
        assert!(options(&["--marks", "BTC-USD", "--marks", "ETH-USD"]).is_err());
        assert!(options(&["--history"]).is_err());
        assert!(options(&["--history", "btc-usd"]).is_err());
        assert!(options(&["--history", "BTC-USD", "--history", "ETH-USD"]).is_err());
        assert!(options(&["--forever", "60"]).is_err());
    }

    #[test]
    fn a_watch_slows_down_after_repeated_failures_and_never_stops() {
        // The asked interval holds while things work or fail briefly.
        for failures in 0..FAILURES_BEFORE_BACKOFF {
            assert_eq!(pause(15, failures), 15);
        }
        // A long outage is retried once a minute, for as long as it lasts.
        for failures in [FAILURES_BEFORE_BACKOFF, 6, 1_000, u32::MAX] {
            assert_eq!(pause(15, failures), BACKOFF_SECONDS);
        }
        // A slower interval is never made faster.
        assert_eq!(pause(300, u32::MAX), 300);
        assert_eq!(pause(BACKOFF_SECONDS, 0), BACKOFF_SECONDS);
    }

    #[test]
    fn fixture_marks_are_written_only_when_asked_and_verify_by_schema() {
        let directory = scratch("fixture-marks");
        let text = |path: &Path| path.to_str().unwrap().to_owned();

        run(&["fixture".to_owned(), text(&directory)]).unwrap();
        assert_eq!(fs::read_dir(directory.join("pauli")).unwrap().count(), 1);

        run(&["fixture".to_owned(), text(&directory), "--marks".to_owned()]).unwrap();
        assert_eq!(fs::read_dir(directory.join("pauli")).unwrap().count(), 2);
        assert_eq!(
            fs::read_to_string(directory.join(MARKER_FILE)).unwrap(),
            "ferrumdesk-snapshot-v1 paper\n"
        );

        let marks_file = directory.join(marks::OUTPUT);
        let balances_file = directory.join(OUTPUT);
        marks::check(&read_document(&marks_file).unwrap()).unwrap();
        run(&["verify".to_owned(), text(&marks_file)]).unwrap();
        run(&["verify".to_owned(), text(&balances_file)]).unwrap();

        // Neither checker accepts the other kind of document.
        assert!(check(&read_document(&marks_file).unwrap()).is_err());
        assert!(marks::check(&read_document(&balances_file).unwrap()).is_err());

        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn fixture_history_is_written_only_when_asked_and_verifies_by_schema() {
        let directory = scratch("fixture-history");
        let text = |path: &Path| path.to_str().unwrap().to_owned();

        run(&["fixture".to_owned(), text(&directory)]).unwrap();
        assert_eq!(fs::read_dir(directory.join("pauli")).unwrap().count(), 1);

        run(&[
            "fixture".to_owned(),
            text(&directory),
            "--history".to_owned(),
            "--marks".to_owned(),
        ])
        .unwrap();
        assert_eq!(fs::read_dir(directory.join("pauli")).unwrap().count(), 3);

        let history_file = directory.join(history::OUTPUT);
        let document = read_document(&history_file).unwrap();
        history::check(&document).unwrap();
        run(&["verify".to_owned(), text(&history_file)]).unwrap();

        // The history is for the portfolio the balances were read from.
        let balances = read_document(&directory.join(OUTPUT)).unwrap();
        assert_eq!(
            document["body"]["portfolio_hash"],
            balances["body"]["portfolio_hash"]
        );

        // No checker accepts another kind of document.
        assert!(check(&document).is_err());
        assert!(marks::check(&document).is_err());
        assert!(history::check(&balances).is_err());
        assert!(history::check(&read_document(&directory.join(marks::OUTPUT)).unwrap()).is_err());

        fs::remove_dir_all(&directory).unwrap();
    }
}

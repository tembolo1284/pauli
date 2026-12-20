#[path = "../examples/paper_execution_support/contract.rs"]
mod contract;

use contract::{
    CANCEL_LOTS, MAKER_LOTS, PRICE_TICKS, TAKER_LOTS,
    verify_maker_working, verify_partial, verify_terminal,
};

use planck_wire::{
    CancelReason, CancelRejected, Canceled, Executed,
    Liquidity, OrderAccepted, RejectCode, VenueMessage,
};

const MAKER_ID: u64 = 101;
const TAKER_ID: u64 = 202;
const MATCH_ID: u64 = 303;

fn maker() -> Vec<VenueMessage> {
    vec![
        VenueMessage::OrderAccepted(OrderAccepted {
            client_order_id: 1,
            order_id: MAKER_ID,
            timestamp: 10,
        }),
        VenueMessage::Executed(Executed {
            liquidity: Liquidity::Maker,
            order_id: MAKER_ID,
            match_id: MATCH_ID,
            price: PRICE_TICKS,
            qty: TAKER_LOTS,
            leaves: CANCEL_LOTS,
            timestamp: 20,
        }),
        VenueMessage::Canceled(Canceled {
            reason: CancelReason::UserRequested,
            order_id: MAKER_ID,
            qty: CANCEL_LOTS,
            timestamp: 30,
        }),
    ]
}

fn taker() -> Vec<VenueMessage> {
    vec![
        VenueMessage::OrderAccepted(OrderAccepted {
            client_order_id: 1,
            order_id: TAKER_ID,
            timestamp: 15,
        }),
        VenueMessage::Executed(Executed {
            liquidity: Liquidity::Taker,
            order_id: TAKER_ID,
            match_id: MATCH_ID,
            price: PRICE_TICKS,
            qty: TAKER_LOTS,
            leaves: 0,
            timestamp: 20,
        }),
    ]
}

fn change_fill(
    reports: &mut [VenueMessage],
    change: impl FnOnce(&mut Executed),
) {
    let VenueMessage::Executed(execution) =
        &mut reports[1]
    else {
        panic!("fictional execution missing");
    };

    change(execution);
}

fn change_cancel(
    reports: &mut [VenueMessage],
    change: impl FnOnce(&mut Canceled),
) {
    let VenueMessage::Canceled(cancelled) =
        &mut reports[2]
    else {
        panic!("fictional cancellation missing");
    };

    change(cancelled);
}

#[test]
fn maker_must_be_accepted_before_taker_submission() {
    let reports = maker();

    assert_eq!(
        verify_maker_working(&reports[..1], 1).unwrap(),
        MAKER_ID,
    );

    assert!(verify_maker_working(&reports[..0], 1).is_err());
    assert!(verify_maker_working(&reports[..2], 1).is_err());
    assert!(verify_maker_working(&reports[..1], 2).is_err());
}

#[test]
fn valid_match_and_terminal_receipt() {
    let maker_reports = maker();
    let taker_reports = taker();

    let trade = verify_partial(
        &maker_reports[..2],
        &taker_reports,
        1,
        1,
    )
    .unwrap();

    assert_eq!(trade.match_id, MATCH_ID);
    assert_eq!(trade.price_ticks, PRICE_TICKS);
    assert_eq!(trade.filled_lots, TAKER_LOTS);

    let evidence = verify_terminal(
        &maker_reports,
        &taker_reports,
        1,
        1,
    )
    .unwrap();

    assert_eq!(evidence.trade, trade);

    assert_eq!(
        evidence.trade.filled_lots + evidence.cancelled_lots,
        MAKER_LOTS,
    );

    let receipt = evidence.receipt();

    assert!(receipt.contains("maker_filled_lots=4\n"));
    assert!(receipt.contains("maker_cancelled_lots=6\n"));
    assert!(receipt.contains("maker_open_lots=0\n"));
    assert!(receipt.contains("taker_open_lots=0\n"));
}

#[test]
fn cross_client_match_id_disagreement_is_rejected() {
    let mut other = taker();

    change_fill(&mut other, |fill| {
        fill.match_id += 1;
    });

    assert!(
        verify_terminal(&maker(), &other, 1, 1)
            .is_err()
    );
}

#[test]
fn price_disagreement_is_rejected() {
    let mut other = taker();

    change_fill(&mut other, |fill| {
        fill.price += 1;
    });

    assert!(
        verify_terminal(&maker(), &other, 1, 1)
            .is_err()
    );
}

#[test]
fn quantity_and_leaves_disagreements_are_rejected() {
    let mut wrong_quantity = taker();

    change_fill(&mut wrong_quantity, |fill| {
        fill.qty -= 1;
    });

    assert!(
        verify_terminal(
            &maker(),
            &wrong_quantity,
            1,
            1,
        )
        .is_err()
    );

    let mut wrong_leaves = maker();

    change_fill(&mut wrong_leaves, |fill| {
        fill.leaves += 1;
    });

    assert!(
        verify_terminal(
            &wrong_leaves,
            &taker(),
            1,
            1,
        )
        .is_err()
    );
}

#[test]
fn liquidity_roles_must_match() {
    let mut other = taker();

    change_fill(&mut other, |fill| {
        fill.liquidity = Liquidity::Maker;
    });

    assert!(
        verify_terminal(&maker(), &other, 1, 1)
            .is_err()
    );
}

#[test]
fn foreign_execution_is_rejected() {
    let mut other = taker();

    change_fill(&mut other, |fill| {
        fill.order_id = MAKER_ID;
    });

    assert!(
        verify_terminal(&maker(), &other, 1, 1)
            .is_err()
    );
}

#[test]
fn cancelled_quantity_and_identity_are_verified() {
    let mut wrong_quantity = maker();

    change_cancel(&mut wrong_quantity, |cancel| {
        cancel.qty -= 1;
    });

    assert!(
        verify_terminal(
            &wrong_quantity,
            &taker(),
            1,
            1,
        )
        .is_err()
    );

    let mut foreign_cancel = maker();

    change_cancel(&mut foreign_cancel, |cancel| {
        cancel.order_id = TAKER_ID;
    });

    assert!(
        verify_terminal(
            &foreign_cancel,
            &taker(),
            1,
            1,
        )
        .is_err()
    );
}

#[test]
fn disconnect_cancellation_does_not_satisfy_contract() {
    let mut reports = maker();

    change_cancel(&mut reports, |cancel| {
        cancel.reason = CancelReason::Disconnected;
    });

    assert!(
        verify_terminal(&reports, &taker(), 1, 1)
            .is_err()
    );
}

#[test]
fn cancellation_rejection_is_not_terminal_confirmation() {
    let mut reports = maker();

    reports[2] =
        VenueMessage::CancelRejected(CancelRejected {
            reason: RejectCode::UnknownOrder,
            order_id: MAKER_ID,
        });

    assert!(
        verify_terminal(&reports, &taker(), 1, 1)
            .is_err()
    );
}

#[test]
fn missing_or_additional_reports_fail_closed() {
    let reports = maker();

    assert!(
        verify_terminal(
            &reports[..2],
            &taker(),
            1,
            1,
        )
        .is_err()
    );

    let mut additional = reports.clone();
    additional.push(reports[2]);

    assert!(
        verify_terminal(
            &additional,
            &taker(),
            1,
            1,
        )
        .is_err()
    );
}

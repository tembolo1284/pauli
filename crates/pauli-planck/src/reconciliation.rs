//! Deterministic projection from durable order registrations
//! and numbered Planck venue reports.
//!
//! A failed reconstruction publishes no reconciled book.

use std::collections::BTreeMap;

use planck_wire::VenueMessage;

use crate::{
    OrderRegistry, PlanckError, ReconciledOrder, RecordedReport, ReportCheckpoint, ReportJournal,
};

#[derive(Debug)]
pub struct ReconciledBook {
    orders: BTreeMap<u64, ReconciledOrder>,
    venue_to_client: BTreeMap<u64, u64>,
    checkpoint: ReportCheckpoint,
}

impl ReconciledBook {
    pub fn rebuild(registry: &OrderRegistry, reports: &ReportJournal) -> Result<Self, PlanckError> {
        registry.validate_reports(reports)?;

        let orders = registry
            .bindings()
            .iter()
            .map(|(client_id, binding)| (*client_id, ReconciledOrder::new(binding.clone())))
            .collect();

        let mut book = Self {
            orders,
            venue_to_client: BTreeMap::new(),
            checkpoint: reports.checkpoint().clone(),
        };

        let mut next_sequence = 1_u64;

        for report in reports.reports() {
            if report.sequence != next_sequence {
                return Err(PlanckError::ReplayGap {
                    expected: next_sequence,
                    received: report.sequence,
                });
            }

            book.apply(report)
                .map_err(|cause| PlanckError::ReportConflict {
                    sequence: report.sequence,
                    cause: Box::new(cause),
                })?;

            next_sequence = next_sequence
                .checked_add(1)
                .ok_or(PlanckError::IdentifierExhausted)?;
        }

        if next_sequence != reports.checkpoint().next_report().get() {
            return Err(PlanckError::ReplayGap {
                expected: next_sequence,
                received: reports.checkpoint().next_report().get(),
            });
        }

        Ok(book)
    }

    pub fn len(&self) -> usize {
        self.orders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.orders.is_empty()
    }

    pub fn checkpoint(&self) -> &ReportCheckpoint {
        &self.checkpoint
    }

    pub fn orders(&self) -> &BTreeMap<u64, ReconciledOrder> {
        &self.orders
    }

    pub fn get(&self, wire_client_id: u64) -> Option<&ReconciledOrder> {
        self.orders.get(&wire_client_id)
    }

    pub fn by_venue_order_id(&self, venue_order_id: u64) -> Option<&ReconciledOrder> {
        let client_id = self.venue_to_client.get(&venue_order_id)?;

        self.orders.get(client_id)
    }

    fn apply(&mut self, record: &RecordedReport) -> Result<(), PlanckError> {
        match record.message {
            VenueMessage::OrderAccepted(report) => {
                if let Some(existing) = self.venue_to_client.get(&report.order_id) {
                    if *existing != report.client_order_id {
                        return Err(PlanckError::InvalidState(
                            "venue order ID belongs to another client order",
                        ));
                    }
                }

                let order = self.order_mut(report.client_order_id, record.sequence)?;

                order.accept(report)?;

                self.venue_to_client
                    .insert(report.order_id, report.client_order_id);
            }

            VenueMessage::OrderRejected(report) => {
                self.order_mut(report.client_order_id, record.sequence)?
                    .reject(report)?;
            }

            VenueMessage::Executed(report) => {
                self.venue_order_mut(report.order_id, record.sequence)?
                    .execute(report)?;
            }

            VenueMessage::Canceled(report) => {
                self.venue_order_mut(report.order_id, record.sequence)?
                    .cancel(report)?;
            }

            VenueMessage::CancelRejected(report) => {
                self.venue_order_mut(report.order_id, record.sequence)?
                    .cancel_rejected(report)?;
            }

            _ => {
                return Err(PlanckError::InvalidState(
                    "control message in execution report stream",
                ));
            }
        }

        Ok(())
    }

    fn order_mut(
        &mut self,
        client_id: u64,
        sequence: u64,
    ) -> Result<&mut ReconciledOrder, PlanckError> {
        let order = self
            .orders
            .get_mut(&client_id)
            .ok_or(PlanckError::InvalidState(
                "report references unregistered client order",
            ))?;

        if sequence < order.binding().first_report() {
            return Err(PlanckError::InvalidState(
                "report predates order registration",
            ));
        }

        Ok(order)
    }

    fn venue_order_mut(
        &mut self,
        venue_order_id: u64,
        sequence: u64,
    ) -> Result<&mut ReconciledOrder, PlanckError> {
        let client_id =
            *self
                .venue_to_client
                .get(&venue_order_id)
                .ok_or(PlanckError::InvalidState(
                    "report references unknown venue order",
                ))?;

        self.order_mut(client_id, sequence)
    }
}

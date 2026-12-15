//! Bounded, single-owner management of orders.
//!
//! Orders are retained after completion to prevent identifier reuse
//! during this manager's lifetime.
//!
//! This implementation is in memory only. Restart-safe uniqueness
//! requires the durable journal planned for the next stage.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::num::NonZeroUsize;

use crate::lifecycle::{ApplyOutcome, LifecycleError, OrderEvent, TrackedOrder};
use crate::{ClientOrderId, NewOrder};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerError {
    DuplicateOrder { client_order_id: ClientOrderId },
    UnknownOrder { client_order_id: ClientOrderId },
    CapacityReached { capacity: usize },
    Lifecycle(LifecycleError),
}

impl fmt::Display for ManagerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateOrder { client_order_id } => {
                write!(f, "order {client_order_id} is already registered")
            }
            Self::UnknownOrder { client_order_id } => {
                write!(f, "order {client_order_id} is not registered")
            }
            Self::CapacityReached { capacity } => {
                write!(f, "order capacity {capacity} has been reached")
            }
            Self::Lifecycle(error) => error.fmt(f),
        }
    }
}

impl Error for ManagerError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Lifecycle(error) => Some(error),
            _ => None,
        }
    }
}

impl From<LifecycleError> for ManagerError {
    fn from(error: LifecycleError) -> Self {
        Self::Lifecycle(error)
    }
}

/// Owns order state for one execution namespace.
///
/// Use separate managers for separate accounts or destinations until
/// an explicit account and destination identity model is introduced.
///
/// Capacity limits retained orders, including completed orders.
/// Execution reports within each order are not separately bounded.
#[derive(Debug, Clone)]
pub struct OrderManager {
    capacity: NonZeroUsize,
    orders: BTreeMap<ClientOrderId, TrackedOrder>,
}

impl OrderManager {
    pub fn new(capacity: NonZeroUsize) -> Self {
        Self {
            capacity,
            orders: BTreeMap::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity.get()
    }

    pub fn len(&self) -> usize {
        self.orders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.orders.is_empty()
    }

    pub fn get(&self, id: &ClientOrderId) -> Option<&TrackedOrder> {
        self.orders.get(id)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&ClientOrderId, &TrackedOrder)> {
        self.orders.iter()
    }

    /// Registers an order without submitting it.
    ///
    /// Even an identical repeated request is rejected. An upstream
    /// caller resolving a timeout must query existing state.
    pub fn register(&mut self, order: NewOrder) -> Result<(), ManagerError> {
        let id = order.client_order_id();

        if self.orders.contains_key(id) {
            return Err(ManagerError::DuplicateOrder {
                client_order_id: id.clone(),
            });
        }

        if self.orders.len() >= self.capacity.get() {
            return Err(ManagerError::CapacityReached {
                capacity: self.capacity.get(),
            });
        }

        self.orders.insert(id.clone(), TrackedOrder::new(order));

        Ok(())
    }

    /// Routes an event to its registered order.
    ///
    /// Lifecycle failures leave that order unchanged.
    pub fn apply(
        &mut self,
        id: &ClientOrderId,
        event: OrderEvent,
    ) -> Result<ApplyOutcome, ManagerError> {
        let tracked = self
            .orders
            .get_mut(id)
            .ok_or_else(|| ManagerError::UnknownOrder {
                client_order_id: id.clone(),
            })?;

        tracked.apply(event).map_err(ManagerError::from)
    }
}

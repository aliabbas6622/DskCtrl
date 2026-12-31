//! Per-task limits for model calls.
//!
//! Reservations account for worst-case output before a request is sent. A
//! successful `commit` replaces that reservation with the provider's reported
//! usage. Costs are estimates based on the standard-tier rates below.

use std::collections::HashMap;
use std::fmt;

use crate::config::ProviderKind;

pub const MAX_TASK_STEPS: u32 = 40;
pub const MAX_TASK_COST_USD: f64 = 0.50;

const TOKENS_PER_MILLION: f64 = 1_000_000.0;

#[derive(Debug, Clone, PartialEq)]
pub enum BudgetError {
    UnknownModel(String),
    StepLimit,
    CostLimit,
    ArithmeticOverflow,
    InvalidReservation,
}

impl fmt::Display for BudgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownModel(model) => {
                write!(f, "no budget pricing is configured for model {model:?}")
            }
            Self::StepLimit => write!(f, "task step limit of {MAX_TASK_STEPS} reached"),
            Self::CostLimit => write!(
                f,
                "task estimated cost limit of ${MAX_TASK_COST_USD:.2} reached"
            ),
            Self::ArithmeticOverflow => write!(f, "task budget arithmetic overflow"),
            Self::InvalidReservation => {
                write!(f, "reservation is unknown or has already been committed")
            }
        }
    }
}

impl std::error::Error for BudgetError {}

#[derive(Debug, Clone, Copy)]
struct Rates {
    input_per_million: f64,
    output_per_million: f64,
}

/// A token handle representing one reserved task step.
#[derive(Debug)]
pub struct Reservation {
    id: u64,
    input_tokens: u64,
    output_token_cap: u64,
    estimated_cost_usd: f64,
}

/// Tracks request steps and estimated model spend for one task.
#[derive(Debug)]
pub struct TaskBudget {
    rates: Rates,
    steps_used: u32,
    committed_cost_usd: f64,
    reservations: HashMap<u64, (u64, u64, f64)>,
    reserved_cost_usd: f64,
    next_id: u64,
}

impl TaskBudget {
    /// Create a budget using the selected provider's published standard rates.
    /// Unknown models still fail closed instead of being treated as free.
    pub(crate) fn new_for_provider(
        provider: ProviderKind,
        model: &str,
    ) -> Result<Self, BudgetError> {
        let rates = match (provider, model) {
            (ProviderKind::Gemini, "gemini-3.5-flash-lite") => Rates {
                input_per_million: 0.30,
                output_per_million: 2.50,
            },
            (ProviderKind::Gemini, "gemini-helium") => Rates {
                input_per_million: 1.50,
                output_per_million: 7.50,
            },
            (ProviderKind::Codex, _) => Rates {
                input_per_million: 0.0,
                output_per_million: 0.0,
            },
            (ProviderKind::OpenAi, "gpt-5.4-mini") => Rates {
                input_per_million: 1.50,
                output_per_million: 9.00,
            },
            (ProviderKind::Anthropic, "claude-sonnet-5-6") => Rates {
                input_per_million: 2.00,
                output_per_million: 10.00,
            },
            (_, other) => return Err(BudgetError::UnknownModel(other.to_owned())),
        };
        Ok(Self::from_rates(rates))
    }

    fn from_rates(rates: Rates) -> Self {
        Self {
            rates,
            steps_used: 0,
            committed_cost_usd: 0.0,
            reservations: HashMap::new(),
            reserved_cost_usd: 0.0,
            next_id: 1,
        }
    }

    /// Reserve one step at the given input size and maximum output size.
    /// Reservations count toward both ceilings immediately.
    pub fn try_reserve(
        &mut self,
        input_tokens: u64,
        output_token_cap: u64,
    ) -> Result<Reservation, BudgetError> {
        let pending =
            u32::try_from(self.reservations.len()).map_err(|_| BudgetError::ArithmeticOverflow)?;
        if self
            .steps_used
            .checked_add(pending)
            .ok_or(BudgetError::ArithmeticOverflow)?
            >= MAX_TASK_STEPS
        {
            return Err(BudgetError::StepLimit);
        }

        let estimate = self.cost_for(input_tokens, output_token_cap)?;
        let total = self
            .committed_cost_usd
            .checked_add_finite(estimate)?
            .checked_add_finite(self.reserved_cost_usd)?;
        if total > MAX_TASK_COST_USD {
            return Err(BudgetError::CostLimit);
        }

        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or(BudgetError::ArithmeticOverflow)?;
        self.reservations
            .insert(id, (input_tokens, output_token_cap, estimate));
        self.reserved_cost_usd = self.reserved_cost_usd.checked_add_finite(estimate)?;
        Ok(Reservation {
            id,
            input_tokens,
            output_token_cap,
            estimated_cost_usd: estimate,
        })
    }

    /// Commit actual provider-reported token usage for a reservation.
    /// Usage is recorded even when it exceeds the reservation or task cost cap,
    /// because the request has already happened; in that case an error is
    /// returned after accounting for it.
    pub fn commit(
        &mut self,
        reservation: Reservation,
        actual_input_tokens: u64,
        actual_output_tokens: u64,
    ) -> Result<(), BudgetError> {
        let Some((reserved_input, reserved_output, reserved_cost)) =
            self.reservations.remove(&reservation.id)
        else {
            return Err(BudgetError::InvalidReservation);
        };
        if reserved_input != reservation.input_tokens
            || reserved_output != reservation.output_token_cap
            || reserved_cost != reservation.estimated_cost_usd
        {
            self.reservations.insert(
                reservation.id,
                (reserved_input, reserved_output, reserved_cost),
            );
            return Err(BudgetError::InvalidReservation);
        }

        self.reserved_cost_usd = (self.reserved_cost_usd - reserved_cost).max(0.0);
        let actual_cost = self.cost_for(actual_input_tokens, actual_output_tokens)?;
        self.committed_cost_usd = self.committed_cost_usd.checked_add_finite(actual_cost)?;
        self.steps_used = self
            .steps_used
            .checked_add(1)
            .ok_or(BudgetError::ArithmeticOverflow)?;
        let is_free_subscription =
            self.rates.input_per_million == 0.0 && self.rates.output_per_million == 0.0;
        if !is_free_subscription
            && (actual_input_tokens > reserved_input
                || actual_output_tokens > reserved_output
                || self.committed_cost_usd + self.reserved_cost_usd > MAX_TASK_COST_USD)
        {
            return Err(BudgetError::CostLimit);
        }
        Ok(())
    }

    /// Committed cost only; pending reservations are excluded.
    pub fn cost_usd(&self) -> f64 {
        self.committed_cost_usd
    }

    fn cost_for(&self, input_tokens: u64, output_tokens: u64) -> Result<f64, BudgetError> {
        let input_cost = input_tokens as f64 * self.rates.input_per_million / TOKENS_PER_MILLION;
        let output_cost = output_tokens as f64 * self.rates.output_per_million / TOKENS_PER_MILLION;
        let result = input_cost + output_cost;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(BudgetError::ArithmeticOverflow)
        }
    }
}

trait CheckedFloatAdd {
    fn checked_add_finite(self, rhs: f64) -> Result<f64, BudgetError>;
}

impl CheckedFloatAdd for f64 {
    fn checked_add_finite(self, rhs: f64) -> Result<f64, BudgetError> {
        let value = self + rhs;
        if value.is_finite() {
            Ok(value)
        } else {
            Err(BudgetError::ArithmeticOverflow)
        }
    }
}

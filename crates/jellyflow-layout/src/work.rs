use crate::LayoutError;

pub(crate) struct WorkBudget(Option<u64>);

impl WorkBudget {
    pub(crate) const fn new(max_steps: Option<u64>) -> Self {
        Self(max_steps)
    }

    pub(crate) fn charge(&mut self, units: usize) -> Result<(), LayoutError> {
        if self.try_charge(units as u64, 0) {
            Ok(())
        } else {
            Err(LayoutError::WorkBudgetExceeded)
        }
    }

    pub(crate) fn is_limited(&self) -> bool {
        self.0.is_some()
    }

    pub(crate) fn check_capacity(&self, units: usize) -> Result<(), LayoutError> {
        Self(self.0).charge(units)
    }

    pub(crate) fn charge_log(&mut self, count: usize) -> Result<(), LayoutError> {
        self.charge(count.checked_ilog2().unwrap_or(0) as usize + 1)
    }

    pub(crate) fn charge_sort(&mut self, count: usize) -> Result<(), LayoutError> {
        self.charge(count.saturating_mul(count.checked_ilog2().unwrap_or(0) as usize + 1))
    }

    fn try_charge(&mut self, units: u64, headroom: u64) -> bool {
        let Some(remaining) = &mut self.0 else {
            return true;
        };
        let Some(after) = remaining.checked_sub(units) else {
            return false;
        };
        if after < headroom {
            return false;
        }
        *remaining = after;
        true
    }
}

#[cfg(feature = "shoal")]
impl merman_layout_shoal::WorkControl for WorkBudget {
    fn check(&mut self) -> Result<(), merman_layout_shoal::WorkError> {
        Ok(())
    }

    fn charge(&mut self, units: u64) -> Result<(), merman_layout_shoal::WorkError> {
        if self.try_charge(units, 0) {
            Ok(())
        } else {
            Err(merman_layout_shoal::WorkError::Interrupted)
        }
    }

    fn try_charge_optional(
        &mut self,
        units: u64,
        headroom: u64,
    ) -> Result<bool, merman_layout_shoal::WorkError> {
        Ok(self.try_charge(units, headroom))
    }
}

#[cfg(feature = "dagre")]
impl dugong::WorkControl for WorkBudget {
    fn charge(&mut self, units: usize) -> Result<(), dugong::WorkError> {
        WorkBudget::charge(self, units).map_err(|_| dugong::WorkError::Interrupted)
    }
}

#[cfg(feature = "force")]
impl manatee::WorkControl for WorkBudget {
    fn check(&mut self, units: usize) -> Result<(), manatee::WorkFailure> {
        if self.0.is_none_or(|remaining| remaining >= units as u64) {
            Ok(())
        } else {
            Err(manatee::WorkFailure::Interrupted)
        }
    }

    fn charge(&mut self, units: usize) -> Result<(), manatee::WorkFailure> {
        WorkBudget::charge(self, units).map_err(|_| manatee::WorkFailure::Interrupted)
    }
}

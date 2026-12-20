// Background mode on Windows. There is no driver yet, so computer use stays off here.

use std::sync::Arc;

use super::driver::Driver;

pub mod built;
mod rules;

pub(super) fn driver() -> Option<Arc<dyn Driver>> {
    None
}

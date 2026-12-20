// Background mode on Windows. There is no driver yet, so computer use stays off here.

use std::sync::Arc;

use super::driver::Driver;

mod rules;

pub(super) fn driver() -> Option<Arc<dyn Driver>> {
    None
}

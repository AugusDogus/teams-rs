//! A calendar load under way in the window: both halves (the user's own
//! calendar, and the shared ones) taken together, the grid drawing them
//! once both are in.

use teams_model::EventVm;

/// A calendar load under way: its generation (a newer one supersedes it)
/// and each half as it arrives.
#[derive(Clone, Debug, Default)]
pub struct CalLoad {
    pub r#gen: u32,
    pub own: Option<Vec<EventVm>>,
    pub shared: Option<Vec<EventVm>>,
}

impl CalLoad {
    /// A half of the load landed: whether the load is now whole.
    pub fn land(&mut self, own: Option<Vec<EventVm>>, shared: Option<Vec<EventVm>>) -> bool {
        if own.is_some() {
            self.own = own;
        }
        if shared.is_some() {
            self.shared = shared;
        }
        self.own.is_some() && self.shared.is_some()
    }
}

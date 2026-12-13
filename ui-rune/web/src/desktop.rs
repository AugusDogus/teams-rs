use crate::Teams;

pub const IDLE_TICKS: u64 = 10;

#[derive(Default)]
pub struct Desktop;

impl Teams {
    pub fn desktop_live(&self) -> bool {
        false
    }
    pub fn update_badge(&mut self) {}
    pub fn poll_machine_idle(&mut self) {}
    pub fn user_present(&self) -> bool {
        true
    }
    pub fn dismiss_notification(&self, _: &str) {}
    pub fn maybe_notify(&mut self, _: &str, _: teams_core::realtime::PushMessage, _: bool) {}
    pub(crate) fn notify_missed(&mut self, _: &[teams_core::api::models::Chat], _: &[(String, i64)]) {}
    pub(crate) fn play_alert_sound(&self) {}
}

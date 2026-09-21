pub const VERSION: &str = "2.3";

pub const RELEASE_NAME: &str = "Quest Test";

pub const APP_NAME: &str = "GiggleTech OSC Router";

pub fn display_name() -> String {
    format!("{APP_NAME} v{VERSION}, {RELEASE_NAME}")
}
